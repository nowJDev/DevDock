// 검증된 동일 기준 문서의 새 상태를 진행 원장에 반영한다.
use super::{err, jobs, parser, progress, KnowledgeService, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

pub(super) struct DocumentVersions {
    pub(super) document_id: String,
    pub(super) source: String,
    pub(super) path: String,
    pub(super) previous_id: String,
    pub(super) previous_hash: String,
    pub(super) current_id: String,
    pub(super) current_hash: String,
}

struct BasisUpdate {
    version_ids: Vec<String>,
    applied_documents: HashSet<String>,
    tasks: Vec<Value>,
}

impl KnowledgeService {
    pub fn sync_project_progress(
        &self,
        project_id: Option<&str>,
        successful_source_ids: &[String],
    ) -> Result<Value> {
        let registry = self.engine.registry()?;
        let active_projects: Vec<_> = registry["projects"]
            .as_array()
            .ok_or("invalid project registry")?
            .iter()
            .filter(|project| project["archived"] != true)
            .filter_map(|project| project["id"].as_str())
            .filter(|id| project_id.is_none_or(|wanted| wanted == *id))
            .collect();
        if project_id.is_some() && active_projects.is_empty() {
            return Err("project unavailable".into());
        }
        let successful_sources: HashSet<_> =
            successful_source_ids.iter().map(String::as_str).collect();
        let mut projects = Vec::new();
        let mut applied = false;
        for project in active_projects {
            let mut result = json!({"projectId":project,"updatedTasks":0,"appliedDocuments":0});
            if !successful_sources.is_empty() {
                match self.sync_progress_project(project, &successful_sources) {
                    Ok((tasks, documents)) => {
                        result["updatedTasks"] = json!(tasks);
                        result["appliedDocuments"] = json!(documents);
                        applied |= documents > 0;
                    }
                    Err(error) => result["error"] = json!(error),
                }
            }
            projects.push(result);
        }
        let mut result = json!({"projects":projects});
        if applied {
            if let Err(error) = self.record_observed_progress() {
                result["historyError"] = json!(error);
            }
        }
        Ok(result)
    }

    fn sync_progress_project(
        &self,
        project: &str,
        successful_sources: &HashSet<&str>,
    ) -> Result<(usize, usize)> {
        let mut db = self.db()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        self.require_project(project)?;
        let mut query = tx
            .prepare(
                "SELECT DISTINCT basis_id FROM progress_bases WHERE project_id=?1
                 AND COALESCE(json_extract(payload,'$.inactive'),0)=0",
            )
            .map_err(err)?;
        let ids = query
            .query_map([project], |row| row.get::<_, String>(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        drop(query);
        if ids.is_empty() {
            return Ok((0, 0));
        }
        let control = jobs::control(&tx, project)?;
        let revision = control["revision"]
            .as_i64()
            .ok_or("invalid project revision")?;
        let bases = ids
            .iter()
            .map(|id| progress::load_basis(&tx, project, id))
            .collect::<Result<Vec<_>>>()?;
        let legacy = control["mode"] == "legacy";
        let mut legacy_snapshot = Value::Null;
        let selected = if legacy {
            legacy_snapshot = self.engine.refresh_cutover_snapshot(project)?;
            let Some(visible) = legacy_snapshot["projects"].get(0) else {
                return Ok((0, 0));
            };
            let mut matching = bases
                .iter()
                .filter(|basis| can_replace_legacy(project, visible, basis));
            let Some(basis) = matching.next() else {
                return Ok((0, 0));
            };
            if matching.next().is_some() {
                return Ok((0, 0));
            }
            vec![basis]
        } else {
            bases.iter().collect()
        };

        let mut updated_tasks = 0;
        let mut applied_documents = HashSet::new();
        let mut managed_basis = None;
        for basis in selected {
            let Some(update) = self.plan_basis_update(&tx, project, successful_sources, basis)?
            else {
                continue;
            };
            if legacy && update.tasks.is_empty() {
                continue;
            }
            let id = basis["basisId"].as_str().ok_or("invalid basis id")?;
            let version = basis["version"].as_i64().ok_or("invalid basis version")?;
            for task in &update.tasks {
                progress::event(&tx, project, id, version, task, None)?;
            }
            for source_version in &update.applied_documents {
                tx.execute(
                    "INSERT OR IGNORE INTO document_version_pins VALUES(?1,?2)",
                    params![source_version, format!("basis:{id}:{version}")],
                )
                .map_err(err)?;
            }
            tx.execute(
                "UPDATE progress_bases SET payload=json_set(payload,'$.sourceVersionIds',json(?1))
                 WHERE basis_id=?2 AND version=?3",
                params![json!(update.version_ids).to_string(), id, version],
            )
            .map_err(err)?;
            updated_tasks += update.tasks.len();
            applied_documents.extend(update.applied_documents);
            managed_basis = Some(id);
        }
        if let Some(id) = managed_basis {
            if legacy {
                if self.engine.refresh_cutover_snapshot(project)? != legacy_snapshot {
                    return Err("project_progress_legacy_snapshot_changed".into());
                }
                progress::set_managed_basis(&tx, project, id, revision)?;
            } else {
                progress::bump(&tx, project, revision)?;
            }
        }
        tx.commit().map_err(err)?;
        Ok((updated_tasks, applied_documents.len()))
    }

    fn plan_basis_update(
        &self,
        db: &Connection,
        project: &str,
        successful_sources: &HashSet<&str>,
        basis: &Value,
    ) -> Result<Option<BasisUpdate>> {
        let Some(sources) = basis["authoritativeSourceIds"]
            .as_array()
            .filter(|v| !v.is_empty())
        else {
            return Ok(None);
        };
        let Some(versions) = basis["sourceVersionIds"]
            .as_array()
            .filter(|v| !v.is_empty())
        else {
            return Ok(None);
        };
        let source_ids: HashSet<_> = sources.iter().filter_map(Value::as_str).collect();
        let mut covered = HashSet::new();
        let mut bindings = Vec::new();
        let mut seen = HashSet::new();
        for version in versions {
            let version = version.as_str().ok_or("invalid bound document")?;
            let Some(document) = current_document(db, project, version)? else {
                return Ok(None);
            };
            if !source_ids.contains(document.source.as_str())
                || !successful_sources.contains(document.source.as_str())
                || !seen.insert(document.current_id.clone())
                || (document.previous_id != document.current_id
                    && document_change_rejected(db, project, basis, &document.current_id)?)
            {
                return Ok(None);
            }
            covered.insert(document.source.clone());
            bindings.push(document);
        }
        if covered.len() != source_ids.len()
            || bindings.iter().all(|v| v.previous_id == v.current_id)
        {
            return Ok(None);
        }

        let mut expected_tasks = BTreeMap::new();
        for document in &bindings {
            let official_weekly_checklist =
                basis["kind"] == "development" && official_weekly_checklist(&document.path);
            let previous = parse_tasks(
                self,
                &document.previous_id,
                &document.previous_hash,
                &document.path,
                &basis["kind"],
            )?;
            let current = if document.previous_id == document.current_id {
                previous.clone()
            } else {
                parse_tasks(
                    self,
                    &document.current_id,
                    &document.current_hash,
                    &document.path,
                    &basis["kind"],
                )?
            };
            let (Some(previous), Some(mut current)) = (previous, current) else {
                return Ok(None);
            };
            if previous.len() != current.len() {
                return Ok(None);
            }
            for (id, before) in previous {
                let Some(after) = current.remove(&id) else {
                    return Ok(None);
                };
                if !same_structure(&before, &after, official_weekly_checklist)
                    || expected_tasks.insert(id, (before, after)).is_some()
                {
                    return Ok(None);
                }
            }
        }

        let tasks = basis["tasks"].as_array().ok_or("invalid basis tasks")?;
        if tasks.len() != expected_tasks.len() {
            return Ok(None);
        }

        // 작업의 원래 이름은 승인한 집계 기준에 보존된다. 원문 제목은 구·신버전 사이에서 비교한다.
        let original: String = db.query_row(
            "SELECT json_extract(payload,'$.tasks') FROM progress_bases WHERE basis_id=?1 AND version=?2",
            params![basis["basisId"].as_str(), basis["version"].as_i64()],
            |row| row.get(0),
        ).map_err(err)?;
        let original: Vec<Value> = serde_json::from_str(&original).map_err(err)?;
        let original_titles: BTreeMap<_, _> = original
            .iter()
            .filter_map(|task| task["taskId"].as_str().map(|id| (id, &task["title"])))
            .collect();
        let mut changed = Vec::new();
        for task in tasks {
            let id = task["taskId"].as_str().ok_or("invalid task id")?;
            let Some((before, after)) = expected_tasks.remove(id) else {
                return Ok(None);
            };
            if original_titles.get(id) != Some(&&task["title"])
                || task["parentId"] != before["parentId"]
                || (task["state"] == "cancelled") != (before["state"] == "cancelled")
            {
                return Ok(None);
            }
            if task["state"] == after["state"] {
                continue;
            }
            if task["state"] != before["state"] || progress::verified(task) {
                return Ok(None);
            }
            let mut task = task.clone();
            task["state"] = after["state"].clone();
            task["sourceSpan"] = after["sourceSpan"].clone();
            task["revision"] = json!(task["revision"]
                .as_i64()
                .ok_or("invalid task revision")?
                .checked_add(1)
                .ok_or("task revision overflow")?);
            changed.push(task);
        }

        Ok(Some(BasisUpdate {
            version_ids: bindings.iter().map(|v| v.current_id.clone()).collect(),
            applied_documents: bindings
                .into_iter()
                .filter(|v| v.previous_id != v.current_id)
                .map(|v| v.current_id)
                .collect(),
            tasks: changed,
        }))
    }
}

fn document_change_rejected(
    db: &Connection,
    project: &str,
    basis: &Value,
    version: &str,
) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM project_refresh_acknowledgments
             WHERE project_id=?1 AND version_id=?2
         ) OR EXISTS(
             SELECT 1 FROM analysis_jobs j
             JOIN import_candidates c USING(job_id)
             JOIN json_each(c.payload,'$.sourceSpans') span
             WHERE j.project_id=?1 AND j.kind='progressAnalysis'
               AND c.kind='currentTaskUpdate' AND c.review_state='rejected'
               AND json_extract(j.payload,'$.basisId')=?3
               AND json_extract(j.payload,'$.basisVersion')=?4
               AND json_extract(span.value,'$.versionId')=?2
         )",
        params![
            project,
            version,
            basis["basisId"].as_str(),
            basis["version"].as_i64()
        ],
        |row| row.get(0),
    )
    .map_err(err)
}
pub(super) fn current_document(
    db: &Connection,
    project: &str,
    previous_version: &str,
) -> Result<Option<DocumentVersions>> {
    db.query_row(
        "SELECT d.source_id, json_extract(d.payload,'$.path'),
                previous.version_id, previous.sha256, active.version_id, active.sha256, d.document_id
         FROM document_versions previous
         JOIN documents d ON d.document_id=previous.document_id
         JOIN document_versions active ON active.document_id=d.document_id
              AND active.sha256=json_extract(d.payload,'$.sha256')
         JOIN document_project_links l ON l.document_id=d.document_id
         JOIN document_sources s USING(source_id)
         JOIN document_scan_state scan USING(source_id)
         WHERE previous.version_id=?1 AND l.project_id=?2 AND l.review_state='accepted'
           AND active.rowid >= previous.rowid
           AND previous.kind!='generatedPublication' AND active.kind=previous.kind
           AND json_extract(s.payload,'$.enabled')=1
           AND json_extract(s.payload,'$.archived') IS NOT 1
           AND (json_extract(s.payload,'$.scope')='global'
                OR (json_extract(s.payload,'$.scope')='project'
                    AND json_extract(s.payload,'$.projectId')=l.project_id))
           AND (l.method!='crossChecked' OR
               (json_extract(previous.payload,'$.crossCheckedProject')=l.project_id
                AND json_extract(active.payload,'$.crossCheckedProject')=l.project_id))
           AND json_extract(scan.payload,'$.state')='online'
           AND json_extract(d.payload,'$.lastSeenAt')=json_extract(scan.payload,'$.lastSuccessAt')
           AND json_extract(scan.payload,'$.lastHashAt') IS NOT NULL",
        params![previous_version, project],
        |row| {
            Ok(DocumentVersions {
                source: row.get(0)?,
                path: row.get(1)?,
                previous_id: row.get(2)?,
                previous_hash: row.get(3)?,
                current_id: row.get(4)?,
                current_hash: row.get(5)?,
                document_id: row.get(6)?,
            })
        },
    )
    .optional()
    .map_err(err)
}

pub(super) fn parse_tasks(
    service: &KnowledgeService,
    version: &str,
    hash: &str,
    path: &str,
    kind: &Value,
) -> Result<Option<BTreeMap<String, Value>>> {
    let text = service.document_text(version)?;
    let Ok(candidates) = parser::parse_document(version, hash, &text, path) else {
        return Ok(None);
    };
    let mut matching = candidates.into_iter().filter(|candidate| {
        candidate["kind"] == "basisDefinition" && candidate["proposedChanges"]["kind"] == *kind
    });
    let Some(candidate) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Ok(None);
    }
    let mut by_id = BTreeMap::new();
    for task in candidate["proposedChanges"]["tasks"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(id) = task["taskId"].as_str().filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        if !task["state"].as_str().is_some_and(progress::valid_state)
            || task["sourceSpan"].is_null()
            || by_id.insert(id.to_owned(), task.clone()).is_some()
        {
            return Ok(None);
        }
    }
    Ok((!by_id.is_empty()).then_some(by_id))
}

pub(super) fn official_weekly_checklist(path: &str) -> bool {
    path.rsplit(['/', '\\'])
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("VTS_PC_VR_통합_뷰어_진행_체크리스트.md"))
}

pub(super) fn same_structure(previous: &Value, current: &Value, official_weekly_checklist: bool) -> bool {
    // 공식 주차별 체크리스트는 완료 행의 설명에 검증 결과를 기록한다.
    let completion_note = official_weekly_checklist
        && previous["state"] != "reportedComplete"
        && current["state"] == "reportedComplete"
        && current["taskId"]
            .as_str()
            .and_then(|id| id.strip_prefix('W'))
            .and_then(|id| id.split_once('-'))
            .is_some_and(|(week, item)| {
                !week.is_empty()
                    && week.bytes().all(|b| b.is_ascii_digit())
                    && item.len() == 2
                    && item.bytes().all(|b| b.is_ascii_digit())
            });
    (previous["title"] == current["title"] || completion_note)
        && previous["parentId"] == current["parentId"]
        && previous["revision"] == current["revision"]
        && (previous["state"] == "cancelled") == (current["state"] == "cancelled")
}

fn can_replace_legacy(project: &str, visible: &Value, basis: &Value) -> bool {
    if visible["sourceErrors"]
        .as_array()
        .is_some_and(|errors| !errors.is_empty())
    {
        return false;
    }
    let counts = progress::counts(basis);
    if [
        "total",
        "verified",
        "reportedComplete",
        "inProgress",
        "blocked",
    ]
    .into_iter()
    .any(|key| visible[key] != counts[key])
    {
        return false;
    }
    let prefix = format!("{project}:");
    let normalize = |id: &str| id.strip_prefix(&prefix).unwrap_or(id).to_owned();
    let mut remaining = BTreeMap::new();
    for task in basis["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|task| task["state"] != "cancelled")
    {
        let Some(id) = task["taskId"].as_str() else {
            return false;
        };
        if remaining.insert(normalize(id), task).is_some() {
            return false;
        }
    }
    for task in visible["tasks"].as_array().into_iter().flatten() {
        let Some(id) = task["id"].as_str() else {
            return false;
        };
        let Some(imported) = remaining.remove(&normalize(id)) else {
            return false;
        };
        if task["state"] != imported["state"]
            || task["parentId"].as_str().map(normalize)
                != imported["parentId"].as_str().map(normalize)
            || (task["verified"] == true) != progress::verified(imported)
            || task["verificationEvidence"]
                .as_array()
                .is_some_and(|proof| {
                    !proof.is_empty()
                        && task["verificationEvidence"] != imported["legacyVerificationEvidence"]
                })
        {
            return false;
        }
    }
    remaining.is_empty()
}
