// 진행 기준의 공식 원문을 실제로 읽은 결과와 갱신 범위를 검증한다.
use super::{err, now, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const RETAINED_OBSERVATIONS: i64 = 12;
const RETAINED_RUNS: i64 = 32;
const RUN_MAX_AGE_SECONDS: i64 = 120;
// 45초 새로고침의 초기에 읽은 원문도 결과 저장까지 유효하게 유지한다.
pub(super) const MIN_FRESH_SECONDS: i64 = 60;
pub(super) const LEGACY_COMPLETE_SCAN_AT: &str =
    "CASE WHEN json_extract(scan.payload,'$.referencesOnly')=1
          THEN json_extract(scan.payload,'$.lastCompleteSuccessAt')
          WHEN json_extract(scan.payload,'$.state')='online'
          THEN json_extract(scan.payload,'$.lastSuccessAt') END";

pub(super) struct RefreshScope {
    pub(super) basis_id: Option<String>,
    pub(super) source_ids: Option<HashSet<String>>,
}

pub(super) enum Observation {
    Confirmed(String),
    Invalid,
    Unrecorded,
}

pub(super) fn record_run(
    db: &Connection,
    observation_id: &str,
    revision: i64,
    project_id: Option<&str>,
    source_ids: Option<&[String]>,
    basis_id: Option<&str>,
) -> Result<()> {
    let scope = serde_json::to_string(&source_ids).map_err(err)?;
    db.execute(
        "INSERT INTO document_official_refresh_runs VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![observation_id, revision, project_id, basis_id, scope, now()],
    )
    .map_err(err)?;
    db.execute(
        "DELETE FROM document_official_refresh_runs WHERE rowid IN (
            SELECT rowid FROM document_official_refresh_runs ORDER BY rowid DESC LIMIT -1 OFFSET ?1
         )",
        [RETAINED_RUNS],
    )
    .map_err(err)?;
    Ok(())
}

pub(super) fn refresh_scope(
    db: &Connection,
    observation_id: &str,
    project_id: Option<&str>,
) -> Result<RefreshScope> {
    let stored = db
        .query_row(
            "SELECT r.basis_id, r.source_ids, r.finished_at
             FROM document_official_refresh_runs r JOIN document_config c ON c.id=1
             WHERE r.observation_id=?1 AND r.project_id IS ?2 AND r.config_revision=c.revision",
            params![observation_id, project_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(err)?;
    let Some((basis_id, source_ids, finished_at)) = stored else {
        return Err("official_observation_scope_changed".into());
    };
    if !recent(&finished_at, RUN_MAX_AGE_SECONDS) {
        return Err("official_observation_expired".into());
    }
    let source_ids = serde_json::from_str(&source_ids).map_err(err)?;
    Ok(RefreshScope {
        basis_id,
        source_ids,
    })
}

pub(super) fn recent(at: &str, max_age_seconds: i64) -> bool {
    chrono::DateTime::parse_from_rfc3339(at).is_ok_and(|time| {
        let age = chrono::Utc::now().signed_duration_since(time).num_seconds();
        (-2..=max_age_seconds).contains(&age)
    })
}

pub(super) fn verify_review_scope(
    db: &Connection,
    observation_id: &str,
    project_id: &str,
) -> Result<()> {
    let finished_at: Option<String> = db.query_row(
        "SELECT r.finished_at
         FROM document_official_refresh_runs r JOIN document_config c ON c.id=1
         WHERE r.observation_id=?1 AND (r.project_id IS NULL OR r.project_id=?2)
           AND r.config_revision=c.revision",
        params![observation_id, project_id],
        |row| row.get(0),
    ).optional().map_err(err)?;
    match finished_at {
        Some(at) if recent(&at, RUN_MAX_AGE_SECONDS) => Ok(()),
        Some(_) => Err("official_observation_expired".into()),
        None => Err("official_observation_scope_changed".into()),
    }
}

fn required_documents(
    db: &Connection,
    source: &str,
    project: Option<&str>,
    basis: Option<&str>,
    projects: Option<&[&str]>,
) -> Result<Vec<(String, String)>> {
    let selected_projects = projects.map(serde_json::to_string).transpose().map_err(err)?;
    let mut query = db.prepare(
        "SELECT DISTINCT d.document_id, json_extract(d.payload,'$.path')
         FROM progress_bases b
         JOIN json_each(b.payload,'$.sourceVersionIds') bound
         JOIN document_versions v ON v.version_id=bound.value AND v.kind!='generatedPublication'
         JOIN documents d ON d.document_id=v.document_id
         JOIN document_project_links l ON l.document_id=d.document_id AND l.project_id=b.project_id
         JOIN document_sources s ON s.source_id=d.source_id
         WHERE d.source_id=?1 AND (?2 IS NULL OR b.project_id=?2)
           AND (?3 IS NULL OR b.basis_id=?3)
           AND (?4 IS NULL OR b.project_id IN (SELECT value FROM json_each(?4)))
           AND l.review_state='accepted'
           AND (l.method!='crossChecked' OR json_extract(v.payload,'$.crossCheckedProject')=b.project_id)
           AND json_extract(s.payload,'$.enabled')=1
           AND json_extract(s.payload,'$.archived') IS NOT 1
           AND (json_extract(s.payload,'$.scope')='global'
                OR (json_extract(s.payload,'$.scope')='project'
                    AND json_extract(s.payload,'$.projectId')=b.project_id))
           AND COALESCE(json_extract(b.payload,'$.inactive'),0)=0
           AND b.version=(SELECT MAX(latest.version) FROM progress_bases latest
               WHERE latest.basis_id=b.basis_id AND latest.project_id=b.project_id
                 AND COALESCE(json_extract(latest.payload,'$.inactive'),0)=0)
           AND EXISTS (SELECT 1 FROM json_each(b.payload,'$.authoritativeSourceIds') a WHERE a.value=?1)
         ORDER BY 2"
    ).map_err(err)?;
    let rows = query
        .query_map(params![source, project, basis, selected_projects], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

pub(super) fn required_paths(db: &Connection, source: &str) -> Result<Vec<String>> {
    Ok(required_documents(db, source, None, None, None)?
        .into_iter()
        .map(|(_, path)| path)
        .collect())
}

pub(super) fn selected_paths(
    db: &Connection,
    source: &str,
    projects: &[&str],
    basis: Option<&str>,
) -> Result<Vec<String>> {
    Ok(required_documents(db, source, None, basis, Some(projects))?
        .into_iter()
        .map(|(_, path)| path)
        .collect())
}

pub(super) fn is_required(
    db: &Connection,
    source: &str,
    project: &str,
    document: &str,
) -> Result<bool> {
    Ok(required_documents(db, source, Some(project), None, None)?
        .into_iter()
        .any(|(id, _)| id == document))
}

pub(super) fn required_basis_paths(
    db: &Connection,
    source: &str,
    project: &str,
    basis: &str,
) -> Result<Vec<String>> {
    Ok(required_documents(db, source, Some(project), Some(basis), None)?
        .into_iter()
        .map(|(_, path)| path)
        .collect())
}

pub(super) fn record_source(
    db: &Connection,
    source: &str,
    observation_id: &str,
    revision: i64,
    checked_at: &str,
    checked_paths: &[String],
) -> Result<()> {
    record_documents(
        db,
        observation_id,
        revision,
        checked_at,
        checked_paths,
        required_documents(db, source, None, None, None)?,
    )
}

pub(super) fn record_basis_source(
    db: &Connection,
    source: &str,
    observation_id: &str,
    revision: i64,
    checked_at: &str,
    checked_paths: &[String],
    project: &str,
    basis: &str,
) -> Result<()> {
    record_documents(
        db,
        observation_id,
        revision,
        checked_at,
        checked_paths,
        required_documents(db, source, Some(project), Some(basis), None)?,
    )
}

pub(super) fn selected_documents(
    db: &Connection,
    source: &str,
    projects: &[&str],
    basis: Option<&str>,
    required_paths: &[String],
) -> Result<Vec<(String, String)>> {
    let required: HashSet<_> = required_paths.iter().map(|path| path.to_lowercase()).collect();
    Ok(required_documents(db, source, None, basis, Some(projects))?
        .into_iter()
        .filter(|(_, path)| required.contains(&path.to_lowercase()))
        .collect())
}

pub(super) fn observed_metadata(
    db: &Connection,
    observation_id: &str,
) -> Result<HashMap<String, Value>> {
    let mut query = db.prepare(
        "SELECT d.source_id,d.normalized_path,v.bytes,json_extract(d.payload,'$.mtime')
         FROM document_official_observations o
         JOIN documents d USING(document_id)
         JOIN document_versions v ON v.version_id=o.version_id AND v.sha256=o.sha256
         WHERE o.observation_id=?1 AND o.sha256=json_extract(d.payload,'$.sha256')",
    ).map_err(err)?;
    let rows = query.query_map([observation_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?, row.get::<_, Option<String>>(3)?))
    }).map_err(err)?;
    let mut metadata = HashMap::<String, Value>::new();
    for row in rows {
        let (source, path, bytes, mtime) = row.map_err(err)?;
        metadata.entry(source).or_insert_with(|| json!({}))[path] =
            json!({"bytes":bytes,"mtime":mtime});
    }
    Ok(metadata)
}

pub(super) fn record_documents(
    db: &Connection,
    observation_id: &str,
    revision: i64,
    checked_at: &str,
    checked_paths: &[String],
    documents: Vec<(String, String)>,
) -> Result<()> {
    let actual_revision: i64 = db
        .query_row(
            "SELECT revision FROM document_config WHERE id=1",
            [],
            |row| row.get(0),
        )
        .map_err(err)?;
    if revision != actual_revision {
        return Err("scan_config_conflict".into());
    }
    let checked: HashSet<_> = checked_paths
        .iter()
        .map(|path| path.to_lowercase())
        .collect();
    for (document, path) in documents {
        let version = if checked.contains(&path.to_lowercase()) {
            db.query_row(
                "SELECT v.version_id, v.sha256 FROM documents d
                 JOIN document_versions v ON v.document_id=d.document_id
                     AND v.sha256=json_extract(d.payload,'$.sha256')
                 WHERE d.document_id=?1",
                [&document],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(err)?
        } else {
            None
        };
        db.execute(
            "INSERT INTO document_official_observations VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(document_id,observation_id) DO UPDATE SET
              version_id=excluded.version_id, sha256=excluded.sha256, checked_at=excluded.checked_at",
            params![document, observation_id, revision, version.as_ref().map(|v| &v.0), version.as_ref().map(|v| &v.1), checked_at],
        ).map_err(err)?;
        db.execute(
            "DELETE FROM document_official_observations WHERE rowid IN (
                SELECT rowid FROM document_official_observations
                WHERE document_id=?1 ORDER BY rowid DESC LIMIT -1 OFFSET ?2
             ) AND rowid IS NOT (
                SELECT rowid FROM document_official_observations
                WHERE document_id=?1 AND sha256 IS NOT NULL ORDER BY rowid DESC LIMIT 1
             )",
            params![document, RETAINED_OBSERVATIONS],
        )
        .map_err(err)?;
    }
    Ok(())
}

pub(super) fn retained_versions(
    db: &Connection,
    basis: &Value,
) -> Result<(Vec<Value>, Option<String>)> {
    let mut retained = Vec::new();
    let mut checked = Vec::new();
    let mut query = db
        .prepare(
            "SELECT v.sha256, v.captured_at, json_extract(v.payload,'$.path'),
                (SELECT o.checked_at FROM document_official_observations o
                 WHERE o.document_id=v.document_id AND o.version_id=v.version_id
                   AND o.sha256=v.sha256 ORDER BY o.rowid DESC LIMIT 1)
         FROM document_versions v WHERE v.version_id=?1",
        )
        .map_err(err)?;
    for version in basis["sourceVersionIds"].as_array().into_iter().flatten() {
        let version = version.as_str().ok_or("invalid bound document")?;
        let known = query
            .query_row([version], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .optional()
            .map_err(err)?;
        if let Some((hash, captured_at, path, checked_at)) = known {
            retained.push(
                json!({"versionId":version, "sha256":hash, "capturedAt":captured_at, "path":path}),
            );
            if let Some(at) = checked_at {
                checked.push(at);
            }
        }
    }
    let last_confirmed = (retained.len() == checked.len())
        .then(|| checked.into_iter().min())
        .flatten();
    Ok((retained, last_confirmed))
}

/// 요청한 갱신이 확인한 버전과 가장 최근에 확인한 버전이 모두 같은지 검사한다.
pub(super) fn observation(
    db: &Connection,
    document_id: &str,
    version_id: &str,
    hash: &str,
    requested: Option<&str>,
) -> Result<Observation> {
    let latest = db
        .query_row(
            "SELECT o.checked_at, o.config_revision=c.revision
                AND o.version_id IS ?2 AND o.sha256 IS ?3
         FROM document_official_observations o JOIN document_config c ON c.id=1
         WHERE o.document_id=?1 ORDER BY o.rowid DESC LIMIT 1",
            params![document_id, version_id, hash],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
        )
        .optional()
        .map_err(err)?;
    let Some((latest_at, true)) = latest else {
        return Ok(if latest.is_none() && requested.is_none() {
            Observation::Unrecorded
        } else {
            Observation::Invalid
        });
    };
    let Some(observation_id) = requested else {
        return Ok(Observation::Confirmed(latest_at));
    };
    let checked_at = db
        .query_row(
            "SELECT o.checked_at FROM document_official_observations o
         JOIN document_config c ON c.id=1 AND c.revision=o.config_revision
         WHERE o.document_id=?1 AND o.observation_id=?2 AND o.version_id=?3 AND o.sha256=?4",
            params![document_id, observation_id, version_id, hash],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(err)?;
    Ok(checked_at.map_or(Observation::Invalid, Observation::Confirmed))
}
