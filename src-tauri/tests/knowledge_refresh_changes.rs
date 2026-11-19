// 수동 새로고침에서 발견한 자료를 검토하고 진행 변경을 반영하는 흐름을 검증한다.
use devdock_core::service::Engine;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

fn fixture() -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    let documents = dir.path().join("documents");
    fs::create_dir(&documents).unwrap();
    let engine = Engine::open(dir.path().join("data")).unwrap();
    engine.mutate(
        json!({"entity":"project","action":"upsert","value":{"id":"p","name":"P","root":documents,"sourceCapturedAt":"2026-01-15T08:00:00Z"}}),
        None,
    ).unwrap();
    engine.knowledge().upsert_document_source(
        json!({"sourceId":"s","scope":"project","projectId":"p","location":"local","root":documents,"roles":["checklist","handover"],"enabled":true}),
        0,
    ).unwrap();
    (dir, engine)
}

fn scan(engine: &Engine) {
    engine
        .knowledge()
        .scan_with_executable(
            &[],
            true,
            Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            Duration::from_secs(5),
        )
        .unwrap();
}

fn basis(source_versions: &[Value]) -> Value {
    json!({
        "basisId":"dev","version":1,"projectId":"p","name":"개발","kind":"development",
        "authoritativeSourceIds": if source_versions.is_empty() { Vec::new() } else { vec!["s"] },
        "sourceVersionIds":source_versions,
        "tasks":[
            {"taskId":"T1","title":"실행","revision":3,"state":"pending"},
            {"taskId":"T2","title":"검토","revision":1,"state":"pending"}
        ]
    })
}

#[test]
fn refresh_changes_filters_old_and_non_progress_files_and_keeps_background_changes() {
    let (dir, engine) = fixture();
    let root = dir.path().join("documents");
    fs::write(root.join("20260113_작업기록.md"), "# 과거 작업").unwrap();
    fs::write(root.join("20260118_작업기록.md"), "# 새 작업").unwrap();
    fs::write(root.join("디자인시스템.md"), "# 색상").unwrap();
    fs::write(root.join("project-checklist.md"), "# 기준\n- [ ] T1 실행").unwrap();
    scan(&engine);

    let knowledge = engine.knowledge();
    let version = knowledge.list_project_documents("p", 0).unwrap()["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|doc| doc["path"] == "project-checklist.md")
        .unwrap()["versionId"]
        .clone();
    knowledge
        .save_progress_basis(basis(&[version.clone()]), 0)
        .unwrap();
    knowledge.activate_managed_progress("p", "dev", 1).unwrap();

    let listed = knowledge.project_refresh_changes(&[]).unwrap();
    assert_eq!(listed["projects"][0]["projectId"], "p");
    assert_eq!(listed["projects"][0]["mode"], "managed");
    assert_eq!(
        listed["projects"][0]["documents"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        listed["projects"][0]["documents"][0]["path"],
        "20260118_작업기록.md"
    );

    fs::write(root.join("project-checklist.md"), "# 기준\n- [x] T1 실행").unwrap();
    scan(&engine);
    let result = knowledge.project_refresh_changes(&["p".into()]).unwrap();
    let documents = result["projects"][0]["documents"].as_array().unwrap();
    let checklist = documents
        .iter()
        .find(|doc| doc["path"] == "project-checklist.md")
        .unwrap();
    assert_ne!(checklist["versionId"], version);
    assert_eq!(
        knowledge.project_refresh_changes(&["p".into()]).unwrap(),
        result
    );
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["counts"]["reportedComplete"],
        0
    );
}

#[test]
fn structured_analysis_compares_stable_ids_and_retains_document_after_partial_apply() {
    let (dir, engine) = fixture();
    fs::write(
        dir.path().join("documents/project-checklist.md"),
        "# 진행\n- [x] T1 실행\n- [>] T2 검토\n- [x] UAT-1 새 항목",
    )
    .unwrap();
    scan(&engine);
    let knowledge = engine.knowledge();
    knowledge.save_progress_basis(basis(&[]), 0).unwrap();
    knowledge.activate_managed_progress("p", "dev", 1).unwrap();
    let listed = knowledge.list_project_documents("p", 0).unwrap();
    let version = &listed["documents"][0]["versionId"];
    let job = knowledge
        .create_analysis_job(json!({"projectId":"p","basisId":"dev","inputVersionIds":[version]}))
        .unwrap();
    let job_id = job["jobId"].as_str().unwrap();
    let parsed = knowledge.parse_analysis_job(job_id).unwrap();
    let users_can_review = parsed["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|candidate| candidate["kind"] == "currentTaskUpdate")
        .collect::<Vec<_>>();
    assert_eq!(users_can_review.len(), 2);
    assert_eq!(
        users_can_review[0]["proposedChanges"],
        json!({"taskId":"T1","state":"reportedComplete","expectedTaskRevision":3})
    );
    assert_eq!(
        users_can_review[0]["sourceSpans"][0]["locator"],
        json!({"lines":{"start":2,"end":2}})
    );
    assert_eq!(users_can_review[1]["proposedChanges"]["taskId"], "T2");

    for (index, candidate) in users_can_review.iter().enumerate() {
        let candidate_id = candidate["candidateId"].as_str().unwrap();
        let revision = 2 + index as i64;
        knowledge
            .review_import_candidate(
                job_id,
                candidate_id,
                "accepted",
                None,
                "원문 확인",
                revision,
            )
            .unwrap();
        knowledge
            .apply_import(json!({
                "jobId":job_id,"candidateIds":[candidate_id],"expectedProjectRevision":revision,
                "idempotencyKey":format!("current-{index}"),"mode":"current"
            }))
            .unwrap();

        let changes = knowledge.project_refresh_changes(&["p".into()]).unwrap();
        assert_eq!(
            changes["projects"][0]["documents"]
                .as_array()
                .unwrap()
                .len(),
            1 - index
        );
        assert_eq!(
            engine.snapshot().unwrap()["projects"][0]["reportedComplete"],
            1
        );
    }
    let today = chrono::Local::now().date_naive().to_string();
    let history = knowledge
        .get_project_history("p", "dev", &today, &today)
        .unwrap();
    assert_eq!(history["points"][0]["approvedCurrent"], true);
    assert_eq!(history["points"][0]["counts"]["reportedComplete"], 1);
    assert_eq!(history["points"][0]["counts"]["inProgress"], 1);
}

#[test]
fn removed_original_cannot_apply_even_though_its_cache_is_retained() {
    let (dir, engine) = fixture();
    let path = dir.path().join("documents/project-checklist.md");
    fs::write(&path, "# 진행\n- [x] T1 실행").unwrap();
    scan(&engine);
    let knowledge = engine.knowledge();
    knowledge.save_progress_basis(basis(&[]), 0).unwrap();
    knowledge.activate_managed_progress("p", "dev", 1).unwrap();
    let listed = knowledge.list_project_documents("p", 0).unwrap();
    let version = listed["documents"][0]["versionId"].as_str().unwrap();
    let job = knowledge
        .create_analysis_job(json!({"projectId":"p","basisId":"dev","inputVersionIds":[version]}))
        .unwrap();
    let job_id = job["jobId"].as_str().unwrap();
    let parsed = knowledge.parse_analysis_job(job_id).unwrap();
    let candidate = parsed["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["kind"] == "currentTaskUpdate")
        .unwrap();
    let candidate_id = candidate["candidateId"].as_str().unwrap();
    knowledge
        .review_import_candidate(job_id, candidate_id, "accepted", None, "원문 확인", 2)
        .unwrap();

    fs::remove_file(path).unwrap();
    scan(&engine);
    assert!(knowledge.read_document_version(version, 1, 20).is_ok());
    assert!(
        knowledge.project_refresh_changes(&[]).unwrap()["projects"][0]["documents"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let error = knowledge
        .apply_import(json!({
            "jobId":job_id,"candidateIds":[candidate_id],"expectedProjectRevision":2,
            "idempotencyKey":"removed-input","mode":"current"
        }))
        .unwrap_err();
    assert!(error.contains("source_version_conflict"));
    assert_eq!(
        engine.snapshot().unwrap()["projects"][0]["reportedComplete"],
        0
    );
}

#[test]
fn conflicting_structured_sources_do_not_propose_a_task_state() {
    let (dir, engine) = fixture();
    let root = dir.path().join("documents");
    fs::write(
        root.join("progress-a.json"),
        r#"{"tasks":[{"id":"T1","state":"reportedComplete"},{"id":"T2","state":"inProgress"}]}"#,
    )
    .unwrap();
    fs::write(
        root.join("progress-b.json"),
        r#"{"tasks":[{"id":"T1","state":"blocked"},{"id":"T2","state":"inProgress"}]}"#,
    )
    .unwrap();
    scan(&engine);
    let knowledge = engine.knowledge();
    knowledge.save_progress_basis(basis(&[]), 0).unwrap();
    let listed = knowledge.list_project_documents("p", 0).unwrap();
    let inputs: Vec<_> = listed["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|document| &document["versionId"])
        .collect();
    let job = knowledge
        .create_analysis_job(json!({"projectId":"p","basisId":"dev","inputVersionIds":inputs}))
        .unwrap();
    let preview = knowledge
        .parse_analysis_job(job["jobId"].as_str().unwrap())
        .unwrap();
    let candidates: Vec<_> = preview["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|candidate| candidate["kind"] == "currentTaskUpdate")
        .collect();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["proposedChanges"]["taskId"], "T2");
    assert_eq!(candidates[0]["sourceSpans"].as_array().unwrap().len(), 2);
}

#[test]
fn feature_table_uses_code_state_and_does_not_promote_acceptance() {
    let input = concat!(
        "# 기능\n",
        "| ID | 기능 | 코드 | 수락 | 주차 | 근거 |\n",
        "| --- | --- | --- | --- | --- | --- |\n",
        "| A01 | 메뉴 | 반영 | 미수락 | W1 | 링크 |\n",
        "| A02 | 입력 | 부분 | 수락 | W2 | 링크 |\n",
        "| A03 | 툴 | 미반영 | 수락 | W3 | 링크 |\n",
        "| B04 | 이전 기능 | 제거·대체 | 수락 | W4 | 링크 |\n",
        "\n| ID | 기능 | 코드 | 수락 | 주차 |\n",
        "| A77 | 정렬 표 없는 예시 | 반영 | 수락 | W1 |\n",
        "\n| ID | 기능 | 다른 상태 | 수락 | 주차 |\n",
        "| --- | --- | --- | --- | --- |\n",
        "| A88 | 다른 표 | 반영 | 수락 | W1 |\n"
    );
    let parsed =
        devdock_core::knowledge::parser::parse_document("v", "h", input, "feature-checklist.md")
            .unwrap();
    let tasks = parsed[0]["proposedChanges"]["tasks"].as_array().unwrap();
    assert_eq!(parsed[0]["proposedChanges"]["kind"], "feature");
    assert_eq!(
        tasks
            .iter()
            .map(|t| (&t["taskId"], &t["state"]))
            .collect::<Vec<_>>(),
        vec![
            (&json!("A01"), &json!("reportedComplete")),
            (&json!("A02"), &json!("inProgress")),
            (&json!("A03"), &json!("pending")),
            (&json!("B04"), &json!("cancelled")),
        ]
    );
    assert!(tasks
        .iter()
        .all(|t| t.get("verificationEvidence").is_none()));
    assert_eq!(
        tasks[0]["sourceSpan"]["locator"],
        json!({"lines":{"start":4,"end":4}})
    );
}

#[test]
fn mixed_vr_checklist_keeps_development_and_hmd_acceptance_separate() {
    let parsed = devdock_core::knowledge::parser::parse_document(
        "v",
        "h",
        "# 개발\n- [-] W01 부분 구현\n- [?] W02 확인 필요\n# 수락\n- [ ] UAT-01 실기",
        "vr-checklist.md",
    )
    .unwrap();
    let groups: Vec<_> = parsed
        .iter()
        .filter(|candidate| candidate["kind"] == "basisDefinition")
        .map(|candidate| &candidate["proposedChanges"])
        .collect();
    let development = groups
        .iter()
        .find(|basis| basis["kind"] == "development")
        .unwrap();
    let acceptance = groups
        .iter()
        .find(|basis| basis["kind"] == "acceptance")
        .unwrap();
    assert_eq!(development["tasks"].as_array().unwrap().len(), 2);
    assert_eq!(development["tasks"][0]["state"], "inProgress");
    assert_eq!(development["tasks"][1]["state"], "pending");
    assert_eq!(acceptance["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(acceptance["tasks"][0]["taskId"], "UAT-01");
    let json = devdock_core::knowledge::parser::parse_document(
        "v",
        "h",
        r#"{"tasks":[{"id":"W01","status":"doing"}]}"#,
        "status.json",
    )
    .unwrap();
    assert_eq!(
        json[0]["proposedChanges"]["tasks"][0]["state"],
        "inProgress"
    );
}

#[test]
fn review_rechecks_actual_source_before_apply_and_keeps_duplicate_idempotent() {
    let (dir, engine) = fixture();
    let path = dir.path().join("documents/project-checklist.md");
    fs::write(&path, "# 진행\n- [x] T1 실행").unwrap();
    scan(&engine);
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).into());
    knowledge.save_progress_basis(basis(&[]), 0).unwrap();
    knowledge.activate_managed_progress("p", "dev", 1).unwrap();
    let listed = knowledge.list_project_documents("p", 0).unwrap();
    let version = &listed["documents"][0]["versionId"];
    let job = knowledge
        .create_analysis_job(json!({"projectId":"p","basisId":"dev","inputVersionIds":[version]}))
        .unwrap();
    let id = job["jobId"].as_str().unwrap();
    let parsed = knowledge.parse_analysis_job(id).unwrap();
    let candidate = parsed["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["kind"] == "currentTaskUpdate")
        .unwrap();
    let review = candidate["candidateId"].as_str().unwrap();
    knowledge
        .review_import_candidate(id, review, "accepted", None, "원문 확인", 2)
        .unwrap();
    let apply = json!({"jobId":id,"candidateIds":[review],"expectedProjectRevision":2,
        "idempotencyKey":"live-source","mode":"current","recheckSources":true});

    fs::write(&path, "# 진행\n- [!] T1 차단").unwrap();
    assert!(knowledge
        .apply_import(apply.clone())
        .unwrap_err()
        .contains("source_version_conflict"));
    assert_eq!(
        engine.snapshot().unwrap()["projects"][0]["reportedComplete"],
        0
    );

    fs::write(&path, "# 진행\n- [x] T1 실행").unwrap();
    scan(&engine);
    let applied = knowledge.apply_import(apply.clone()).unwrap();
    fs::remove_file(path).unwrap();
    let duplicate = knowledge.apply_import(apply).unwrap();
    assert_eq!(applied["batchId"], duplicate["batchId"]);
    assert_eq!(duplicate["duplicate"], true);
}
