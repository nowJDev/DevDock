// 재개 요청에 프로젝트에 연결된 최신 핸드오버와 원장만 포함되는지 검증한다.
use devdock_core::service::Engine;
use serde_json::json;
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

#[test]
fn resume_documents_order_same_day_handovers_and_validate_linked_push_receipt() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("shared");
    let nas = temp.path().join("nas");
    let project = temp.path().join("project");
    for path in [&root, &nas, &project] {
        fs::create_dir(path).unwrap();
    }
    let ledger = project.join("design-progress-checklist.md");
    let ordinary_reference = project.join("ledger-review-summary.md");
    let nas_ledger = nas.join("development-ledger.md");
    let evidence = temp.path().join("evidence");
    fs::create_dir(&evidence).unwrap();
    let review = evidence.join("verification.md");
    for path in [&ledger, &ordinary_reference, &nas_ledger, &review] {
        fs::write(path, "# 문서").unwrap();
    }

    let first = root.join("handover_20261119_a.md");
    let newest = root.join("handover_20261119_z.txt");
    let other = root.join("handover_20261120_other.md");
    let snapshot = root.join("handover_20261119_z.snapshot.json");
    let receipt = root.join("confirmed-push.json");
    let hash = "0192345678901234567890123456789012345678";
    fs::write(
        &first,
        "origin/main 1111111 [이전 기록](../outside-push.json)",
    )
    .unwrap();
    fs::write(
        &newest,
        format!("origin/main `{hash}` [푸시 영수증](confirmed-push.json)\nnext_task: T-A02"),
    )
    .unwrap();
    fs::write(&other, "# 다른 프로젝트").unwrap();
    fs::write(&snapshot, "{}").unwrap();
    fs::write(
        &receipt,
        json!({"remoteMain":hash,"verifiedAtUtc":"2026-11-19T06:40:04Z"}).to_string(),
    )
    .unwrap();
    let now = SystemTime::now();
    fs::File::options()
        .write(true)
        .open(&first)
        .unwrap()
        .set_modified(now - Duration::from_secs(30))
        .unwrap();
    fs::File::options()
        .write(true)
        .open(&newest)
        .unwrap()
        .set_modified(now)
        .unwrap();

    let engine = Engine::open(temp.path().join("data")).unwrap();
    engine.mutate(json!({"entity":"project","action":"upsert","value":{
        "id":"p","name":"프로젝트","root":project,"referenceDocuments":[ledger,ordinary_reference]
    }}),None).unwrap();
    engine
        .mutate(
            json!({"entity":"project","action":"upsert","value":{
                "id":"q","name":"다른 프로젝트","root":temp.path().join("other")
            }}),
            None,
        )
        .unwrap();
    let knowledge = engine.knowledge();
    for (revision, (id, location, scope, project_id, path, role)) in [
        ("shared", "local", "global", None, root.clone(), "handover"),
        ("nas", "nas", "project", Some("p"), nas.clone(), "checklist"),
        ("review", "local", "project", Some("p"), evidence, "review"),
        (
            "unavailable",
            "local",
            "global",
            None,
            temp.path().join("missing"),
            "handover",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        knowledge
            .upsert_document_source(
                json!({
                    "sourceId":id,"scope":scope,"projectId":project_id,"root":path,
                    "location":location,"roles":[role],"enabled":true
                }),
                revision as u64,
            )
            .unwrap();
    }
    knowledge
        .scan_with_executable(
            &["shared".into(), "nas".into(), "review".into()],
            true,
            Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            Duration::from_secs(5),
        )
        .unwrap();
    let unlinked = knowledge.list_unlinked_documents(0).unwrap();
    for (id, path, revision) in [("p", &first, 0), ("p", &newest, 1), ("q", &other, 0)] {
        let document = unlinked["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|doc| doc["path"] == path.file_name().unwrap().to_str().unwrap())
            .unwrap();
        knowledge
            .set_document_project_link(id, document["documentId"].as_str().unwrap(), true, revision)
            .unwrap();
    }
    let documents = knowledge.list_project_documents("p", 0).unwrap();
    let version = |source: &str| {
        documents["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|doc| doc["sourceId"] == source)
            .unwrap()["versionId"]
            .clone()
    };
    knowledge.save_progress_basis(json!({"basisId":"resume","version":1,"projectId":"p",
        "name":"개발 원장","kind":"development","sourceVersionIds":[version("nas"),version("review")],
        "authoritativeSourceIds":["nas","review"],"tasks":[{"taskId":"T1","title":"진행 중","revision":1,"state":"inProgress"}]
    }),2).unwrap();

    let result = knowledge
        .execute_command(
            json!({"command":"get_project_resume_documents","projectId":"p"}),
            true,
            true,
        )
        .unwrap();
    let handovers = result["handovers"].as_array().unwrap();
    assert_eq!(handovers.len(), 2);
    assert_eq!(handovers[0]["path"], json!(newest));
    assert_eq!(handovers[0]["date"], "2026-11-19");
    assert!(handovers[0]["modifiedAt"].is_string());
    assert_eq!(handovers[0]["nextTask"], json!({"id":"T-A02"}));
    assert_eq!(
        handovers[0]["previousRemote"],
        json!({"ref":"origin/main","head":hash})
    );
    assert_eq!(handovers[1]["path"], json!(first));
    assert!(handovers[1].get("previousRemote").is_none());
    assert_eq!(
        result["ledgers"],
        json!([
            {"path":ledger,"kind":"local"},
            {"path":nas_ledger,"kind":"nas"},
        ])
    );
    assert_eq!(result["issues"].as_array().unwrap().len(), 1);
}
