// 공식 원문의 상태와 출처 버전이 함께 반영되고 취소되는지 검증한다.
use devdock_core::{knowledge::KnowledgeService, service::Engine};
use serde_json::{json, Value};
use std::{fs, path::Path};

const NAME: &str = "VTS_PC_VR_통합_뷰어_진행_체크리스트.md";

struct Fixture {
    _dir: tempfile::TempDir,
    knowledge: KnowledgeService,
    path: std::path::PathBuf,
    old: Value,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("documents");
        fs::create_dir(&root).unwrap();
        let path = root.join(NAME);
        fs::write(&path, "# 통합\n- [ ] W7-01. 빌드\n- [ ] W7-04. 반복 검증\n").unwrap();
        let engine = Engine::open(dir.path().join("data")).unwrap();
        engine.mutate(json!({"entity":"project","action":"upsert","value":{"id":"p","name":"P","root":root}}), None).unwrap();
        let knowledge = engine
            .knowledge()
            .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
        knowledge
            .upsert_document_source(
                json!({"sourceId":"s","scope":"project","projectId":"p","location":"local",
            "root":root,"roles":["checklist"],"enabled":true}),
                0,
            )
            .unwrap();
        knowledge.scan_document_sources(&[], true).unwrap();
        let old =
            knowledge.list_project_documents("p", 0).unwrap()["documents"][0]["versionId"].clone();
        knowledge
            .save_progress_basis(
                json!({"basisId":"dev","version":1,"projectId":"p","name":"개발",
            "kind":"development","authoritativeSourceIds":["s"],"sourceVersionIds":[old],
            "tasks":[{"taskId":"W7-01","title":"공식 빌드","revision":1,"state":"pending"},
                     {"taskId":"W7-04","title":"공식 반복 검증","revision":1,"state":"pending"}]}),
                0,
            )
            .unwrap();
        knowledge.activate_managed_progress("p", "dev", 1).unwrap();
        Self {
            _dir: dir,
            knowledge,
            path,
            old,
        }
    }

    fn publish(&self, text: &str) -> (Value, Value) {
        fs::write(&self.path, text).unwrap();
        self.knowledge.scan_document_sources(&[], true).unwrap();
        let latest = self.knowledge.list_project_documents("p", 0).unwrap()["documents"][0]
            ["versionId"]
            .clone();
        let job = self
            .knowledge
            .create_analysis_job(
                json!({"projectId":"p","basisId":"dev","inputVersionIds":[latest]}),
            )
            .unwrap();
        (
            latest,
            self.knowledge
                .parse_analysis_job(job["jobId"].as_str().unwrap())
                .unwrap(),
        )
    }

    fn select(preview: &Value, approved: &[&str]) -> Value {
        let source = &preview["sourceRefresh"];
        assert!(source["token"].is_string(), "{preview}");
        json!({"jobId":preview["jobId"],"candidateIds":source["candidateIds"],"mode":"current",
            "expectedProjectRevision":preview["expectedProjectRevision"],"idempotencyKey":"reviewed-test",
            "sourceRefresh":{"token":source["token"],"approvedDescriptionTaskIds":approved}})
    }

    fn view(&self) -> Value {
        self.knowledge.get_project_progress("p", None).unwrap()
    }
}

#[test]
fn reviewed_states_and_source_bind_atomically_then_undo() {
    let f = Fixture::new();
    let (latest, preview) =
        f.publish("# 통합\n- [x] W7-01. 빌드 성공 기록\n- [-] W7-04. 실기 대기\n");
    assert_eq!(
        preview["sourceRefresh"]["rows"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        preview["sourceRefresh"]["beforeCounts"]["reportedComplete"],
        0
    );
    assert_eq!(preview["sourceRefresh"]["afterCounts"]["inProgress"], 1);
    assert!(f
        .knowledge
        .apply_import(Fixture::select(&preview, &[]))
        .is_err());
    assert_eq!(f.view()["basis"]["sourceVersionIds"], json!([f.old]));
    let decision = Fixture::select(&preview, &["W7-04"]);
    let first = f.knowledge.apply_import(decision.clone()).unwrap();
    let again = f.knowledge.apply_import(decision).unwrap();
    assert_eq!(first["batchId"], again["batchId"]);
    let view = f.view();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([latest]));
    assert_eq!(view["basis"]["tasks"][0]["revision"], 2);
    assert_eq!(view["basis"]["tasks"][1]["title"], "공식 반복 검증");
    assert_eq!(view["basis"]["tasks"][1]["sourceSpan"]["versionId"], latest);
    assert_eq!(view["counts"]["verified"], 0);
    assert_eq!(view["sourceFreshness"], "fresh");
    f.knowledge
        .undo_import(
            first["batchId"].as_str().unwrap(),
            view["revision"].as_i64().unwrap(),
        )
        .unwrap();
    let view = f.view();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([f.old]));
    assert_eq!(view["counts"]["reportedComplete"], 0);
    assert_eq!(view["sourceFreshness"], "unappliedChange");
}

#[test]
fn description_only_can_be_bound_without_state_candidates() {
    let f = Fixture::new();
    let (latest, preview) = f.publish("# 통합\n- [ ] W7-01. 빌드\n- [ ] W7-04. 새 설명\n");
    let request = Fixture::select(&preview, &["W7-04"]);
    assert_eq!(request["candidateIds"], json!([]));
    f.knowledge.apply_import(request).unwrap();
    let view = f.view();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([latest]));
    assert_eq!(view["basis"]["tasks"][1]["revision"], 1);
    assert_eq!(view["basis"]["tasks"][1]["sourceSpan"]["versionId"], latest);
}

#[test]
fn changed_file_after_preview_blocks_apply() {
    let f = Fixture::new();
    let (_, preview) = f.publish("# 통합\n- [x] W7-01. 빌드\n- [-] W7-04. 실기 대기\n");
    let request = Fixture::select(&preview, &["W7-04"]);
    fs::write(
        &f.path,
        "# 통합\n- [x] W7-01. 빌드\n- [ ] W7-04. 확인 대기\n",
    )
    .unwrap();
    assert!(f.knowledge.apply_import(request).is_err());
    let view = f.view();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([f.old]));
    assert_eq!(view["counts"]["reportedComplete"], 0);
}

#[test]
fn previously_bound_file_can_be_reviewed_as_an_ordinary_current_input() {
    let f = Fixture::new();
    let (old_input, _) = f.publish("# 통합\n- [x] W7-01. 빌드\n- [ ] W7-04. 반복 검증\n");
    let replacement = f.path.with_file_name("current-checklist.md");
    fs::write(
        replacement,
        "# 개발\n- [ ] W7-01. 빌드\n- [ ] W7-04. 반복 검증\n",
    )
    .unwrap();
    f.knowledge.scan_document_sources(&[], true).unwrap();
    let listed = f.knowledge.list_project_documents("p", 0).unwrap();
    let next_id = listed["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|doc| doc["path"] == "current-checklist.md")
        .unwrap()["versionId"]
        .clone();
    f.knowledge
        .save_progress_basis(
            json!({
                "basisId":"dev","version":2,"projectId":"p","name":"개발","kind":"development",
                "authoritativeSourceIds":["s"],"sourceVersionIds":[next_id],
                "tasks":[{"taskId":"W7-01","title":"공식 빌드","revision":1,"state":"pending"},
                         {"taskId":"W7-04","title":"공식 반복 검증","revision":1,"state":"pending"}]
            }),
            2,
        )
        .unwrap();

    let job = f
        .knowledge
        .create_analysis_job(json!({"projectId":"p","basisId":"dev","inputVersionIds":[old_input]}))
        .unwrap();
    let id = job["jobId"].as_str().unwrap();
    let parsed = f.knowledge.parse_analysis_job(id).unwrap();
    let candidate = parsed["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| {
            candidate["kind"] == "currentTaskUpdate"
                && candidate["proposedChanges"]["taskId"] == "W7-01"
        })
        .unwrap()["candidateId"]
        .as_str()
        .unwrap();
    f.knowledge
        .review_import_candidate(id, candidate, "accepted", None, "원문 확인", 3)
        .unwrap();
    f.knowledge
        .apply_import(json!({
            "jobId":id,"candidateIds":[candidate],"expectedProjectRevision":3,
            "idempotencyKey":"former-official-reference","mode":"current","recheckSources":true
        }))
        .unwrap();
    let view = f.view();
    assert_eq!(view["counts"]["reportedComplete"], 1);
    assert_eq!(view["basis"]["sourceVersionIds"], json!([next_id]));
}

#[test]
fn excluded_official_source_stays_pending_and_reference_acknowledgment_is_refused() {
    let f = Fixture::new();
    let (latest, preview) = f.publish("# 통합\n- [ ] W7-01. 빌드\n- [-] W7-04. 실기 대기\n");
    assert!(f
        .knowledge
        .acknowledge_refresh_documents("p", &[latest.as_str().unwrap().into()], 2)
        .is_err());
    let job = preview["jobId"].as_str().unwrap();
    let candidate = preview["sourceRefresh"]["candidateIds"][0]
        .as_str()
        .unwrap();
    let excluded = f
        .knowledge
        .review_import_candidate(job, candidate, "rejected", None, "검토 제외", 2)
        .unwrap();
    assert!(excluded["sourceRefresh"].is_null());
    assert_eq!(
        excluded["sourceRefreshIssue"],
        "reviewed_source_candidate_conflict: W7-04"
    );
    let pending = f.knowledge.project_refresh_changes(&["p".into()]).unwrap();
    assert_eq!(pending["projects"][0]["documents"][0]["versionId"], latest);
    assert_eq!(
        pending["projects"][0]["documents"][0]["isBasisSource"],
        true
    );
    assert!(f
        .knowledge
        .apply_import(Fixture::select(&preview, &["W7-04"]))
        .is_err());
    assert_eq!(f.view()["basis"]["sourceVersionIds"], json!([f.old]));
}

#[test]
fn changed_definition_cannot_bind() {
    let f = Fixture::new();
    let (_, preview) =
        f.publish("# 통합\n- [ ] W7-01. 빌드\n- [-] W7-04. 실기 대기\n- [ ] W7-05. 신규 작업\n");
    assert!(preview["sourceRefresh"].is_null());
    assert_eq!(
        preview["sourceRefreshIssue"],
        "reviewed_source_structure_changed"
    );
    assert_eq!(f.view()["basis"]["sourceVersionIds"], json!([f.old]));
}

#[test]
fn later_manual_changes_prevent_undo() {
    let f = Fixture::new();
    let (latest, preview) = f.publish("# 통합\n- [x] W7-01. 빌드\n- [-] W7-04. 실기 대기\n");
    let batch = f
        .knowledge
        .apply_import(Fixture::select(&preview, &["W7-04"]))
        .unwrap();
    f.knowledge
        .update_progress_task(
            "p",
            "dev",
            1,
            "W7-04",
            json!({
                "expectedTaskRevision":2,"state":"blocked"
            }),
            3,
        )
        .unwrap();
    let error = f
        .knowledge
        .undo_import(batch["batchId"].as_str().unwrap(), 4)
        .unwrap_err();
    assert!(error.contains("undo_dependency_conflict"));
    let view = f.view();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([latest]));
    assert_eq!(view["basis"]["tasks"][1]["state"], "blocked");
}

#[test]
fn binding_write_failure_rolls_back_states_batches_and_points() {
    let f = Fixture::new();
    let (_, preview) = f.publish("# 통합\n- [x] W7-01. 빌드\n- [-] W7-04. 실기 대기\n");
    let connection =
        rusqlite::Connection::open(f._dir.path().join("data/devdock.sqlite3")).unwrap();
    connection
        .execute_batch(
            "CREATE TRIGGER test_reject_binding BEFORE UPDATE ON progress_bases
        BEGIN SELECT RAISE(ABORT, 'test binding failure'); END;",
        )
        .unwrap();
    let error = f
        .knowledge
        .apply_import(Fixture::select(&preview, &["W7-04"]))
        .unwrap_err();
    assert!(error.contains("test binding failure"));
    let result = f.view();
    assert_eq!(result["revision"], 2);
    assert_eq!(result["counts"]["reportedComplete"], 0);
    assert_eq!(result["basis"]["sourceVersionIds"], json!([f.old]));
    assert!(f.knowledge.list_import_batches("p").unwrap()["batches"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn reopening_source_review_reuses_candidates_and_preserves_exclusions() {
    let f = Fixture::new();
    let title = "# 통합\n- [x] W7-01. 빌드\n- [-] W7-04. 실기 대기\n";
    let (latest, first) = f.publish(title);
    let (_, reopened) = f.publish(title);
    assert_eq!(reopened["jobId"], first["jobId"]);
    assert_eq!(reopened["sourceRefresh"], first["sourceRefresh"]);
    let id = first["sourceRefresh"]["candidateIds"][0].as_str().unwrap();
    f.knowledge
        .review_import_candidate(
            first["jobId"].as_str().unwrap(),
            id,
            "rejected",
            None,
            "제외",
            2,
        )
        .unwrap();
    let job = f
        .knowledge
        .create_analysis_job(json!({
            "projectId":"p","basisId":"dev","inputVersionIds":[latest]
        }))
        .unwrap();
    let id = job["jobId"].as_str().unwrap();
    let reopened = f.knowledge.parse_analysis_job(id).unwrap();
    assert_eq!(reopened["jobId"], first["jobId"]);
    assert!(reopened["sourceRefreshIssue"]
        .as_str()
        .unwrap()
        .contains("reviewed_source_candidate_conflict"));
    assert_eq!(f.knowledge.get_import_preview(id).unwrap(), reopened);
}

#[test]
fn undo_keeps_changes_to_another_basis() {
    let f = Fixture::new();
    let (_, preview) = f.publish("# 통합\n- [x] W7-01. 빌드\n- [-] W7-04. 실기 대기\n");
    let batch = f
        .knowledge
        .apply_import(Fixture::select(&preview, &["W7-04"]))
        .unwrap();
    f.knowledge.save_progress_basis(json!({"basisId":"uat","version":1,"projectId":"p","name":"실기",
        "kind":"acceptance","tasks":[{"taskId":"UAT-01","title":"장비 확인","revision":1,"state":"pending"}]}),3).unwrap();
    f.knowledge
        .update_progress_task(
            "p",
            "uat",
            1,
            "UAT-01",
            json!({
                "expectedTaskRevision":1,"state":"inProgress"
            }),
            4,
        )
        .unwrap();
    f.knowledge
        .undo_import(batch["batchId"].as_str().unwrap(), 5)
        .unwrap();
    let uat = f.knowledge.get_project_progress("p", Some("uat")).unwrap();
    assert_eq!(uat["counts"]["inProgress"], 1);
    assert_eq!(f.view()["basis"]["sourceVersionIds"], json!([f.old]));
}

#[test]
fn a_rescan_does_not_overwrite_the_pre_review_chart_point() {
    let f = Fixture::new();
    let day = chrono::Local::now().date_naive().to_string();
    f.knowledge.record_observed_progress().unwrap();
    let baseline = f
        .knowledge
        .get_project_history("p", "dev", &day, &day)
        .unwrap();
    assert_eq!(baseline["points"][0]["counts"]["reportedComplete"], 0);
    let (_, preview) = f.publish("# 통합\n- [x] W7-01. 빌드\n- [-] W7-04. 실기 대기\n");
    let batch = f
        .knowledge
        .apply_import(Fixture::select(&preview, &["W7-04"]))
        .unwrap();
    f.knowledge.scan_document_sources(&[], true).unwrap();
    assert_eq!(
        f.knowledge
            .get_project_history("p", "dev", &day, &day)
            .unwrap()["points"][0]["counts"]["reportedComplete"],
        1
    );
    f.knowledge
        .undo_import(batch["batchId"].as_str().unwrap(), 3)
        .unwrap();
    assert_eq!(
        f.knowledge
            .get_project_history("p", "dev", &day, &day)
            .unwrap(),
        baseline
    );
}

#[test]
fn reviewed_refresh_preserves_cancelled_rows_absent_from_both_versions() {
    let f = Fixture::new();
    let view = f.view();
    let mut tasks = view["basis"]["tasks"].as_array().unwrap().clone();
    for task in &mut tasks {
        task.as_object_mut().unwrap().remove("verified");
    }
    tasks.push(json!({"taskId":"W7-03","title":"제외된 검증","revision":2,"state":"cancelled"}));
    f.knowledge
        .save_progress_basis(
            json!({"basisId":"dev","version":2,"projectId":"p","name":"개발",
                "kind":"development","authoritativeSourceIds":["s"],"sourceVersionIds":[f.old],
                "tasks":tasks}),
            view["revision"].as_i64().unwrap(),
        )
        .unwrap();
    let cancelled = |view: &Value| {
        view["basis"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["taskId"] == "W7-03")
            .unwrap()
            .clone()
    };
    let before = cancelled(&f.view());
    let (latest, preview) = f.publish("# 통합\n- [ ] W7-01. 빌드\n- [-] W7-04. 실기 대기\n");
    f.knowledge
        .apply_import(Fixture::select(&preview, &["W7-04"]))
        .unwrap();
    let view = f.view();
    assert_eq!(cancelled(&view), before);
    assert_eq!(view["counts"]["inProgress"], 1);
    assert_eq!(view["basis"]["sourceVersionIds"], json!([latest]));
    assert_eq!(view["sourceFreshness"], "fresh");
}
