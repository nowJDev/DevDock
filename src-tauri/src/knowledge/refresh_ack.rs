// 진행 상태를 변경하지 않고 사용자가 확인한 문서 버전을 기록한다.
use super::{err, now, KnowledgeService, Result};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::HashSet;

impl KnowledgeService {
    pub fn acknowledge_refresh_documents(
        &self,
        project_id: &str,
        version_ids: &[String],
        expected_revision: i64,
    ) -> Result<Value> {
        if version_ids.is_empty()
            || version_ids.len() > 100
            || version_ids.iter().any(|id| id.trim().is_empty())
        {
            return Err("확인할 문서 버전을 1개 이상 100개 이하로 선택해 주세요.".into());
        }
        let mut seen = HashSet::new();
        let versions: Vec<_> = version_ids
            .iter()
            .filter(|id| seen.insert(id.as_str()))
            .collect();

        let mut connection = self.db()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        self.require_project(project_id)?;
        let revision = transaction
            .query_row(
                "SELECT revision FROM project_progress_control WHERE project_id=?1",
                [project_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(err)?
            .unwrap_or(0);
        if revision != expected_revision {
            return Err("project_progress_revision_conflict".into());
        }

        self.validate_current_progress_inputs(
            &transaction,
            &json!({"projectId":project_id,"inputVersionIds":versions}),
        )?;
        let bindings = super::refresh_changes::basis_documents(&transaction, project_id)?;
        let acknowledged_at = now();
        for version in &versions {
            let (generated, document): (bool, String) = transaction
                .query_row(
                    "SELECT kind='generatedPublication',document_id FROM document_versions WHERE version_id=?1",
                    [version],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(err)?;
            if generated {
                return Err("DevDock 게시 결과는 진행 자료 확인 대상에 포함되지 않습니다.".into());
            }
            if bindings
                .get(&document)
                .is_some_and(|bases| bases.iter().any(|(_, _, development)| *development))
            {
                return Err("공식 개발 원문은 원문 변경 검토에서 확인해 주세요.".into());
            }
            transaction
                .execute(
                    "INSERT INTO project_refresh_acknowledgments (project_id,version_id,acknowledged_at)
                     VALUES (?1,?2,?3) ON CONFLICT (project_id,version_id) DO NOTHING",
                    params![project_id, version, acknowledged_at],
                )
                .map_err(err)?;
        }
        transaction.commit().map_err(err)?;
        Ok(json!({
            "projectId":project_id,"versionIds":versions,"acknowledged":versions.len(),"revision":revision
        }))
    }
}
