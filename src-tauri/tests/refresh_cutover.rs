// 새로고침 검토에서 레거시 집계를 관리 기준으로 전환하는 경계를 검증한다.
use devdock_core::service::Engine;
use serde_json::{json, Value};
use std::fs;

fn fixture() -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path().into()).unwrap();
    engine
        .mutate(
            json!({"entity":"project","action":"upsert","value":{
                "id":"p","name":"테스트 프로젝트","root":dir.path(),"trackingBasis":"핵심 항목"
            }}),
            None,
        )
        .unwrap();
    (dir, engine)
}

fn register_status(engine: &Engine, tasks: Vec<Value>) {
    fs::write(
        engine.data_dir().join("status.json"),
        json!({"projectId":"p","tasks":tasks,"metrics":[{
            "id":"build","unit":"count","state":"ok","value":1
        }]})
        .to_string(),
    )
    .unwrap();
}

fn connect_status(engine: &Engine) {
    engine
        .mutate(
            json!({"entity":"monitor","action":"upsert","value":{
                "id":"status","kind":"structuredStatus","name":"구조화 상태",
                "projectId":"p","source":"status.json","enabled":true
            }}),
            None,
        )
        .unwrap();
}

fn task(id: &str, title: &str, state: &str, parent: Option<&str>) -> Value {
    json!({"id":id,"projectId":"p","title":title,"revision":"source-v1","state":state,"parentId":parent})
}

#[test]
fn copied_basis_preserves_leaves_task_ids_and_legacy_proof() {
    let (_dir, engine) = fixture();
    register_status(
        &engine,
        vec![
            task("P1", "상위 작업", "pending", None),
            task("T1", "검증한 하위 작업", "reportedComplete", Some("P1")),
            task("T2", "진행 중인 작업", "inProgress", None),
            task("T3", "취소한 작업", "cancelled", None),
        ],
    );
    connect_status(&engine);
    engine
        .mutate(
            json!({"entity":"evidence","action":"upsert","value":{
                "id":"proof","projectId":"p","taskId":"T1","kind":"automated",
                "subjectRevision":"source-v1","success":true,"reference":"tests/report.txt"
            }}),
            None,
        )
        .unwrap();
    let knowledge = engine.knowledge();

    let preview = knowledge.preview_refresh_cutover("p", None).unwrap();
    let counts = json!({"total":2,"verified":1,"reportedComplete":0,"inProgress":1,"blocked":0});
    assert_eq!(preview["currentCounts"], counts);
    assert_eq!(preview["proposedCounts"], counts);
    assert!(preview["basisId"].is_null());
    assert!(!knowledge.is_managed_project("p").unwrap());

    let view = knowledge
        .apply_refresh_cutover("p", None, preview["token"].as_str().unwrap())
        .unwrap();
    assert_eq!(view["mode"], "managed");
    assert_eq!(view["basis"]["name"], "핵심 항목");
    assert_eq!(view["counts"], counts);
    let basis_id = view["basis"]["basisId"].as_str().unwrap();
    let tasks = view["basis"]["tasks"].as_array().unwrap();
    let child = tasks.iter().find(|item| item["taskId"] == "T1").unwrap();
    assert_eq!(tasks.len(), 3);
    assert_eq!(child["parentId"], "P1");
    assert_eq!(child["verified"], true);
    assert_eq!(
        child["legacyVerificationEvidence"][0]["reference"],
        "tests/report.txt"
    );

    let after = knowledge
        .update_progress_task(
            "p",
            basis_id,
            1,
            "T1",
            json!({"title":"새로운 수락 조건","expectedTaskRevision":1}),
            view["revision"].as_i64().unwrap(),
        )
        .unwrap();
    assert_eq!(after["counts"]["verified"], 0);
    assert_eq!(after["counts"]["reportedComplete"], 1);
}

#[test]
fn changed_source_with_equal_counts_invalidates_preview() {
    let (_dir, engine) = fixture();
    register_status(&engine, vec![task("A1", "작업 A", "pending", None)]);
    connect_status(&engine);
    let knowledge = engine.knowledge();

    let preview = knowledge.preview_refresh_cutover("p", None).unwrap();
    register_status(&engine, vec![task("B1", "작업 B", "pending", None)]);

    assert!(knowledge
        .apply_refresh_cutover("p", None, preview["token"].as_str().unwrap())
        .is_err());
    let view = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(view["mode"], "legacy");
    assert!(view["bases"].as_array().unwrap().is_empty());
}

#[test]
fn approved_existing_basis_changes_only_the_selected_project_basis() {
    let (_dir, engine) = fixture();
    register_status(&engine, vec![task("U1", "실기 검증", "pending", None)]);
    connect_status(&engine);
    let knowledge = engine.knowledge();
    let basis = |id, kind, state| {
        json!({
            "basisId":id,"version":1,"projectId":"p","kind":kind,"name":id,
            "tasks":[{"taskId":"T1","title":"기능 구현","revision":1,"state":state}]
        })
    };
    knowledge
        .save_progress_basis(basis("DEV", "development", "reportedComplete"), 0)
        .unwrap();
    knowledge
        .save_progress_basis(basis("UAT", "acceptance", "pending"), 1)
        .unwrap();

    let preview = knowledge.preview_refresh_cutover("p", Some("UAT")).unwrap();
    assert_eq!(preview["basisId"], "UAT");
    assert_eq!(preview["proposedCounts"]["reportedComplete"], 0);
    let view = knowledge
        .apply_refresh_cutover("p", Some("UAT"), preview["token"].as_str().unwrap())
        .unwrap();
    assert_eq!(view["basis"]["kind"], "acceptance");
    assert_eq!(view["bases"].as_array().unwrap().len(), 2);
    assert_eq!(
        engine.snapshot().unwrap()["projects"][0]["progressBasisId"],
        "UAT"
    );
}

#[test]
fn changed_selected_basis_invalidates_preview() {
    let (_dir, engine) = fixture();
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(
            json!({
                "basisId":"B1","version":1,"projectId":"p","kind":"summary","name":"핵심 항목",
                "tasks":[{"taskId":"T1","title":"확인 대상","revision":1,"state":"pending"}]
            }),
            0,
        )
        .unwrap();
    let preview = knowledge.preview_refresh_cutover("p", Some("B1")).unwrap();
    knowledge
        .update_progress_task(
            "p",
            "B1",
            1,
            "T1",
            json!({"state":"reportedComplete","expectedTaskRevision":1}),
            1,
        )
        .unwrap();

    assert!(knowledge
        .apply_refresh_cutover("p", Some("B1"), preview["token"].as_str().unwrap())
        .is_err());
    assert!(!knowledge.is_managed_project("p").unwrap());
}

#[test]
fn normal_basis_save_cannot_supply_legacy_verification_evidence() {
    let (_dir, engine) = fixture();
    let knowledge = engine.knowledge();
    assert!(knowledge
        .save_progress_basis(
            json!({
                "basisId":"B1","version":1,"projectId":"p","kind":"summary","name":"핵심 항목",
                "tasks":[{"taskId":"T1","title":"확인 대상","revision":1,"state":"reportedComplete",
                "legacyVerificationEvidence":[{"success":true}]}]
            }),
            0
        )
        .is_err());
    assert!(knowledge.get_project_progress("p", None).unwrap()["bases"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn preview_leaves_observations_untouched_and_rejects_unreadable_sources() {
    let (_dir, engine) = fixture();
    register_status(&engine, vec![task("A1", "작업 A", "pending", None)]);
    connect_status(&engine);
    let knowledge = engine.knowledge();
    let connection = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let observations = || {
        connection
            .query_row("SELECT COUNT(*) FROM observations", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    let before = observations();
    let daily_at = || {
        connection
            .query_row(
                "SELECT at FROM daily_progress WHERE project_id='p' ORDER BY date DESC LIMIT 1",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
    };
    let observed_at = daily_at();

    knowledge.preview_refresh_cutover("p", None).unwrap();
    assert_eq!(observations(), before);
    assert_eq!(daily_at(), observed_at);

    fs::write(engine.data_dir().join("status.json"), "invalid JSON").unwrap();
    assert!(knowledge.preview_refresh_cutover("p", None).is_err());
    assert_eq!(observations(), before);
}
