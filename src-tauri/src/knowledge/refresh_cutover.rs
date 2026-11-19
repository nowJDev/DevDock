// 기존 프로젝트의 표시 집계를 확인한 뒤 선택한 관리 기준으로 전환한다.
use super::{
    err,
    progress::{self, BasisTask, ProgressBasis},
    scanner::sha256,
    KnowledgeService, Result,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::HashSet;
use uuid::Uuid;

const CONFLICT: &str = "refresh_cutover_conflict";

struct Cutover {
    preview: Value,
    copied_basis: Option<ProgressBasis>,
    expected_revision: i64,
}

fn task_text<'a>(task: &'a Value, key: &str) -> Result<&'a str> {
    task[key]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| format!("레거시 작업의 {key} 항목을 확인할 수 없습니다."))
}

fn copy_legacy_basis(project: &str, snapshot: &Value) -> Result<ProgressBasis> {
    let original = snapshot["tasks"]
        .as_array()
        .ok_or("레거시 작업을 확인할 수 없습니다.")?;
    let ids = original
        .iter()
        .map(|task| task_text(task, "id"))
        .collect::<Result<HashSet<_>>>()?;
    let tasks = original
        .iter()
        .map(|old| {
            Ok(BasisTask {
                task_id: task_text(old, "id")?.to_owned(),
                title: task_text(old, "title")?.to_owned(),
                revision: 1,
                state: task_text(old, "state")?.to_owned(),
                parent_id: old["parentId"]
                    .as_str()
                    .filter(|parent| ids.contains(*parent))
                    .map(str::to_owned),
                source_span: None,
                verification_evidence: Vec::new(),
                legacy_verification_evidence: old["verificationEvidence"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(ProgressBasis {
        basis_id: String::new(),
        version: 1,
        project_id: project.into(),
        kind: "legacy".into(),
        name: snapshot["trackingBasis"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("기존 프로젝트 집계")
            .into(),
        tasks,
        authoritative_source_ids: Vec::new(),
        source_version_ids: Vec::new(),
    })
}

impl KnowledgeService {
    fn refresh_cutover(
        &self,
        c: &Connection,
        project: &str,
        basis_id: Option<&str>,
        read: &Value,
    ) -> Result<Cutover> {
        let (expected_revision, mode) = c
            .query_row(
                "SELECT revision,mode FROM project_progress_control WHERE project_id=?1",
                [project],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(err)?
            .unwrap_or_else(|| (0, "legacy".into()));
        if mode != "legacy" {
            return Err("이미 관리 기준을 사용 중인 프로젝트입니다.".into());
        }
        let snapshot = read["projects"].get(0).ok_or("project unavailable")?;
        if snapshot["sourceErrors"]
            .as_array()
            .is_some_and(|errors| !errors.is_empty())
        {
            return Err("프로젝트 집계 원본을 읽은 뒤 다시 시도해 주세요.".into());
        }
        let current_counts = json!({
            "total":snapshot["total"],"verified":snapshot["verified"],
            "reportedComplete":snapshot["reportedComplete"],"inProgress":snapshot["inProgress"],
            "blocked":snapshot["blocked"]
        });
        let copied_basis = if basis_id.is_none() {
            Some(copy_legacy_basis(project, snapshot)?)
        } else {
            None
        };
        let selected = match basis_id {
            Some(id) => progress::load_basis(c, project, id)?,
            None => serde_json::to_value(&copied_basis).map_err(err)?,
        };
        let proposed_counts = progress::counts(&selected);
        if copied_basis.is_some() && current_counts != proposed_counts {
            return Err("기존 집계를 동일하게 복제할 수 없습니다.".into());
        }
        let token = sha256(
            &serde_json::to_vec(&json!({
                "projectId":project,"registryRevision":read["registryRevision"],
                "expectedRevision":expected_revision,"snapshot":snapshot,"basis":selected
            }))
            .map_err(err)?,
        );
        Ok(Cutover {
            preview: json!({
                "projectId":project,"basisId":basis_id,"basisName":selected["name"],
                "currentCounts":current_counts,"proposedCounts":proposed_counts,"token":token
            }),
            copied_basis,
            expected_revision,
        })
    }

    pub fn preview_refresh_cutover(&self, project: &str, basis_id: Option<&str>) -> Result<Value> {
        let read = self.engine.refresh_cutover_snapshot(project)?;
        Ok(self
            .refresh_cutover(&self.db()?, project, basis_id, &read)?
            .preview)
    }

    pub fn apply_refresh_cutover(
        &self,
        project: &str,
        basis_id: Option<&str>,
        token: &str,
    ) -> Result<Value> {
        // 외부 원본을 읽는 동안 SQLite 쓰기 잠금을 유지하지 않는다.
        let read = self.engine.refresh_cutover_snapshot(project)?;
        let mut c = self.db()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        if read["registryRevision"] != self.engine.registry()?["revision"] {
            return Err(CONFLICT.into());
        }
        let cutover = self.refresh_cutover(&tx, project, basis_id, &read)?;
        if cutover.preview["token"] != token {
            return Err(CONFLICT.into());
        }
        let id = if let Some(mut basis) = cutover.copied_basis {
            basis.basis_id = Uuid::new_v4().to_string();
            let id = basis.basis_id.clone();
            self.insert_refresh_cutover_basis(&tx, basis)?;
            id
        } else {
            basis_id.ok_or(CONFLICT)?.to_owned()
        };
        progress::set_managed_basis(&tx, project, &id, cutover.expected_revision)?;
        tx.commit().map_err(err)?;
        self.get_project_progress(project, None)
    }
}
