// 참고 자료의 증분 수집과 제한 내 이어 읽기를 검증한다.
use devdock_core::{knowledge::scanner::sha256, service::Engine};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fixture() -> (tempfile::TempDir, Engine, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("handovers");
    fs::create_dir(&root).unwrap();
    let engine = Engine::open(temp.path().join("data")).unwrap();
    engine
        .mutate(
            json!({
                "entity":"project","action":"upsert","value":{"id":"p","name":"Fixture","root":root}
            }),
            None,
        )
        .unwrap();
    engine.knowledge().upsert_document_source(json!({
        "sourceId":"shared-handovers","scope":"global","location":"local","roles":["handover"],
        "root":root,"enabled":true
    }), 0).unwrap();
    (temp, engine, root)
}

fn references(engine: &Engine) -> Value {
    engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf())
        .execute_command(
            json!({
                "command":"finish_project_refresh_references","sourceIds":["shared-handovers"]
            }),
            false,
            false,
        )
        .unwrap()
}

fn indexed_hash(engine: &Engine, relative: &str) -> Option<String> {
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    db.query_row(
        "SELECT json_extract(payload,'$.sha256') FROM documents WHERE source_id='shared-handovers' AND normalized_path=?1",
        [relative], |row| row.get(0)
    ).ok()
}

#[test]
fn normal_reference_refresh_reuses_metadata_and_reads_new_paths() {
    let (_temp, engine, root) = fixture();
    let existing = root.join("existing.md");
    fs::write(&existing, b"original").unwrap();
    references(&engine);
    let original_mtime = fs::metadata(&existing).unwrap().modified().unwrap();
    fs::write(&existing, b"modified").unwrap();
    fs::File::options()
        .write(true)
        .open(&existing)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(original_mtime))
        .unwrap();
    fs::write(root.join("new.md"), b"new").unwrap();
    let report = references(&engine);
    assert_eq!(report["sources"][0]["state"], "online", "{report}");
    assert_eq!(
        indexed_hash(&engine, "existing.md"),
        Some(sha256(b"original"))
    );
    assert_eq!(indexed_hash(&engine, "new.md"), Some(sha256(b"new")));
}

#[test]
fn only_the_exact_root_inventory_gets_the_extended_limit() {
    let (_temp, engine, root) = fixture();
    let inventory = "approved-inventory.json";
    let mut source = engine.knowledge().get_document_config().unwrap()["sources"][0].clone();
    source["largeReferencePaths"] = json!([inventory]);
    engine
        .knowledge()
        .upsert_document_source(source, 1)
        .unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    let data = vec![b' '; 3 * 1024 * 1024];
    fs::write(root.join(inventory), &data).unwrap();
    fs::write(root.join("nested").join(inventory), &data).unwrap();
    fs::write(root.join("other.json"), &data).unwrap();
    let report = references(&engine);
    assert_eq!(
        report["sources"][0]["problemCounts"]["fileLimit"], 2,
        "{report}"
    );
    assert_eq!(
        indexed_hash(&engine, &inventory.to_ascii_lowercase()),
        Some(sha256(&data))
    );
    assert!(indexed_hash(
        &engine,
        &format!("nested/{}", inventory.to_ascii_lowercase())
    )
    .is_none());
    assert!(indexed_hash(&engine, "other.json").is_none());
}

#[test]
fn a_reference_scan_finishes_past_its_entry_budget() {
    let (_temp, engine, root) = fixture();
    for number in 0..6005 {
        fs::create_dir(root.join(format!("entry-{number:04}"))).unwrap();
    }
    fs::write(root.join("last.md"), b"past the first page").unwrap();
    let mut report = references(&engine);
    if report["sources"][0]["continuationPending"] == true {
        report = references(&engine);
    }
    assert_eq!(report["sources"][0]["state"], "online", "{report}");
    assert_eq!(
        indexed_hash(&engine, "last.md"),
        Some(sha256(b"past the first page"))
    );
}

#[test]
fn a_saved_reference_page_is_resumed_before_freshness_is_finalized() {
    let (_temp, engine, root) = fixture();
    fs::write(root.join("a.md"), b"previous page").unwrap();
    references(&engine);
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let checkpoint = json!({
        "id":"saved-pass","revision":1,"protected":sha256(b"[]"),"rehash":false,"after":"a.md",
        "problems":{"count":0,"by_code":{},"details":[],"errors":[]}
    });
    db.execute(
        "UPDATE document_scan_state SET payload=json_set(payload,'$.referencePage',json(?1)) WHERE source_id='shared-handovers'",
        [checkpoint.to_string()],
    ).unwrap();
    db.execute(
        "UPDATE documents SET payload=json_set(payload,'$.referencePageId','saved-pass') WHERE normalized_path='a.md'",
        [],
    ).unwrap();
    fs::write(root.join("b.md"), b"next page").unwrap();
    let result = references(&engine);
    assert_eq!(result["sources"][0]["state"], "online", "{result}");
    assert!(result["sources"][0].get("continuationPending").is_none());
    let fresh: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM documents d JOIN document_scan_state s USING(source_id)
         WHERE json_extract(d.payload,'$.lastSeenAt')=json_extract(s.payload,'$.lastSuccessAt')
           AND json_type(s.payload,'$.referencePage') IS NULL
           AND json_type(d.payload,'$.referencePageId') IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        fresh, 2,
        "documents from both pages are marked fresh together"
    );
}

#[test]
fn a_checkpoint_from_an_old_scope_never_skips_a_new_early_path() {
    let (_temp, engine, root) = fixture();
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let checkpoint = json!({
        "referencePage": {
            "id":"stale-pass","revision":0,"protected":sha256(b"[]"),"rehash":false,"after":"z.md",
            "problems":{"count":0,"by_code":{},"details":[],"errors":[]}
        }
    });
    db.execute(
        "UPDATE document_scan_state SET payload=?1 WHERE source_id='shared-handovers'",
        [checkpoint.to_string()],
    )
    .unwrap();
    fs::write(root.join("a.md"), b"new scope").unwrap();
    let result = references(&engine);
    assert_eq!(result["sources"][0]["state"], "online", "{result}");
    assert_eq!(indexed_hash(&engine, "a.md"), Some(sha256(b"new scope")));
}

#[test]
fn a_due_reference_audit_reads_content_even_when_metadata_matches() {
    let (_temp, engine, root) = fixture();
    let file = root.join("audit.md");
    fs::write(&file, b"original").unwrap();
    references(&engine);
    let original_mtime = fs::metadata(&file).unwrap().modified().unwrap();
    fs::write(&file, b"modified").unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(original_mtime))
        .unwrap();
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    db.execute(
        "UPDATE document_scan_state SET payload=json_set(payload,'$.lastReferenceAuditAt','2000-01-01T00:00:00Z') WHERE source_id='shared-handovers'",
        [],
    ).unwrap();
    let result = references(&engine);
    assert_eq!(result["sources"][0]["state"], "online", "{result}");
    assert_eq!(indexed_hash(&engine, "audit.md"), Some(sha256(b"modified")));
}

#[test]
fn an_unchanged_source_file_recreates_its_missing_cache_blob() {
    let (_temp, engine, root) = fixture();
    let bytes = b"recover from the unchanged source";
    fs::write(root.join("existing.md"), bytes).unwrap();
    assert_eq!(references(&engine)["sources"][0]["state"], "online");
    let cache = engine.data_dir().join("document-cache").join(sha256(bytes));
    fs::remove_file(&cache).unwrap();

    let result = references(&engine);
    assert_eq!(result["sources"][0]["state"], "online", "{result}");
    assert_eq!(fs::read(cache).unwrap(), bytes);
}

#[test]
fn a_changed_reference_page_cannot_inherit_freshness_from_the_previous_hash() {
    let (_temp, engine, root) = fixture();
    fs::write(root.join("evidence.md"), b"original").unwrap();
    assert_eq!(references(&engine)["sources"][0]["state"], "online");
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let original_version: String = db
        .query_row("SELECT version_id FROM document_versions", [], |row| {
            row.get(0)
        })
        .unwrap();
    engine
        .knowledge()
        .pin_document_version(&original_version, "pinned")
        .unwrap();

    let stage = tempfile::tempdir().unwrap();
    let changed = b"replacement";
    let hash = sha256(changed);
    fs::write(stage.path().join(&hash), changed).unwrap();
    engine
        .knowledge()
        .ingest_scan_result(
            json!({
                "revision":1,
                "sources":[{
                    "sourceId":"shared-handovers","state":"online",
                    "checkedAt":chrono::Utc::now().to_rfc3339(),
                    "files":[{"path":"evidence.md","sha256":hash,"bytes":changed.len()}],
                    "referencePage":{"id":"new-pass","after":"evidence.md"}
                }]
            }),
            stage.path(),
        )
        .unwrap();

    let inherited: bool = db.query_row(
        "SELECT COALESCE(json_extract(d.payload,'$.lastSeenAt')=json_extract(s.payload,'$.lastSuccessAt'),0)
         FROM documents d JOIN document_scan_state s USING(source_id) WHERE normalized_path='evidence.md'",
        [], |row| row.get(0),
    ).unwrap();
    assert!(
        !inherited,
        "a different hash must await completion of its own reference pass"
    );
    assert_eq!(
        engine
            .knowledge()
            .read_document_version(&original_version, 1, 1)
            .unwrap()["text"],
        "original"
    );
}

#[test]
fn a_cached_reference_is_revalidated_if_its_blob_changes_while_waiting_to_publish() {
    let (_temp, engine, root) = fixture();
    fs::write(root.join("evidence.md"), b"original").unwrap();
    assert_eq!(references(&engine)["sources"][0]["state"], "online");
    let cache = engine
        .data_dir()
        .join("document-cache")
        .join(sha256(b"original"));
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(engine.data_dir().join("document-scan-cache.lock"))
        .unwrap();
    lock.lock().unwrap();
    let (events, waiting) = std::sync::mpsc::channel();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf())
        .with_reference_cache_wait(move |_, active| {
            if active {
                let _ = events.send(());
            }
        });
    let report = std::thread::scope(|scope| {
        let refresh = scope.spawn(|| {
            knowledge.execute_command(
            json!({"command":"finish_project_refresh_references","sourceIds":["shared-handovers"]}),
            false, false
        ).unwrap()
        });
        let ready = waiting.recv_timeout(std::time::Duration::from_secs(10));
        if ready.is_ok() {
            fs::write(&cache, b"modified").unwrap();
        }
        drop(lock);
        ready.unwrap();
        refresh.join().unwrap()
    });
    assert_eq!(report["sources"][0]["state"], "error", "{report}");
    assert!(report["sources"][0]["detail"]
        .as_str()
        .unwrap()
        .contains("cache hash mismatch"));
    assert_eq!(
        indexed_hash(&engine, "evidence.md"),
        Some(sha256(b"original"))
    );
}
