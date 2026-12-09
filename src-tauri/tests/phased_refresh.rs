// 공식 원문과 참고 자료 단계의 네이티브 명령 계약을 실제 문서로 검증한다.
use devdock_core::service::Engine;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fixture() -> (tempfile::TempDir, Engine, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("documents");
    fs::create_dir(&root).unwrap();
    let engine = Engine::open(temp.path().join("data")).unwrap();
    for id in ["a", "b"] {
        engine
            .mutate(
                json!({
                    "entity":"project","action":"upsert","value":{"id":id,"name":id,"root":root}
                }),
                None,
            )
            .unwrap();
    }
    knowledge(&engine)
        .upsert_document_source(
            json!({
                "sourceId":"shared", "scope":"global", "location":"local", "roles":["checklist"],
                "root":root, "enabled":true
            }),
            0,
        )
        .unwrap();
    (temp, engine, root)
}

fn knowledge(engine: &Engine) -> devdock_core::knowledge::KnowledgeService {
    engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf())
}

fn command(engine: &Engine, operation: Value) -> Result<Value, String> {
    knowledge(engine).execute_command(operation, false, false)
}

fn setup_bases(engine: &Engine, root: &Path) {
    for id in ["a", "b"] {
        fs::write(root.join(format!("{id}.md")), "- [ ] T1 첫 작업").unwrap();
    }
    let knowledge = knowledge(engine);
    knowledge.refresh_project_sources(None).unwrap();
    let list = knowledge.list_unlinked_documents(0).unwrap();
    for id in ["a", "b"] {
        let path = format!("{id}.md");
        let document = list["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|document| document["path"] == path)
            .unwrap();
        knowledge
            .set_document_project_link(id, document["documentId"].as_str().unwrap(), true, 0)
            .unwrap();
        knowledge.save_progress_basis(json!({
            "basisId":id, "version":1, "projectId":id, "name":"활성 기준", "kind":"development",
            "authoritativeSourceIds":["shared"], "sourceVersionIds":[document["versionId"]],
            "tasks":[{"taskId":"T1","title":"첫 작업","revision":1,"state":"pending"}]
        }), 1).unwrap();
    }
}

#[test]
fn scoped_official_pass_keeps_other_project_evidence_and_reference_pass_protects_it() {
    let (_temp, engine, root) = fixture();
    setup_bases(&engine, &root);
    let full = command(&engine, json!({"command":"begin_project_refresh"})).unwrap();
    assert!(full["observationId"].is_string());
    command(
        &engine,
        json!({"command":"finish_project_refresh_references","runId":full["runId"]}),
    )
    .unwrap();

    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let other = || {
        db.query_row(
            "SELECT o.observation_id, json_extract(d.payload,'$.sha256'), o.sha256
         FROM document_official_observations o JOIN documents d USING(document_id)
         WHERE d.normalized_path='b.md' ORDER BY o.rowid DESC LIMIT 1",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .unwrap()
    };
    let before = other();
    assert_eq!(before.0, full["observationId"].as_str().unwrap());
    fs::write(root.join("a.md"), "- [x] T1 첫 작업").unwrap();
    fs::write(root.join("b.md"), "- [x] T1 첫 작업과 추가").unwrap();
    fs::write(root.join("daily-log.md"), "# 새 참고 자료").unwrap();

    let official = command(
        &engine,
        json!({"command":"begin_project_refresh","projectId":"a"}),
    )
    .unwrap();
    assert_eq!(official["sources"].as_array().unwrap().len(), 1);
    assert_eq!(official["sources"][0]["state"], "online");
    assert_eq!(other(), before);
    assert!(
        knowledge(&engine).list_unlinked_documents(0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let early = command(&engine, json!({
        "command":"project_refresh_changes", "projectIds":["a"], "observationId":official["observationId"]
    })).unwrap();
    assert_eq!(
        early["projects"][0]["documents"].as_array().unwrap().len(),
        1
    );
    assert_eq!(early["projects"][0]["documents"][0]["path"], "a.md");
    assert!(command(&engine, json!({
        "command":"project_refresh_changes", "projectIds":["b"], "observationId":official["observationId"]
    })).is_err());

    let references = command(
        &engine,
        json!({
            "command":"finish_project_refresh_references","runId":official["runId"]
        }),
    )
    .unwrap();
    assert_eq!(references["sources"].as_array().unwrap().len(), 1);
    assert_eq!(references["sources"][0]["projectIds"], json!(["a", "b"]));
    assert!(references.get("observationId").is_none());
    assert_eq!(other(), before);
    assert_eq!(
        knowledge(&engine).list_unlinked_documents(0).unwrap()["documents"][0]["path"],
        "daily-log.md"
    );
    assert_eq!(
        references["sources"][0]["problemCounts"]["officialRecheck"],
        1
    );
}

#[test]
fn reference_only_retry_preserves_the_previous_full_scan_freshness() {
    let (_temp, engine, root) = fixture();
    setup_bases(&engine, &root);
    let before = knowledge(&engine)
        .get_project_progress("a", Some("a"))
        .unwrap();
    assert_eq!(before["sourceFreshness"], "fresh");
    fs::write(root.join("daily-log.md"), "# 새 참고 자료").unwrap();
    let result = command(
        &engine,
        json!({
            "command":"finish_project_refresh_references","sourceIds":["shared","shared"]
        }),
    )
    .unwrap();
    assert_eq!(result["sources"].as_array().unwrap().len(), 1);
    assert_eq!(result["sources"][0]["state"], "online");
    let after = knowledge(&engine)
        .get_project_progress("a", Some("a"))
        .unwrap();
    assert_eq!(after["sourceFreshness"], "fresh");
    assert_eq!(after["sourceCheckedAt"], before["sourceCheckedAt"]);
}

#[test]
fn reference_plan_is_consumed_once_and_conflicts_with_config_changes() {
    let (_temp, engine, root) = fixture();
    let begin = || {
        command(
            &engine,
            json!({"command":"begin_project_refresh","projectId":"a"}),
        )
        .unwrap()
    };
    let finish = |run: &Value| {
        command(
            &engine,
            json!({
                "command":"finish_project_refresh_references","runId":run["runId"]
            }),
        )
    };
    let first = begin();
    assert!(command(&engine, json!({"command":"begin_project_refresh"})).is_err());
    finish(&first).unwrap();
    assert!(finish(&first).is_err());

    let later = begin();
    knowledge(&engine)
        .upsert_document_source(
            json!({
                "sourceId":"shared", "scope":"global","location":"local","root":root,
                "roles":["checklist"], "exclude":["retired"],"enabled":true
            }),
            1,
        )
        .unwrap();
    assert!(finish(&later).unwrap_err().contains("conflict"));
    let newest = begin();
    finish(&newest).unwrap();
}

#[test]
fn reference_plan_rejects_project_scope_changes_between_phases() {
    let (_temp, engine, root) = fixture();
    let run = command(&engine, json!({"command":"begin_project_refresh"})).unwrap();
    engine
        .mutate(
            json!({
                "entity":"project", "action":"upsert",
                "value":{"id":"new-project","name":"새 프로젝트","root":root}
            }),
            None,
        )
        .unwrap();
    fs::write(root.join("new-project-daily.md"), "# 새 프로젝트 참고 자료").unwrap();

    let error = command(
        &engine,
        json!({"command":"finish_project_refresh_references","runId":run["runId"]}),
    )
    .unwrap_err();
    assert_eq!(error, "scan_scope_conflict");
    assert!(
        knowledge(&engine).list_unlinked_documents(0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
