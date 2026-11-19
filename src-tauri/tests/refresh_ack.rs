// 진행 변경 없는 문서 확인이 현재 버전과 프로젝트에만 적용되는지 검증한다.
use devdock_core::service::Engine;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

fn fixture() -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("documents");
    fs::create_dir(&root).unwrap();
    let engine = Engine::open(dir.path().join("data")).unwrap();
    for project in ["p", "other"] {
        engine
            .mutate(
                json!({"entity":"project","action":"upsert","value":{
                    "id":project,"name":project,"root":root
                }}),
                None,
            )
            .unwrap();
    }
    engine
        .knowledge()
        .upsert_document_source(
            json!({
                "sourceId":"s","scope":"project","projectId":"p","location":"local",
                "root":root,"roles":["checklist"],"enabled":true
            }),
            0,
        )
        .unwrap();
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

fn version(engine: &Engine, filename: &str) -> String {
    let result = engine.knowledge().list_project_documents("p", 0).unwrap();
    let document = result["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["path"] == filename)
        .unwrap();
    document["versionId"].as_str().unwrap().to_owned()
}

fn saved(engine: &Engine) -> Vec<String> {
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let mut rows = db
        .prepare("SELECT version_id FROM project_refresh_acknowledgments ORDER BY version_id")
        .unwrap();
    rows.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn acknowledge(engine: &Engine, versions: &[String]) -> Value {
    engine
        .knowledge()
        .acknowledge_refresh_documents("p", versions, 0)
        .unwrap()
}

#[test]
fn acknowledgment_is_idempotent_and_new_content_requires_review() {
    let (dir, engine) = fixture();
    let file = dir.path().join("documents/work-checklist.md");
    fs::write(&file, "- [ ] T1").unwrap();
    scan(&engine);
    let original = version(&engine, "work-checklist.md");

    let result = acknowledge(&engine, &[original.clone(), original.clone()]);
    assert_eq!(result["versionIds"], json!([original]));
    assert_eq!(
        acknowledge(&engine, std::slice::from_ref(&original)),
        result
    );
    assert_eq!(saved(&engine), vec![original.clone()]);
    let acknowledged = engine.knowledge().project_refresh_changes(&[]).unwrap();
    assert!(acknowledged["projects"][0]["documents"]
        .as_array()
        .unwrap()
        .is_empty());

    fs::write(&file, "- [x] T1").unwrap();
    scan(&engine);
    let current = version(&engine, "work-checklist.md");
    assert_ne!(current, original);
    let changes = engine.knowledge().project_refresh_changes(&[]).unwrap();
    assert_eq!(changes["projects"][0]["documents"][0]["versionId"], current);
    assert!(engine
        .knowledge()
        .acknowledge_refresh_documents("p", &[original.clone()], 0)
        .is_err());
    assert_eq!(saved(&engine), vec![original]);
    assert_eq!(
        engine.knowledge().get_project_progress("p", None).unwrap()["revision"],
        0
    );
}

#[test]
fn rejection_of_stale_or_foreign_input_leaves_all_versions_unacknowledged() {
    let (dir, engine) = fixture();
    let a = dir.path().join("documents/a-checklist.md");
    let b = dir.path().join("documents/b-checklist.md");
    fs::write(&a, "- [ ] A1").unwrap();
    fs::write(&b, "- [ ] B1").unwrap();
    scan(&engine);
    let first = version(&engine, "a-checklist.md");
    let second = version(&engine, "b-checklist.md");

    let knowledge = engine.knowledge();
    assert!(knowledge
        .acknowledge_refresh_documents("other", &[first.clone()], 0)
        .is_err());
    assert!(knowledge
        .acknowledge_refresh_documents("p", &[first.clone()], 1)
        .is_err());
    fs::remove_file(b).unwrap();
    scan(&engine);
    assert!(knowledge
        .acknowledge_refresh_documents("p", &[first.clone(), second], 0)
        .is_err());
    assert!(saved(&engine).is_empty());

    knowledge.archive_document_source("s", 1).unwrap();
    assert!(knowledge
        .acknowledge_refresh_documents("p", &[first], 0)
        .is_err());
    assert!(saved(&engine).is_empty());
}

#[test]
fn acknowledgment_leaves_pending_analysis_and_managed_projection_intact() {
    let (dir, engine) = fixture();
    fs::write(dir.path().join("documents/a-checklist.md"), "- [ ] A1").unwrap();
    scan(&engine);
    let input = version(&engine, "a-checklist.md");
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(
            json!({
                "basisId":"B1","version":1,"projectId":"p","kind":"summary","name":"핵심",
                "tasks":[{"taskId":"A1","title":"확인","revision":1,"state":"pending"}]
            }),
            0,
        )
        .unwrap();
    knowledge.activate_managed_progress("p", "B1", 1).unwrap();
    let before = knowledge.get_project_progress("p", None).unwrap();
    let pending = knowledge
        .create_analysis_job(json!({
            "projectId":"p","basisId":"B1","inputVersionIds":[input]
        }))
        .unwrap();
    let job_id = pending["jobId"].as_str().unwrap();

    knowledge
        .acknowledge_refresh_documents("p", &[input], 2)
        .unwrap();

    assert_eq!(knowledge.get_project_progress("p", None).unwrap(), before);
    assert_eq!(
        knowledge.get_analysis_job(job_id).unwrap()["state"],
        "pending"
    );
}
