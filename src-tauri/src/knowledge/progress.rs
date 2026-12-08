// 진행 기준을 분리해 leaf 상태와 유효 근거를 집계하고 현재 변경 원장을 남긴다.
use super::{
    err, jobs,
    models::SourceSpan,
    official_observations::{self, Observation},
    KnowledgeService, Result,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VerificationEvidence {
    pub subject_revision: i64,
    pub success: bool,
    pub kind: String,
    pub source_span: SourceSpan,
    #[serde(default)]
    pub fixture: bool,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BasisTask {
    pub task_id: String,
    pub title: String,
    pub revision: i64,
    pub state: String,
    pub parent_id: Option<String>,
    pub source_span: Option<SourceSpan>,
    #[serde(default)]
    pub verification_evidence: Vec<VerificationEvidence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) legacy_verification_evidence: Vec<Value>,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProgressBasis {
    pub basis_id: String,
    pub version: i64,
    pub project_id: String,
    pub kind: String,
    pub name: String,
    pub tasks: Vec<BasisTask>,
    #[serde(default)]
    pub authoritative_source_ids: Vec<String>,
    #[serde(default)]
    pub source_version_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    expected_task_revision: i64,
    state: Option<String>,
    title: Option<String>,
    verification_evidence: Option<Vec<VerificationEvidence>>,
}
pub(crate) fn valid_state(s: &str) -> bool {
    matches!(
        s,
        "pending" | "inProgress" | "blocked" | "reportedComplete" | "cancelled"
    )
}
pub(crate) fn bump(c: &Connection, project: &str, expected: i64) -> Result<()> {
    if c.execute("UPDATE project_progress_control SET revision=revision+1 WHERE project_id=?1 AND revision=?2",params![project,expected]).map_err(err)?!=1{return Err("project_progress_revision_conflict".into())}
    Ok(())
}
pub(super) fn set_managed_basis(
    c: &Connection,
    project: &str,
    basis: &str,
    expected: i64,
) -> Result<()> {
    let mut control = jobs::control(c, project)?;
    bump(c, project, expected)?;
    control["defaultBasisId"] = json!(basis);
    control["autoSync"] = json!(false);
    c.execute(
        "UPDATE project_progress_control SET mode='managed',payload=?1 WHERE project_id=?2",
        params![control.to_string(), project],
    )
    .map_err(err)?;
    Ok(())
}
pub(crate) fn event(
    c: &Connection,
    project: &str,
    basis: &str,
    version: i64,
    task: &Value,
    batch: Option<&str>,
) -> Result<()> {
    let seq: i64 = c
        .query_row(
            "SELECT COALESCE(MAX(sequence),0)+1 FROM basis_task_events WHERE project_id=?1",
            [project],
            |r| r.get(0),
        )
        .map_err(err)?;
    c.execute(
        "INSERT INTO basis_task_events VALUES(?1,?2,?3,?4,?5,?6,?7,1,?8)",
        params![
            Uuid::new_v4().to_string(),
            project,
            seq,
            basis,
            version,
            task["taskId"].as_str().ok_or("missing task")?,
            batch,
            task.to_string()
        ],
    )
    .map_err(err)?;
    c.execute("UPDATE basis_tasks SET revision=?1,state=?2,payload=?3 WHERE basis_id=?4 AND version=?5 AND task_id=?6",params![task["revision"].as_i64(),task["state"].as_str(),task.to_string(),basis,version,task["taskId"].as_str()]).map_err(err)?;
    Ok(())
}
pub(crate) fn load_basis(c: &Connection, project: &str, id: &str) -> Result<Value> {
    load_basis_version(c, project, id, None)
}
pub(crate) fn load_basis_version(
    c: &Connection,
    project: &str,
    id: &str,
    requested: Option<i64>,
) -> Result<Value> {
    let (version,text):(i64,String)=c.query_row("SELECT version,payload FROM progress_bases WHERE project_id=?1 AND basis_id=?2 AND (?3 IS NULL OR version=?3) AND COALESCE(json_extract(payload,'$.inactive'),0)=0 ORDER BY version DESC LIMIT 1",params![project,id,requested],|r|Ok((r.get(0)?,r.get(1)?))).map_err(err)?;
    let mut basis: Value = serde_json::from_str(&text).map_err(err)?;
    let mut q = c
        .prepare("SELECT payload FROM basis_tasks WHERE basis_id=?1 AND version=?2 ORDER BY rowid")
        .map_err(err)?;
    let tasks = q
        .query_map(params![id, version], |r| r.get::<_, String>(0))
        .map_err(err)?
        .map(|v| serde_json::from_str::<Value>(&v.map_err(err)?).map_err(err))
        .collect::<Result<Vec<_>>>()?;
    basis["tasks"] = json!(tasks);
    Ok(basis)
}
pub(super) fn verified(task: &Value) -> bool {
    task["state"] == "reportedComplete"
        && (task["verificationEvidence"].as_array().is_some_and(|evidence| {
            evidence.iter().any(|proof| {
                proof["success"] == true
                    && proof["fixture"] != true
                    && proof["subjectRevision"] == task["revision"]
            })
        }) || (task["revision"] == 1
            && task["legacyVerificationEvidence"]
                .as_array()
                .is_some_and(|evidence| !evidence.is_empty())))
}

pub(super) fn counted_leaves(basis: &Value) -> Vec<&Value> {
    let Some(tasks) = basis["tasks"].as_array() else {
        return Vec::new();
    };
    tasks
        .iter()
        .filter(|t| t["state"] != "cancelled")
        .filter(|t| !tasks.iter().any(|child| child["parentId"] == t["taskId"]))
        .collect()
}

pub fn counts(basis: &Value) -> Value {
    let leaves = counted_leaves(basis);
    json!({"total":leaves.len(),"verified":leaves.iter().filter(|t|verified(t)).count(),"reportedComplete":leaves.iter().filter(|t|t["state"]=="reportedComplete"&&!verified(t)).count(),"inProgress":leaves.iter().filter(|t|t["state"]=="inProgress").count(),"blocked":leaves.iter().filter(|t|t["state"]=="blocked").count()})
}
impl KnowledgeService {
    pub fn is_managed_project(&self, id: &str) -> Result<bool> {
        self.db()?
            .query_row(
                "SELECT mode='managed' FROM project_progress_control WHERE project_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map(|v| v.unwrap_or(false))
            .map_err(err)
    }
    pub fn save_progress_basis(&self, value: Value, expected: i64) -> Result<Value> {
        let basis: ProgressBasis = serde_json::from_value(value).map_err(err)?;
        let project = basis.project_id.clone();
        let mut c = self.db()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        self.require_project(&project)?;
        jobs::control(&tx, &project)?;
        self.insert_basis(&tx, basis, None)?;
        bump(&tx, &project, expected)?;
        tx.commit().map_err(err)?;
        self.get_project_progress(&project, None)
    }
    pub(crate) fn insert_basis(
        &self,
        c: &Connection,
        basis: ProgressBasis,
        batch: Option<&str>,
    ) -> Result<()> {
        self.insert_basis_inner(c, basis, batch, false)
    }
    pub(super) fn insert_refresh_cutover_basis(
        &self,
        c: &Connection,
        basis: ProgressBasis,
    ) -> Result<()> {
        self.insert_basis_inner(c, basis, None, true)
    }
    fn insert_basis_inner(
        &self,
        c: &Connection,
        mut basis: ProgressBasis,
        batch: Option<&str>,
        preserve_legacy_evidence: bool,
    ) -> Result<()> {
        if basis.version < 1
            || basis.basis_id.trim().is_empty()
            || basis.name.trim().is_empty()
            || basis.tasks.len() > 5000
            || !matches!(
                basis.kind.as_str(),
                "summary" | "development" | "feature" | "acceptance" | "legacy"
            )
        {
            return Err("invalid progress basis".into());
        }
        self.require_project(&basis.project_id)?;
        let old:Option<(String,i64,String)>=c.query_row("SELECT project_id,version,kind FROM progress_bases WHERE basis_id=?1 ORDER BY version DESC LIMIT 1",[&basis.basis_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(err)?;
        if let Some((p, version, kind)) = old {
            if p != basis.project_id || kind != basis.kind {
                return Err("changed semantics requires a new basisId".into());
            }
            if basis.version != version + 1 {
                return Err("basis_version_conflict".into());
            }
        } else if basis.version != 1 {
            return Err("first basis version must be 1".into());
        }
        let ids: HashSet<_> = basis.tasks.iter().map(|t| t.task_id.clone()).collect();
        if ids.len() != basis.tasks.len() {
            return Err("duplicate basis task".into());
        }
        let parents: HashMap<_, _> = basis
            .tasks
            .iter()
            .map(|t| (t.task_id.clone(), t.parent_id.clone()))
            .collect();
        for task in &basis.tasks {
            if task.task_id.trim().is_empty()
                || task.title.trim().is_empty()
                || task.revision < 1
                || !valid_state(&task.state)
            {
                return Err("invalid basis task".into());
            }
            let mut seen = HashSet::new();
            let mut parent = task.parent_id.as_ref();
            while let Some(id) = parent {
                if !ids.contains(id) || id == &task.task_id || !seen.insert(id) {
                    return Err("invalid task hierarchy".into());
                }
                parent = parents[id].as_ref();
            }
        }
        for source in &basis.authoritative_source_ids {
            let payload: String = c
                .query_row(
                    "SELECT payload FROM document_sources WHERE source_id=?1",
                    [source],
                    |r| r.get(0),
                )
                .map_err(err)?;
            let s: Value = serde_json::from_str(&payload).map_err(err)?;
            if s["archived"] == true
                || s["enabled"] != true
                || (s["scope"] == "project" && s["projectId"] != basis.project_id)
            {
                return Err("basis source unavailable".into());
            }
        }
        for version in &basis.source_version_ids {
            let ok:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM document_versions v JOIN document_project_links l USING(document_id) WHERE v.version_id=?1 AND l.project_id=?2 AND l.review_state='accepted')",params![version,basis.project_id],|r|r.get(0)).map_err(err)?;
            if !ok {
                return Err("foreign basis source version".into());
            }
        }
        for task in &mut basis.tasks {
            if !preserve_legacy_evidence && !task.legacy_verification_evidence.is_empty() {
                return Err("legacy verification evidence is migration-only".into());
            }
            let old:Option<String>=c.query_row("SELECT payload FROM basis_tasks WHERE basis_id=?1 AND task_id=?2 ORDER BY version DESC LIMIT 1",params![basis.basis_id,task.task_id],|r|r.get(0)).optional().map_err(err)?;
            if let Some(old) = old {
                let old: Value = serde_json::from_str(&old).map_err(err)?;
                let rev = old["revision"].as_i64().ok_or("invalid task revision")?;
                if old["title"] != task.title && task.revision <= rev {
                    task.revision = rev + 1
                } else if task.revision < rev {
                    return Err("task revision cannot decrease".into());
                }
                task.legacy_verification_evidence = old["legacyVerificationEvidence"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
            }
            self.validate_task_evidence(c, &basis.project_id, task)?;
        }
        let mut value = serde_json::to_value(&basis).map_err(err)?;
        value["createdByBatch"] = json!(batch);
        c.execute(
            "INSERT INTO progress_bases VALUES(?1,?2,?3,?4,?5)",
            params![
                basis.basis_id,
                basis.version,
                basis.project_id,
                basis.kind,
                value.to_string()
            ],
        )
        .map_err(err)?;
        for version in &basis.source_version_ids {
            c.execute(
                "INSERT OR IGNORE INTO document_version_pins VALUES(?1,?2)",
                params![
                    version,
                    format!("basis:{}:{}", basis.basis_id, basis.version)
                ],
            )
            .map_err(err)?;
        }
        for task in &basis.tasks {
            let value = serde_json::to_value(task).map_err(err)?;
            c.execute(
                "INSERT INTO basis_tasks VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    basis.basis_id,
                    basis.version,
                    task.task_id,
                    task.revision,
                    task.state,
                    value.to_string()
                ],
            )
            .map_err(err)?;
            event(
                c,
                &basis.project_id,
                &basis.basis_id,
                basis.version,
                &value,
                batch,
            )?;
        }
        Ok(())
    }
    pub(crate) fn validate_task_evidence(
        &self,
        c: &Connection,
        project: &str,
        task: &BasisTask,
    ) -> Result<()> {
        let spans: Vec<_> = task
            .verification_evidence
            .iter()
            .map(|e| e.source_span.clone())
            .chain(task.source_span.clone())
            .collect();
        for span in spans {
            let valid:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM document_versions v JOIN document_project_links l USING(document_id) WHERE v.version_id=?1 AND v.sha256=?2 AND l.project_id=?3 AND l.review_state='accepted' AND v.kind!='generatedPublication' AND (l.method!='crossChecked' OR json_extract(v.payload,'$.crossCheckedProject')=l.project_id))",params![span.version_id,span.sha256,project],|r|r.get(0)).map_err(err)?;
            if !valid {
                return Err("foreign evidence".into());
            }
            let job = json!({"inputs":[{"versionId":span.version_id,"sha256":span.sha256}]});
            self.validate_spans(&job, std::slice::from_ref(&span))?;
            c.execute(
                "INSERT OR IGNORE INTO document_version_pins VALUES(?1,?2)",
                params![
                    span.version_id,
                    format!("task:{project}:{}:{}", task.task_id, task.revision)
                ],
            )
            .map_err(err)?;
        }
        for evidence in &task.verification_evidence {
            if evidence.subject_revision < 1
                || !matches!(evidence.kind.as_str(), "automated" | "manual" | "review")
            {
                return Err("invalid verification evidence".into());
            }
        }
        Ok(())
    }
    pub fn update_progress_task(
        &self,
        project: &str,
        basis: &str,
        version: i64,
        task_id: &str,
        change: Value,
        expected: i64,
    ) -> Result<Value> {
        let change: Change = serde_json::from_value(change).map_err(err)?;
        let mut c = self.db()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        self.require_project(project)?;
        let b = load_basis(&tx, project, basis)?;
        if b["version"] != version {
            return Err("basis_version_conflict".into());
        }
        let mut task: BasisTask = serde_json::from_value(
            b["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["taskId"] == task_id)
                .cloned()
                .ok_or("task missing")?,
        )
        .map_err(err)?;
        if task.revision != change.expected_task_revision {
            return Err("task_revision_conflict".into());
        }
        if let Some(state) = change.state {
            if !valid_state(&state) {
                return Err("invalid task state".into());
            }
            task.state = state
        }
        if let Some(title) = change.title {
            if title.trim().is_empty() {
                return Err("empty task title".into());
            }
            if title != task.title {
                task.revision += 1;
                task.title = title
            }
        }
        if let Some(evidence) = change.verification_evidence {
            task.verification_evidence = evidence
        }
        self.validate_task_evidence(&tx, project, &task)?;
        let value = serde_json::to_value(task).map_err(err)?;
        event(&tx, project, basis, version, &value, None)?;
        bump(&tx, project, expected)?;
        tx.commit().map_err(err)?;
        self.get_project_progress(project, Some(basis))
    }
    pub fn get_project_progress(&self, project: &str, basis_id: Option<&str>) -> Result<Value> {
        self.require_project(project)?;
        let c = self.db()?;
        let ctl = jobs::control(&c, project)?;
        let mut q=c.prepare("SELECT DISTINCT basis_id FROM progress_bases WHERE project_id=?1 AND COALESCE(json_extract(payload,'$.inactive'),0)=0 ORDER BY rowid").map_err(err)?;
        let ids = q
            .query_map([project], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        let mut versions=c.prepare("SELECT version FROM progress_bases WHERE project_id=?1 AND basis_id=?2 AND COALESCE(json_extract(payload,'$.inactive'),0)=0 ORDER BY version DESC").map_err(err)?;
        let bases = ids
            .iter()
            .map(|id| -> Result<Value> {
                let mut basis = load_basis(&c, project, id)?;
                let available = versions
                    .query_map(params![project, id], |row| row.get::<_, i64>(0))
                    .map_err(err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(err)?;
                basis["versions"] = json!(available);
                Ok(basis)
            })
            .collect::<Result<Vec<_>>>()?;
        let selected = basis_id
            .or_else(|| ctl["defaultBasisId"].as_str())
            .or_else(|| ids.first().map(String::as_str));
        let basis = selected
            .and_then(|id| bases.iter().find(|b| b["basisId"] == id))
            .cloned()
            .unwrap_or(Value::Null);
        if basis_id.is_some() && basis.is_null() {
            return Err("basis missing".into());
        }
        let count = counts(&basis);
        let total = count["total"].as_f64().unwrap_or(0.);
        let ratio = |n: f64| {
            if total > 0. {
                json!(n / total)
            } else {
                Value::Null
            }
        };
        let (freshness, at) = self.basis_freshness(&c, &basis)?;
        let mut basis = basis;
        if let Some(tasks) = basis.get_mut("tasks").and_then(Value::as_array_mut) {
            for t in tasks {
                t["verified"] = json!(verified(t));
            }
        }
        Ok(
            json!({"projectId":project,"revision":ctl["revision"],"mode":ctl["mode"],"basis":basis,"bases":bases,"counts":count,"reportRatio":ratio(count["verified"].as_f64().unwrap_or(0.)+count["reportedComplete"].as_f64().unwrap_or(0.)),"verifiedRatio":ratio(count["verified"].as_f64().unwrap_or(0.)),"sourceFreshness":freshness,"sourceCheckedAt":at}),
        )
    }
    fn basis_freshness(
        &self,
        c: &Connection,
        basis: &Value,
    ) -> Result<(&'static str, Option<String>)> {
        let Some(sources) = basis["authoritativeSourceIds"]
            .as_array()
            .filter(|s| !s.is_empty())
        else {
            return Ok(("unlinked", None));
        };
        let Some(versions) = basis["sourceVersionIds"]
            .as_array()
            .filter(|v| !v.is_empty())
        else {
            return Ok(("unlinked", None));
        };
        let interval = super::store::config(c)?["nasIntervalSec"]
            .as_i64()
            .unwrap_or(30);
        let mut checked = Vec::new();
        let mut covered = HashSet::new();
        let mut changed = false;
        for id in versions {
            let document = c.query_row(
                "SELECT d.document_id, d.source_id, active.version_id, active.sha256, v.sha256,
                        json_extract(s.payload,'$.location'),
                        CASE WHEN json_extract(scan.payload,'$.state')='online'
                             AND json_extract(d.payload,'$.lastSeenAt')=json_extract(scan.payload,'$.lastSuccessAt')
                             THEN json_extract(scan.payload,'$.lastSuccessAt') END
                 FROM document_versions v
                 JOIN documents d USING(document_id)
                 JOIN document_versions active ON active.document_id=d.document_id
                     AND active.sha256=json_extract(d.payload,'$.sha256')
                 JOIN document_sources s USING(source_id)
                 JOIN document_project_links l ON l.document_id=d.document_id AND l.project_id=?2
                 LEFT JOIN document_scan_state scan USING(source_id)
                 WHERE v.version_id=?1 AND l.review_state='accepted'
                   AND json_extract(s.payload,'$.enabled')=1 AND json_extract(s.payload,'$.archived') IS NOT 1
                   AND (json_extract(s.payload,'$.scope')='global'
                        OR (json_extract(s.payload,'$.scope')='project' AND json_extract(s.payload,'$.projectId')=l.project_id))
                   AND (l.method!='crossChecked'
                        OR (json_extract(v.payload,'$.crossCheckedProject')=l.project_id
                            AND json_extract(active.payload,'$.crossCheckedProject')=l.project_id))",
                params![id.as_str(), basis["projectId"].as_str()],
                |row| Ok((
                    row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?, row.get::<_, String>(4)?, row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                )),
            ).optional().map_err(err)?;
            let Some((document, source, current_id, hash, applied_hash, location, legacy_at)) =
                document
            else {
                return Ok(("stale", None));
            };
            if !sources.iter().any(|id| id == &source) {
                return Ok(("unlinked", None));
            }
            let (at, floor) =
                match official_observations::observation(c, &document, &current_id, &hash, None)? {
                    Observation::Confirmed(at) => {
                        (Some(at), official_observations::MIN_FRESH_SECONDS)
                    }
                    Observation::Unrecorded => (legacy_at, 30),
                    Observation::Invalid => (None, 30),
                };
            let Some(at) = at else {
                return Ok(("stale", None));
            };
            let source_interval = if location == "nas" { interval } else { 5 };
            if !official_observations::recent(&at, source_interval.saturating_mul(3).max(floor)) {
                return Ok(("stale", None));
            }
            changed |= hash != applied_hash;
            covered.insert(source);
            checked.push(at);
        }
        if !sources
            .iter()
            .all(|source| source.as_str().is_some_and(|id| covered.contains(id)))
        {
            return Ok(("unlinked", None));
        }
        if changed {
            return Ok(("unappliedChange", None));
        }
        Ok(("fresh", checked.into_iter().min()))
    }
    pub fn activate_managed_progress(
        &self,
        project: &str,
        basis: &str,
        expected: i64,
    ) -> Result<Value> {
        let mut c = self.db()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        self.require_project(project)?;
        load_basis(&tx, project, basis)?;
        set_managed_basis(&tx, project, basis, expected)?;
        tx.commit().map_err(err)?;
        self.get_project_progress(project, None)
    }
    pub fn record_observed_progress(&self) -> Result<Value> {
        self.record_observed_progress_for(None)
    }

    pub(super) fn record_observed_progress_for(
        &self,
        scope: Option<&HashMap<String, HashSet<String>>>,
    ) -> Result<Value> {
        let reg = self.engine.registry()?;
        let mut written = 0;
        for project in reg["projects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["archived"] != true)
        {
            let id = project["id"].as_str().ok_or("invalid project")?;
            if scope.is_some_and(|selected| !selected.contains_key(id)) {
                continue;
            }
            if !self.is_managed_project(id)? {
                continue;
            }
            let view = self.get_project_progress(id, None)?;
            for b in view["bases"].as_array().unwrap() {
                let basis_id = b["basisId"].as_str().ok_or("basis missing")?;
                if scope
                    .and_then(|selected| selected.get(id))
                    .is_some_and(|bases| !bases.contains(basis_id))
                {
                    continue;
                }
                let mut c = self.db()?;
                let tx = c
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(err)?;
                let b = load_basis(&tx, id, basis_id)?;
                let (fresh, at) = self.basis_freshness(&tx, &b)?;
                if fresh != "fresh" {
                    continue;
                }
                let at = at.ok_or("missing source checked time")?;
                let time = chrono::DateTime::parse_from_rfc3339(&at).map_err(err)?;
                let date = time.with_timezone(&chrono::Local).date_naive().to_string();
                let count = counts(&b);
                let reviewed: Option<(String, String)> = tx.query_row(
                    "SELECT batch.batch_id, p.date
                     FROM project_progress_points p JOIN import_batches batch USING(batch_id)
                     WHERE p.project_id=?1 AND p.basis_id=?2 AND p.version=?3
                        AND batch.active=1 AND json_extract(p.payload,'$.approvedCurrent')=1
                        AND json_array(json_extract(batch.payload,'$.sourceBinding.currentVersionId'))=json(?4)
                        AND json_extract(p.payload,'$.counts')=json(?5)
                     ORDER BY batch.rowid DESC LIMIT 1",
                    params![id,b["basisId"].as_str(),b["version"].as_i64(),b["sourceVersionIds"].to_string(),count.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                ).optional().map_err(err)?;
                // 같은 날의 승인 관측이 대표 집계이며, 이전 독립 관측은 취소에 필요하다.
                if reviewed.as_ref().is_some_and(|(_, applied_date)| *applied_date == date) {
                    continue;
                }
                let mut spans = Vec::new();
                for version in b["sourceVersionIds"].as_array().into_iter().flatten() {
                    let version = version.as_str().ok_or("invalid source version")?;
                    let hash: String = tx
                        .query_row(
                            "SELECT sha256 FROM document_versions WHERE version_id=?1",
                            [version],
                            |r| r.get(0),
                        )
                        .map_err(err)?;
                    let lines = self.document_text(version)?.lines().count();
                    if lines > 0 {
                        spans.push(json!({"versionId":version,"sha256":hash,"locator":{"lines":{"start":1,"end":lines}}}));
                    }
                }
                let batch = reviewed.as_ref().map(|(batch, _)| batch.as_str());
                let mut point_id = format!(
                    "observed:{id}:{}:{}:{date}",
                    b["basisId"].as_str().unwrap(),
                    b["version"]
                );
                if let Some(batch) = batch {
                    point_id.push(':');
                    point_id.push_str(batch);
                }
                let point = json!({"date":date,"basisVersion":b["version"],"counts":count,"origin":"observed","coverage":"complete","sourceSpans":spans,"capturedAt":at,"scopeFingerprint":super::daily_history::fingerprint(&b)});
                tx.execute("INSERT INTO project_progress_points VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'observed',?9,?10) ON CONFLICT(point_id) DO UPDATE SET total=excluded.total,verified=excluded.verified,reported=excluded.reported,payload=excluded.payload WHERE julianday(json_extract(excluded.payload,'$.capturedAt'))>julianday(json_extract(project_progress_points.payload,'$.capturedAt'))",params![point_id,id,b["basisId"].as_str(),b["version"].as_i64(),date,count["total"].as_i64(),count["verified"].as_i64(),count["reportedComplete"].as_i64(),batch,point.to_string()]).map_err(err)?;
                tx.commit().map_err(err)?;
                written += 1;
            }
        }
        Ok(json!({"written":written}))
    }
}
