// 승인한 공식 원문 한 건의 작업 상태와 원문 연결을 함께 저장한다.
use super::{
    auto_refresh::{
        current_document, official_weekly_checklist, parse_tasks, same_structure, Confirmation,
        DocumentVersions,
    },
    err, jobs,
    models::SourceSpan,
    now, progress,
    scanner::sha256,
    KnowledgeService, Result,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Approval {
    token: String,
    approved_description_task_ids: Vec<String>,
}

pub(super) struct Plan {
    pub(super) preview: Value,
    tasks: Vec<Value>,
    changed_candidates: Vec<String>,
    approvals: BTreeSet<String>,
    current_hash: String,
    previous_hash: String,
}

pub(super) fn reviewed_input(
    db: &Connection,
    job: &Value,
) -> Result<Option<(Value, DocumentVersions)>> {
    let (Some(project), Some(basis_id), Some(inputs)) = (
        job["projectId"].as_str(),
        job["basisId"].as_str(),
        job["inputVersionIds"].as_array(),
    ) else {
        return Ok(None);
    };
    if job["kind"] != "progressAnalysis"
        || inputs.len() != 1
        || jobs::control(db, project)?["mode"] != "managed"
    {
        return Ok(None);
    }
    let basis = progress::load_basis(db, project, basis_id)?;
    let (Some(sources), Some(bindings)) = (
        basis["authoritativeSourceIds"].as_array(),
        basis["sourceVersionIds"].as_array(),
    ) else {
        return Ok(None);
    };
    if basis["kind"] != "development"
        || basis["version"] != job["basisVersion"]
        || sources.len() != 1
        || bindings.len() != 1
        || inputs[0] == bindings[0]
    {
        return Ok(None);
    }
    let previous = bindings[0].as_str().ok_or("invalid bound document")?;
    // 확인하지 않은 출처도 후보로 만들지 않지만, 별개 문서는 일반 가져오기에 남긴다.
    let Some(document) = current_document(db, project, previous, Confirmation::Latest)? else {
        if same_document(db, previous, &inputs[0])? {
            return Err("reviewed_source_unavailable".into());
        }
        return Ok(None);
    };
    if sources[0] != document.source || inputs[0] != document.current_id {
        return Ok(None);
    }
    Ok(Some((basis, document)))
}

impl KnowledgeService {
    pub(super) fn reviewed_refresh_plan(
        &self,
        db: &Connection,
        job: &Value,
        candidates: &[Value],
    ) -> Result<Option<Plan>> {
        if job["state"] != "completed" {
            return Ok(None);
        }
        let Some((basis, document)) = reviewed_input(db, job)? else {
            return Ok(None);
        };
        let project = job["projectId"].as_str().ok_or("missing project")?;
        let basis_id = job["basisId"].as_str().ok_or("missing basis")?;
        let old = parse_tasks(
            self,
            &document.previous_id,
            &document.previous_hash,
            &document.path,
            &basis["kind"],
        )?;
        let new = parse_tasks(
            self,
            &document.current_id,
            &document.current_hash,
            &document.path,
            &basis["kind"],
        )?;
        let (Some(old), Some(new)) = (old, new) else {
            return Err("reviewed_source_structure_changed".into());
        };
        let tasks = basis["tasks"].as_array().ok_or("missing basis tasks")?;
        let original: String = db.query_row(
            "SELECT json_extract(payload,'$.tasks') FROM progress_bases WHERE project_id=?1 AND basis_id=?2 AND version=?3",
            params![project, basis_id, basis["version"].as_i64()], |row| row.get(0),
        ).map_err(err)?;
        let original: Vec<Value> = serde_json::from_str(&original).map_err(err)?;
        let original_titles: BTreeMap<_, _> = original
            .iter()
            .filter_map(|task| Some((task["taskId"].as_str()?, &task["title"])))
            .collect();
        let mut proposals = BTreeMap::new();
        for candidate in candidates
            .iter()
            .filter(|c| c["kind"] == "currentTaskUpdate" && c["applied"] != true)
        {
            let id = candidate["proposedChanges"]["taskId"]
                .as_str()
                .ok_or("invalid task candidate")?;
            if proposals.insert(id, candidate).is_some() {
                return Err(format!("reviewed_source_candidate_conflict: {id}"));
            }
        }

        let mut rows = Vec::new();
        let mut updated = Vec::with_capacity(tasks.len());
        let mut approvals = BTreeSet::new();
        let mut changed_candidates = Vec::new();
        let weekly = official_weekly_checklist(&document.path);
        for task in tasks {
            let id = task["taskId"].as_str().ok_or("invalid basis task")?;
            let (before, after) = match (old.get(id), new.get(id)) {
                (Some(before), Some(after)) => (before, after),
                (None, None) if task["state"] == "cancelled" => continue,
                _ => return Err("reviewed_source_structure_changed".into()),
            };
            if before["parentId"] != after["parentId"]
                || task["parentId"] != before["parentId"]
                || before["revision"] != after["revision"]
                || (before["state"] == "cancelled") != (after["state"] == "cancelled")
            {
                return Err("reviewed_source_structure_changed".into());
            }
            let changes_state = task["state"] != after["state"];
            if original_titles.get(id) != Some(&&task["title"])
                || (changes_state && (task["state"] != before["state"] || progress::verified(task)))
            {
                return Err(format!("reviewed_source_task_conflict: {id}"));
            }
            let requires_approval = !same_structure(before, after, weekly);
            if requires_approval {
                approvals.insert(id.to_owned());
            }
            let mut next = task.clone();
            if changes_state {
                let candidate = proposals
                    .remove(id)
                    .ok_or_else(|| format!("reviewed_source_candidate_conflict: {id}"))?;
                let expected = json!({"taskId":id,"state":after["state"],"expectedTaskRevision":task["revision"]});
                if !matches!(
                    candidate["reviewState"].as_str(),
                    Some("pending" | "accepted")
                ) || !candidate["original"].is_null()
                    || candidate["proposedChanges"] != expected
                    || candidate["sourceSpans"] != json!([after["sourceSpan"]])
                {
                    return Err(format!("reviewed_source_candidate_conflict: {id}"));
                }
                changed_candidates.push(
                    candidate["candidateId"]
                        .as_str()
                        .ok_or("candidate ID missing")?
                        .to_owned(),
                );
                next["state"] = after["state"].clone();
                next["revision"] = json!(task["revision"]
                    .as_i64()
                    .and_then(|n| n.checked_add(1))
                    .ok_or("invalid task revision")?);
            }
            if changes_state || before["title"] != after["title"] {
                rows.push(json!({"taskId":id,"parentId":task["parentId"],"beforeRevision":task["revision"],
                    "afterRevision":next["revision"],"beforeState":task["state"],"afterState":after["state"],
                    "beforeTitle":before["title"],"afterTitle":after["title"],"beforeSpan":before["sourceSpan"],
                    "afterSpan":after["sourceSpan"],"requiresApproval":requires_approval}));
            }
            next["sourceSpan"] = after["sourceSpan"].clone();
            updated.push(next);
        }
        if old.len() != updated.len() || new.len() != updated.len() {
            return Err("reviewed_source_structure_changed".into());
        }
        if let Some((id, _)) = proposals.first_key_value() {
            return Err(format!("reviewed_source_candidate_conflict: {id}"));
        }
        if rows.is_empty() {
            return Ok(None);
        }
        let mut preview = json!({"documentId":document.document_id,"documentPath":document.path,"previousVersionId":document.previous_id,
            "currentVersionId":document.current_id,"previousSha256":document.previous_hash,"currentSha256":document.current_hash,
            "beforeCounts":progress::counts(&basis),"afterCounts":progress::counts(&json!({"tasks":updated})),
            "rows":rows,"candidateIds":changed_candidates});
        let bound = json!({"preview":preview,"project":project,"basisId":basis_id,"basisVersion":basis["version"],
            "projectRevision":job["expectedProjectRevision"],"jobId":job["jobId"],"tasks":updated});
        preview["token"] = json!(sha256(bound.to_string().as_bytes()));
        Ok(Some(Plan {
            preview,
            tasks: updated,
            changed_candidates,
            approvals,
            current_hash: document.current_hash,
            previous_hash: document.previous_hash,
        }))
    }
}

fn same_document(db: &Connection, previous: &str, input: &Value) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM document_versions a JOIN document_versions b USING(document_id)
         WHERE a.version_id=?1 AND b.version_id=?2)",
        params![previous, input.as_str()], |row| row.get(0),
    ).map_err(err)
}

impl Plan {
    pub(super) fn apply(
        self,
        db: &Connection,
        job: &Value,
        batch: &str,
        approval: &Approval,
        selected: &[String],
    ) -> Result<(Value, Vec<SourceSpan>)> {
        if self.preview["token"] != approval.token {
            return Err("reviewed_source_version_conflict".into());
        }
        let approved = approval
            .approved_description_task_ids
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        if approved != self.approvals
            || approved.len() != approval.approved_description_task_ids.len()
            || selected.len() != self.changed_candidates.len()
            || selected.iter().collect::<BTreeSet<_>>() != self.changed_candidates.iter().collect()
        {
            return Err("reviewed_source_incomplete_approval".into());
        }
        let project = job["projectId"].as_str().ok_or("missing project")?;
        let basis = job["basisId"].as_str().ok_or("missing basis")?;
        let version = job["basisVersion"]
            .as_i64()
            .ok_or("missing basis version")?;
        let previous = self.preview["previousVersionId"]
            .as_str()
            .ok_or("missing previous version")?;
        let current = self.preview["currentVersionId"]
            .as_str()
            .ok_or("missing current version")?;
        let mut spans = Vec::with_capacity(self.tasks.len());
        for task in &self.tasks {
            progress::event(db, project, basis, version, task, Some(batch))?;
            spans.push(serde_json::from_value(task["sourceSpan"].clone()).map_err(err)?);
        }
        for candidate in &self.changed_candidates {
            db.execute(
                "INSERT INTO import_batch_items VALUES(?1,?2,?3)",
                params![batch, candidate, current],
            )
            .map_err(err)?;
        }
        for id in [previous, current] {
            db.execute(
                "INSERT OR IGNORE INTO document_version_pins VALUES(?1,?2)",
                params![id, format!("basis:{basis}:{version}")],
            )
            .map_err(err)?;
        }
        replace_binding(db, project, basis, version, previous, current)?;
        let applied_revision = job["expectedProjectRevision"]
            .as_i64()
            .and_then(|n| n.checked_add(1))
            .ok_or("invalid project revision")?;
        Ok((
            json!({"basisId":basis,"basisVersion":version,"appliedProjectRevision":applied_revision,
            "previousVersionId":previous,"currentVersionId":current,"previousSha256":self.previous_hash,
            "currentSha256":self.current_hash,"appliedAt":now(),"rows":self.preview["rows"]}),
            spans,
        ))
    }
}

fn replace_binding(
    db: &Connection,
    project: &str,
    basis: &str,
    version: i64,
    before: &str,
    after: &str,
) -> Result<()> {
    let rows = db.execute(
        "UPDATE progress_bases SET payload=json_set(payload,'$.sourceVersionIds',json(?1))
         WHERE project_id=?2 AND basis_id=?3 AND version=?4 AND json_extract(payload,'$.sourceVersionIds')=json(?5)",
        params![json!([after]).to_string(),project,basis,version,json!([before]).to_string()],
    ).map_err(err)?;
    if rows != 1 {
        return Err("reviewed_source_binding_conflict".into());
    }
    Ok(())
}

pub(super) fn undo_binding(
    db: &Connection,
    project: &str,
    batch: &str,
    binding: &Value,
) -> Result<()> {
    let basis = binding["basisId"]
        .as_str()
        .ok_or("missing reviewed basis")?;
    let version = binding["basisVersion"]
        .as_i64()
        .ok_or("missing reviewed version")?;
    if progress::load_basis(db, project, basis)?["version"] != version {
        return Err("undo_dependency_conflict: reviewed basis".into());
    }
    let later_change: bool = db
        .query_row(
            "SELECT EXISTS (
                SELECT 1 FROM basis_task_events e
                WHERE e.project_id=?1 AND e.basis_id=?2 AND e.version=?3 AND e.active=1
                    AND e.sequence>(SELECT MAX(sequence) FROM basis_task_events WHERE batch_id=?4)
             ) OR EXISTS (
                SELECT 1 FROM project_progress_points p JOIN import_batches b USING(batch_id)
                WHERE p.project_id=?1 AND p.basis_id=?2 AND p.version=?3 AND b.active=1
                    AND p.batch_id<>?4
                    AND p.rowid>(SELECT MIN(rowid) FROM project_progress_points WHERE batch_id=?4)
             )",
            params![project, basis, version, batch],
            |row| row.get(0),
        )
        .map_err(err)?;
    if later_change {
        return Err("undo_dependency_conflict: reviewed source".into());
    }
    replace_binding(
        db,
        project,
        basis,
        version,
        binding["currentVersionId"]
            .as_str()
            .ok_or("missing current version")?,
        binding["previousVersionId"]
            .as_str()
            .ok_or("missing previous version")?,
    )
}
