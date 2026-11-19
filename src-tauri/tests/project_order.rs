// 프로젝트 표시 순서를 원장에 저장하고 충돌 시 기존 순서를 보존하는지 확인한다.
use devdock_core::service::Engine;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn project_order_survives_reopen_and_rejects_stale_or_invalid_requests() {
    let data = tempdir().unwrap();
    let engine = Engine::open(data.path().into()).unwrap();
    for id in ["one", "archived", "two", "three"] {
        engine
            .mutate(
                json!({"entity":"project","action":"upsert","value":{"id":id,"name":id,"root":".","archived":id=="archived"}}),
                None,
            )
            .unwrap();
    }
    let revision = engine.registry().unwrap()["revision"].as_u64().unwrap();
    let operation = |ids| json!({"entity":"project","action":"reorder","value":{"projectIds":ids}});
    for ids in [
        json!(["one", "two"]),
        json!(["one", "one", "two"]),
        json!(["one", "archived", "two"]),
        json!(["one", "two", "missing"]),
        json!(["one", "two", 3]),
    ] {
        assert!(engine.mutate(operation(ids), Some(revision)).is_err());
    }
    let reorder = operation(json!(["three", "one", "two"]));
    assert!(engine.mutate(reorder.clone(), None).is_err());
    assert!(engine.mutate(reorder.clone(), Some(revision - 1)).is_err());
    assert_eq!(engine.registry().unwrap()["revision"], revision);
    engine.mutate(reorder, Some(revision)).unwrap();
    drop(engine);

    let engine = Engine::open(data.path().into()).unwrap();
    let registry = engine.registry().unwrap();
    assert_eq!(registry["revision"], revision + 1);
    assert_eq!(registry["projects"][1]["id"], "archived");
    let snapshot = engine.snapshot().unwrap();
    let visible: Vec<_> = snapshot["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["id"].as_str().unwrap())
        .collect();
    assert_eq!(visible, ["three", "one", "two"]);
}
