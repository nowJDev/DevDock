// 수집한 문서 중 현재 진행에 아직 반영하지 않은 최신 자료를 찾는다.
use super::{err, official_observations, KnowledgeService, Result};
use chrono::{DateTime, Local, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

impl KnowledgeService {
    pub fn project_refresh_changes(&self, project_ids: &[String]) -> Result<Value> {
        self.project_refresh_changes_observed(project_ids, None)
    }

    pub(super) fn project_refresh_changes_observed(
        &self,
        project_ids: &[String],
        observation_id: Option<&str>,
    ) -> Result<Value> {
        let registry = self.engine.registry()?;
        let active: Vec<_> = registry["projects"]
            .as_array()
            .ok_or("invalid project registry")?
            .iter()
            .filter(|project| project["archived"] != true)
            .filter_map(|project| project["id"].as_str().map(|id| (id, project)))
            .collect();
        if project_ids
            .iter()
            .any(|id| !active.iter().any(|(active, _)| id == *active))
        {
            return Err("project unavailable".into());
        }

        let mut connection = self.db()?;
        let transaction = connection.transaction().map_err(err)?;
        let mut projects = Vec::new();
        for (id, project) in active {
            if !project_ids.is_empty() && !project_ids.iter().any(|wanted| wanted == id) {
                continue;
            }
            let status = &registry["statuses"][id];
            let baseline = [project, status]
                .into_iter()
                .filter_map(|value| value["sourceCapturedAt"].as_str())
                .filter_map(|value| DateTime::parse_from_rfc3339(value).ok())
                .max();
            if let Some(observation_id) = observation_id {
                official_observations::verify_review_scope(&transaction, observation_id, id)?;
            }
            projects.push(refresh_project(&transaction, id, baseline.as_ref(), observation_id)?);
        }
        transaction.commit().map_err(err)?;
        Ok(json!({"projects": projects}))
    }
}

fn refresh_project(
    connection: &Connection,
    id: &str,
    baseline: Option<&DateTime<chrono::FixedOffset>>,
    observation_id: Option<&str>,
) -> Result<Value> {
    let mode = connection
        .query_row(
            "SELECT mode FROM project_progress_control WHERE project_id=?1",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(err)?
        .unwrap_or_else(|| "legacy".into());
    let bindings = basis_documents(connection, id)?;
    let mut query = connection.prepare(
        "SELECT v.version_id, d.document_id, d.source_id, json_extract(v.payload,'$.path'),
                v.sha256, v.bytes, v.captured_at, v.kind, v.authored_date,
                json_extract(d.payload,'$.mtime'),
                EXISTS (SELECT 1 FROM project_refresh_acknowledgments a
                        WHERE a.project_id=l.project_id AND a.version_id=v.version_id),
                json_extract(scan.payload,'$.state') IS NOT 'online'
                OR COALESCE(json_extract(d.payload,'$.lastSeenAt')=json_extract(scan.payload,'$.lastSuccessAt'),0)
         FROM document_project_links l
         JOIN documents d USING(document_id)
         JOIN document_versions v ON v.document_id=d.document_id
             AND v.sha256=json_extract(d.payload,'$.sha256')
         JOIN document_sources s USING(source_id)
         LEFT JOIN document_scan_state scan USING(source_id)
         WHERE l.project_id=?1 AND l.review_state='accepted'
             AND json_extract(s.payload,'$.enabled')=1
             AND json_extract(s.payload,'$.archived') IS NOT 1
             AND v.kind!='generatedPublication'
             AND (l.method!='crossChecked' OR json_extract(v.payload,'$.crossCheckedProject')=l.project_id)
         ORDER BY v.captured_at DESC, v.version_id",
    ).map_err(err)?;
    let rows = query
        .query_map([id], |row| {
            Ok((
                json!({
                    "versionId":row.get::<_,String>(0)?,
                    "documentId":row.get::<_,String>(1)?,
                    "sourceId":row.get::<_,String>(2)?,
                    "path":row.get::<_,String>(3)?,
                    "sha256":row.get::<_,String>(4)?,
                    "bytes":row.get::<_,i64>(5)?,
                    "capturedAt":row.get::<_,String>(6)?,
                    "kind":row.get::<_,String>(7)?,
                }),
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, bool>(10)?,
                row.get::<_, bool>(11)?,
            ))
        })
        .map_err(err)?;
    let reviews = document_reviews(connection, id)?;
    let mut pending = Vec::new();
    for row in rows {
        let (mut document, authored_date, modified, acknowledged, fresh_reference) = row.map_err(err)?;
        let version = document["versionId"]
            .as_str()
            .ok_or("missing document version")?;
        let document_id = document["documentId"]
            .as_str()
            .ok_or("missing document id")?;
        if let Some(used_by) = bindings.get(document_id) {
            if observation_id.is_some() || !fresh_reference {
                let source = document["sourceId"].as_str().ok_or("missing document source")?;
                let hash = document["sha256"].as_str().ok_or("missing document hash")?;
                if !official_observations::is_required(connection, source, id, document_id)?
                    || !matches!(official_observations::observation(
                        connection, document_id, version, hash, observation_id,
                    )?, official_observations::Observation::Confirmed(_))
                {
                    continue;
                }
            }
            let requires_review = used_by
                .iter()
                .any(|(_, accepted, development)| accepted != version && *development);
            if requires_review {
                document["isBasisSource"] = json!(true);
                pending.push(document);
            } else if !acknowledged
                && used_by.iter().any(|(basis, accepted, _)| {
                    accepted != version && !reviews.get(version).is_some_and(|r| r.resolved(basis))
                })
            {
                pending.push(document);
            }
        } else if observation_id.is_none()
            && fresh_reference
            && !acknowledged
            && useful_document(&document)
            && newer_than_baseline(
                &document,
                authored_date.as_deref(),
                modified.as_deref(),
                baseline,
            )
            && !reviews
                .get(version)
                .is_some_and(VersionReviews::all_resolved)
        {
            pending.push(document);
        }
    }
    Ok(json!({"projectId": id, "mode":mode, "documents":pending}))
}

type BasisDocuments = HashMap<String, Vec<(String, String, bool)>>;

pub(super) fn basis_documents(connection: &Connection, project: &str) -> Result<BasisDocuments> {
    let mut query = connection
        .prepare(
            "SELECT v.document_id, b.basis_id, v.version_id,
                    COALESCE(b.kind='development' AND c.mode='managed'
                        AND json_array_length(b.payload,'$.sourceVersionIds')=1
                        AND json_array_length(b.payload,'$.authoritativeSourceIds')=1, 0)
         FROM progress_bases b
         LEFT JOIN project_progress_control c USING(project_id)
         JOIN json_each(b.payload,'$.sourceVersionIds') binding
         JOIN document_versions v ON v.version_id=binding.value
         WHERE b.project_id=?1 AND COALESCE(json_extract(b.payload,'$.inactive'),0)=0
           AND b.version=(SELECT MAX(newer.version) FROM progress_bases newer
                          WHERE newer.basis_id=b.basis_id
                            AND COALESCE(json_extract(newer.payload,'$.inactive'),0)=0)",
        )
        .map_err(err)?;
    let mut rows = query.query([project]).map_err(err)?;
    let mut bindings = BasisDocuments::new();
    while let Some(row) = rows.next().map_err(err)? {
        let document: String = row.get(0).map_err(err)?;
        bindings.entry(document).or_default().push((
            row.get(1).map_err(err)?,
            row.get(2).map_err(err)?,
            row.get(3).map_err(err)?,
        ));
    }
    Ok(bindings)
}

#[derive(Default)]
struct VersionReviews {
    by_basis: HashMap<String, bool>,
}

impl VersionReviews {
    fn resolved(&self, basis: &str) -> bool {
        self.by_basis.get(basis).copied().unwrap_or(false)
    }
    fn all_resolved(&self) -> bool {
        !self.by_basis.is_empty() && self.by_basis.values().all(|resolved| *resolved)
    }
}

fn document_reviews(
    connection: &Connection,
    project: &str,
) -> Result<HashMap<String, VersionReviews>> {
    let mut query = connection
        .prepare(
            "SELECT json_extract(span.value,'$.versionId'), b.basis_id,
                json_extract(candidate.payload,'$.proposedChanges.taskId'),
                candidate.review_state='rejected' OR EXISTS (
                    SELECT 1 FROM import_batch_items i JOIN import_batches batch USING(batch_id)
                    WHERE i.candidate_id=candidate.candidate_id AND batch.active=1
                      AND i.version_id=json_extract(span.value,'$.versionId')
                )
         FROM analysis_jobs j
         JOIN import_candidates candidate USING(job_id)
         JOIN json_each(candidate.payload,'$.sourceSpans') span
         JOIN progress_bases b ON b.basis_id=json_extract(j.payload,'$.basisId')
             AND b.version=json_extract(j.payload,'$.basisVersion')
         WHERE j.project_id=?1 AND j.kind='progressAnalysis'
            AND candidate.kind='currentTaskUpdate'
            AND COALESCE(json_extract(b.payload,'$.inactive'),0)=0
            AND b.version=(SELECT MAX(newer.version) FROM progress_bases newer
                           WHERE newer.basis_id=b.basis_id
                             AND COALESCE(json_extract(newer.payload,'$.inactive'),0)=0)
         ORDER BY j.rowid DESC, candidate.rowid DESC",
        )
        .map_err(err)?;
    let mut rows = query.query([project]).map_err(err)?;
    let mut seen = HashSet::new();
    let mut reviews = HashMap::<String, VersionReviews>::new();
    while let Some(row) = rows.next().map_err(err)? {
        let version: String = row.get(0).map_err(err)?;
        let basis: String = row.get(1).map_err(err)?;
        let task: String = row.get(2).map_err(err)?;
        let resolved: bool = row.get(3).map_err(err)?;
        // 새 검토의 작업 판단으로 대체하되 다른 작업의 미반영 판단을 보존한다.
        if seen.insert((version.clone(), basis.clone(), task)) {
            let state = reviews
                .entry(version)
                .or_default()
                .by_basis
                .entry(basis)
                .or_insert(true);
            *state &= resolved;
        }
    }
    Ok(reviews)
}

fn file_name(document: &Value) -> &str {
    document["path"]
        .as_str()
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
}

fn useful_document(document: &Value) -> bool {
    let name = file_name(document).to_lowercase();
    match document["kind"].as_str() {
        Some("handover") => true,
        Some("structured" | "document") => [
            "checklist",
            "project-status",
            "progress",
            "daily",
            "worklog",
            "work-log",
            "tasks",
            "체크리스트",
            "진행현황",
            "진행상태",
            "업무일지",
            "작업일지",
            "작업기록",
            "일일보고",
            "핸드오버",
        ]
        .iter()
        .any(|marker| name.contains(marker)),
        _ => false,
    }
}

fn newer_than_baseline(
    document: &Value,
    authored_date: Option<&str>,
    modified: Option<&str>,
    baseline: Option<&DateTime<chrono::FixedOffset>>,
) -> bool {
    let Some(baseline) = baseline else {
        return true;
    };
    let file_date = file_name(document)
        .get(..10)
        .and_then(|prefix| NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok())
        .or_else(|| {
            file_name(document)
                .get(..8)
                .and_then(|prefix| NaiveDate::parse_from_str(prefix, "%Y%m%d").ok())
        });
    let report_date = authored_date
        .and_then(|value| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
        .or(file_date);
    let baseline_day = baseline.with_timezone(&Local).date_naive();
    if report_date.is_some_and(|date| date != baseline_day) {
        return report_date.is_some_and(|date| date > baseline_day);
    }

    let modified = modified
        .and_then(|number| number.parse::<i64>().ok())
        .map(DateTime::<Utc>::from_timestamp_nanos);
    modified
        .map(|time| time > *baseline)
        .or_else(|| {
            document["capturedAt"]
                .as_str()
                .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
                .map(|time| time > *baseline)
        })
        .unwrap_or(false)
}
