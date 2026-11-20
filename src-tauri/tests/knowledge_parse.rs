// 문서 분류와 원장 파싱이 목표·검증·유사 프로젝트를 혼동하지 않는지 확인한다.
use devdock_core::knowledge::parser::*;
use serde_json::json;
#[test]
fn similar_project_names_do_not_cross_link() {
    let ps = json!([{"id":"Alpha","name":"Alpha","root":"C:/work/Alpha"},{"id":"AlphaVR","name":"AlphaVR","root":"C:/work/AlphaVR"}]);
    assert_eq!(
        match_projects(
            "HANDOVER_AlphaVR_20260101.md",
            "프로젝트 C:/work/AlphaVR",
            ps.as_array().unwrap()
        ),
        vec!["AlphaVR"]
    );
    assert!(match_projects(
        "HANDOVER_Alpha_20260101.md",
        "프로젝트 C:/work/AlphaVR",
        ps.as_array().unwrap()
    )
    .is_empty());
}
#[test]
fn company_daily_log_separates_goals_and_results() {
    let text="# 일일 작업기록\n작성일: 2026-01-17\n업무일: 2026-01-13\n## 목표\n- 기능 99개 완료 목표\n## 진행 내용\n- T1 메뉴 구현\n## 결과\n- 자동 시험 2186개 통과\n## 다음 작업\n- 전체 커밋 및 푸시\n";
    let cs = parse_document("v", "abc", text, "note.md").unwrap();
    assert!(cs.iter().all(|v| v["kind"] == "workEntry"));
    assert_eq!(cs[0]["workDate"], "2026-01-13");
    assert!(!serde_json::to_string(&cs).unwrap().contains("99개"));
    assert!(!serde_json::to_string(&cs).unwrap().contains("전체 커밋"));
}
#[test]
fn receipt_is_not_product_acceptance() {
    let cs = parse_document(
        "v",
        "abc",
        r#"{"schema":5,"run_id":"run","status":"published_verified","files":[]}"#,
        "receipt.json",
    )
    .unwrap();
    assert!(cs.is_empty());
}
#[test]
fn delivery_and_markdown_keep_reported_distinct_from_verified() {
    let data = json!({"schema_version":1,"tasks":[{"id":"T1","title":"설비","status":"done","checks":{"automated":{"status":"passed","evidence":[]},"review":{"status":"passed","evidence":[]}}},{"id":"T2","title":"입력","status":"waiting"},{"id":"T3","title":"검증 중","status":"verifying"}]});
    let cs = parse_document("v", "abc", &data.to_string(), "delivery-tasks.json").unwrap();
    let tasks = cs[0]["proposedChanges"]["tasks"].as_array().unwrap();
    assert_eq!(tasks[0]["state"], "reportedComplete");
    assert_ne!(tasks[0]["verified"], true);
    assert_eq!(tasks[1]["state"], "blocked");
    assert_eq!(tasks[2]["state"], "inProgress");
    assert_ne!(tasks[2]["verified"], true);
    let cs = parse_document(
        "v",
        "abc",
        "- [x] UAT-01 화면\n```\n- [x] UAT-02 예시\n```",
        "check.md",
    )
    .unwrap();
    assert_eq!(
        cs[0]["proposedChanges"]["tasks"].as_array().unwrap().len(),
        1
    );
}
#[test]
fn completed_receipt_pointer_is_resolved_without_claiming_full_audit() {
    let map = json!({"run_id":"a","source_head":"head","publication_status":"pending_final_verification","completion_receipt":"checks/done.json"});
    let done = json!({"run_id":"a","source_head":"head","status":"published_verified"});
    let v = publication_metadata(&map, Some(&done));
    assert_eq!(v["receiptState"], "published_verified");
    assert_eq!(v["fullAudit"], false);
    let mismatch = json!({"run_id":"b","source_head":"head","status":"published_verified"});
    assert_eq!(
        publication_metadata(&map, Some(&mismatch))["receiptState"],
        "conflict"
    );
}

#[test]
fn shared_handover_source_links_only_cross_checked_project() {
    use devdock_core::service::Engine;
    let d = tempfile::tempdir().unwrap();
    let e = Engine::open(d.path().join("data")).unwrap();
    let docs = d.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    for id in ["Alpha", "AlphaVR"] {
        let root = d.path().join(id);
        e.mutate(
            json!({"entity":"project","action":"upsert","value":{"id":id,"name":id,"root":root}}),
            None,
        )
        .unwrap();
    }
    std::fs::write(
        docs.join("HANDOVER_AlphaVR_20260101.md"),
        format!("# 프로젝트\n{}", d.path().join("AlphaVR").display()),
    )
    .unwrap();
    e.knowledge().upsert_document_source(json!({"sourceId":"global","scope":"global","location":"local","root":docs,"roles":["handover"],"enabled":true}),0).unwrap();
    e.knowledge()
        .scan_with_executable(
            &[],
            true,
            std::path::Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            std::time::Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(
        e.knowledge().list_project_documents("AlphaVR", 0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        e.knowledge().list_project_documents("Alpha", 0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn markdown_and_json_preserve_parent_progress_and_acceptance_kind() {
    let markdown = parse_document(
        "v",
        "hash",
        "- [ ] UAT-01 상위\n  - [x] UAT-02 실제 검증\n",
        "check.md",
    )
    .unwrap();
    let basis = &markdown[0]["proposedChanges"];
    assert_eq!(basis["kind"], "acceptance");
    assert_eq!(basis["tasks"][1]["parentId"], "UAT-01");
    assert_eq!(devdock_core::knowledge::progress::counts(basis)["total"], 1);
    let input = json!({"tasks":[{"id":"P","title":"상위","state":"pending"},{"id":"C","title":"하위","state":"reportedComplete","parentId":"P"}]});
    let json = parse_document("v", "hash", &input.to_string(), "state.json").unwrap();
    assert_eq!(json[0]["proposedChanges"]["tasks"][1]["parentId"], "P");
}

#[test]
fn official_phase_table_uses_only_the_overall_development_rows() {
    let text = "# 프로젝트 체크리스트
## 커밋 전 필수 점검 절차.
- [x] 이번 변경의 증거를 확인한다.
## 전체 진행도.

| 단계 | 상태 | 설계 작업 | 현재 판단 | 완료에 필요한 다음 증거 |
|---|---|---|---|---|
| Phase 0 | `[x]` | 기준선 조사 | 구현 및 검증 완료 | 없음. |
| Phase 1 | `[-]` | VR 템플릿 기능 검증 | 절반 완료 | 실기. |
| Phase 10 | `[?]` | 실제 착용 시험 | 장비 대기 | 현장 장비. |
## 요구사항 추적표.
| Phase 99 | `[x]` | 다른 범위 | 완료 | 없음. |
";
    let candidates = parse_document("version", "hash", text, "checklist.md").unwrap();
    assert_eq!(candidates.len(), 1);
    let basis = &candidates[0]["proposedChanges"];
    assert_eq!(basis["kind"], "development");
    let tasks = basis["tasks"].as_array().unwrap();
    assert_eq!(
        tasks
            .iter()
            .map(|task| (&task["taskId"], &task["state"]))
            .collect::<Vec<_>>(),
        vec![
            (&json!("Phase 0"), &json!("reportedComplete")),
            (&json!("Phase 1"), &json!("inProgress")),
            (&json!("Phase 10"), &json!("blocked")),
        ]
    );
    assert_eq!(tasks[1]["title"], "VR 템플릿 기능 검증");
    assert_eq!(
        tasks[1]["sourceSpan"]["locator"]["lines"],
        json!({"start":9,"end":9})
    );
    assert_eq!(
        devdock_core::knowledge::progress::counts(basis)["verified"],
        0
    );
}

#[test]
fn uat_execution_table_preserves_work_item_and_acceptance_scopes() {
    let text = "# 프로젝트 체크리스트
## W1.
- [x] W1-01. 개발 완료 기록
## UAT 실행 추적.

아래는 조합별 결과 추적표다.

| ID. | 확인 대상. | 담당 주·게이트. | 상태. | 실행 조합·증거·결함. |
| --- | --- | --- | --- | --- |
| UAT-01. | 기존 PC 유지. | W2, G5. | `[ ]` 미수행. | 미기록. |
| UAT-02. | 두 뷰어 전환. | W3, G5. | `[x]` 통과. | 실행 기록. |
## 증거 양식.
| UAT-99. | 예시. | W1. | `[x]` 통과. | 실행 기록. |
";
    let candidates = parse_document("version", "hash", text, "checklist.md").unwrap();
    assert_eq!(candidates.len(), 2);
    let development = &candidates[0]["proposedChanges"];
    assert_eq!(development["kind"], "development");
    assert_eq!(development["tasks"][0]["taskId"], "W1-01");
    let acceptance = &candidates[1]["proposedChanges"];
    assert_eq!(acceptance["kind"], "acceptance");
    let tasks = acceptance["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0]["taskId"], "UAT-01");
    assert_eq!(tasks[0]["title"], "기존 PC 유지.");
    assert_eq!(tasks[0]["state"], "pending");
    assert_eq!(tasks[1]["state"], "reportedComplete");
    assert_eq!(
        devdock_core::knowledge::progress::counts(acceptance)["verified"],
        0
    );
}

#[test]
fn malformed_official_phase_tables_never_fall_back_to_maintenance_bullets() {
    let prefix = "- [x] 커밋하기\n## 전체 진행도.\n| 단계 | 상태 | 설계 작업 | 현재 판단 | 완료에 필요한 다음 증거 |\n";
    for invalid in [
        "| Phase 0 | `[x]` | 기준선 | 완료 | 없음. |",
        "|---|---|---|---|---|\n| Phase 0 | `[x]` | 기준선 | 완료 | 없음. |\n| Phase 0 | `[-]` | 기준선 | 진행 | 없음. |",
        "|---|---|---|---|---|\n| Phase 0 | `[x]` | 기준선 | 완료 | 없음. |\n| Phase 1 | 완료 | 구성 | 완료 | 없음. |",
        "|---|---|---|---|---|\n| Phase 0 | `[x]` | 기준선 | 완료 | 없음. |\n\n| 단계 | 상태 | 설계 작업 | 현재 판단 | 완료에 필요한 다음 증거 |\n|---|---|---|---|---|\n| Phase 2 | `[x]` | 다른 기준 | 완료 | 없음. |",
    ] {
        let document = format!("{prefix}{invalid}");
        assert!(parse_document("version", "hash", &document, "checklist.md").unwrap().is_empty());
    }
}
