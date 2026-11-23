// 개요에 전달하는 프로젝트 자료 시각과 진행 이력의 경계를 검증합니다.
use devdock_core::service::Engine;
use serde_json::json;
use std::fs::{self, FileTimes, OpenOptions};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn snapshot_uses_the_latest_read_material_time_without_creating_a_progress_point_on_touch() {
    let temp = tempfile::tempdir().unwrap();
    let engine = Engine::open(temp.path().into()).unwrap();
    let checklist = temp.path().join("checklist.md");
    let status = temp.path().join("status.json");
    fs::write(&checklist, "- [x] T1 기록 확인\n").unwrap();
    fs::write(&status, r#"{"projectId":"p","currentTask":"테스트"}"#).unwrap();
    let set_time = |file: &std::path::Path, seconds| {
        OpenOptions::new()
            .write(true)
            .open(file)
            .unwrap()
            .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)))
            .unwrap();
    };
    set_time(&checklist, 1_700_000_000);
    set_time(&status, 1_700_000_060);
    let project = json!({"id":"p","name":"P","root":temp.path(),"checklistPath":"checklist.md"});
    engine
        .mutate(
            json!({"entity":"project","action":"upsert","value":project}),
            None,
        )
        .unwrap();
    engine.mutate(json!({"entity":"monitor","action":"upsert","value":{"id":"status","name":"상태 자료","projectId":"p","kind":"structuredStatus","source":"status.json","enabled":true}}),None).unwrap();
    let snapshot = || engine.snapshot().unwrap()["projects"][0].clone();
    assert_eq!(snapshot()["updatedAt"], "2023-11-14T22:14:20Z");
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let history_count = || {
        db.query_row(
            "SELECT count(*) FROM progress WHERE project_id='p'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
    };
    let before = history_count();
    let mut with_description = project;
    with_description["description"] = json!("프로젝트 한 줄 소개");
    engine
        .mutate(
            json!({"entity":"project","action":"upsert","value":with_description}),
            None,
        )
        .unwrap();
    set_time(&checklist, 1_700_000_120);
    assert_eq!(snapshot()["updatedAt"], "2023-11-14T22:15:20Z");
    assert_eq!(snapshot()["description"], "프로젝트 한 줄 소개");
    assert_eq!(history_count(), before);
    fs::remove_file(checklist).unwrap();
    assert!(snapshot()["updatedAt"].is_null());
}
