// 실제 자식 프로세스로 문서 수집의 격리와 캐시 보존을 검증한다.
use devdock_core::{knowledge::scanner, service::Engine};
use serde_json::json;
use std::{fs, path::Path, time::Duration};
use tempfile::TempDir;
fn fixture() -> (TempDir, Engine, String) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("문서 폴더");
    fs::create_dir(&root).unwrap();
    let e = Engine::open(d.path().join("data")).unwrap();
    e.mutate(
        json!({"entity":"project","action":"upsert","value":{"id":"p","name":"P","root":root}}),
        None,
    )
    .unwrap();
    e.knowledge().upsert_document_source(json!({"sourceId":"s","scope":"project","projectId":"p","location":"nas","root":root,"roles":["handover"],"enabled":true}),0).unwrap();
    (d, e, root.to_string_lossy().into_owned())
}
fn scan(e: &Engine) -> serde_json::Value {
    e.knowledge()
        .scan_with_executable(
            &["s".into()],
            true,
            Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            Duration::from_secs(5),
        )
        .unwrap()
}
#[test]
fn unc_korean_path_roundtrip_and_worker_skips_engine_startup() {
    let (_d, e, root) = fixture();
    fs::write(
        Path::new(&root).join("인수인계.md"),
        "# 작업\n- [x] T1 구현",
    )
    .unwrap();
    assert_eq!(scan(&e)["state"], "completed");
    let v = e.knowledge().list_project_documents("p", 0).unwrap();
    assert_eq!(v["documents"].as_array().unwrap().len(), 1);
    let id = v["documents"][0]["versionId"].as_str().unwrap();
    assert!(
        e.knowledge().read_document_version(id, 1, 200).unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("구현")
    );
}
#[test]
fn same_metadata_force_hash_detects_change() {
    let (_d, e, root) = fixture();
    let p = Path::new(&root).join("a.md");
    fs::write(&p, "aaaa").unwrap();
    scan(&e);
    let old = fs::metadata(&p).unwrap().modified().unwrap();
    fs::write(&p, "bbbb").unwrap();
    fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(old))
        .unwrap();
    scan(&e);
    let c = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    assert_eq!(
        c.query_row("SELECT COUNT(*) FROM document_versions", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}
#[test]
fn partial_scan_never_deletes_and_invalid_utf8_is_explicit() {
    let (_d, e, root) = fixture();
    fs::write(Path::new(&root).join("a.md"), "valid").unwrap();
    scan(&e);
    fs::write(Path::new(&root).join("bad.md"), [0xff, 0xfe]).unwrap();
    assert_eq!(scan(&e)["sources"][0]["state"], "partial");
    assert_eq!(
        e.knowledge().list_project_documents("p", 0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn offline_keeps_last_valid_cache() {
    let (_d, e, root) = fixture();
    fs::write(Path::new(&root).join("a.md"), "valid").unwrap();
    scan(&e);
    fs::rename(&root, format!("{root}-offline")).unwrap();
    assert_eq!(scan(&e)["sources"][0]["state"], "offline");
    assert_eq!(
        e.knowledge().list_project_documents("p", 0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn project_refresh_reports_offline_nas_without_losing_local_results() {
    let (_d, e, root) = fixture();
    let local = Path::new(&root).join("../local");
    fs::create_dir(&local).unwrap();
    let local = local.canonicalize().unwrap();
    fs::write(local.join("checklist.md"), "- [x] T1").unwrap();
    let k = e.knowledge().with_worker_executable(
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf(),
    );
    k.upsert_document_source(json!({"sourceId":"local","scope":"project","projectId":"p","location":"local","root":local,"roles":["checklist"],"enabled":true}), 1).unwrap();
    fs::rename(&root, format!("{root}-offline")).unwrap();

    let value = k.refresh_project_sources(Some("p")).unwrap();
    let result = value["sources"].as_array().unwrap();
    assert_eq!(result.len(), 2);
    let local = result.iter().find(|item| item["sourceId"] == "local").unwrap();
    let nas = result.iter().find(|item| item["sourceId"] == "s").unwrap();
    assert_eq!(local["state"], "online");
    assert_eq!(nas["state"], "offline");
    assert_eq!(nas["projectIds"], json!(["p"]));
    assert!(nas["reason"].is_string());
    assert_eq!(k.list_project_documents("p", 0).unwrap()["documents"][0]["path"], "checklist.md");
}

#[test]
fn project_refresh_limits_the_retry_to_relevant_global_sources() {
    let (dir, e, _) = fixture();
    let shared = dir.path().join("shared");
    fs::create_dir(&shared).unwrap();
    fs::write(shared.join("note.md"), "일반 작업 기록").unwrap();
    e.mutate(
        json!({"entity":"project","action":"upsert","value":{"id":"other","name":"Another Project","root":shared}}),
        None,
    )
    .unwrap();
    let k = e.knowledge().with_worker_executable(
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf(),
    );
    k.upsert_document_source(json!({"sourceId":"shared","scope":"global","location":"local","root":shared,"roles":["dailyLog"],"enabled":true}), 1).unwrap();
    k.refresh_project_sources(None).unwrap();
    let doc = k.list_unlinked_documents(0).unwrap();
    let id = doc["documents"][0]["documentId"].as_str().unwrap();
    k.set_document_project_link("other", id, true, 0).unwrap();
    fs::rename(&shared, dir.path().join("shared-offline")).unwrap();

    let retry = k.refresh_project_sources(Some("p")).unwrap();
    assert_eq!(retry["sources"].as_array().unwrap().len(), 1);
    assert_eq!(retry["sources"][0]["sourceId"], "s");
    let all = k.refresh_project_sources(None).unwrap();
    let global = all["sources"]
        .as_array().unwrap().iter()
        .find(|result| result["sourceId"] == "shared").unwrap();
    assert_eq!(global["state"], "offline");
    assert_eq!(global["projectIds"], json!(["other"]));
}
#[test]
fn source_revision_change_rejects_scan_result() {
    let (_d, e, _root) = fixture();
    let mut cfg = e.knowledge().get_document_config().unwrap();
    cfg["nasIntervalSec"] = json!(60);
    e.knowledge().save_document_config(cfg, 1).unwrap();
    assert!(e
        .knowledge()
        .ingest_scan_result(json!({"revision":1,"sources":[]}), Path::new("missing"))
        .unwrap_err()
        .contains("conflict"));
}
#[test]
fn timeout_kills_and_reaps_child() {
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Start-Sleep -Seconds 20",
    ]);
    let started = std::time::Instant::now();
    assert!(scanner::run_bounded(cmd, Duration::from_millis(100))
        .unwrap_err()
        .contains("timeout"));
    assert!(started.elapsed() < Duration::from_secs(3));
}
#[test]
fn timeout_keeps_last_valid_cache_and_file_limit_is_partial() {
    let (_d, e, root) = fixture();
    fs::write(Path::new(&root).join("a.md"), "valid").unwrap();
    scan(&e);
    let result = e
        .knowledge()
        .scan_with_executable(
            &["s".into()],
            true,
            Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            Duration::ZERO,
        )
        .unwrap();
    assert_eq!(result["sources"][0]["state"], "timeout");
    assert_eq!(
        e.knowledge().list_project_documents("p", 0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    fs::write(
        Path::new(&root).join("large.md"),
        vec![b'a'; 2 * 1024 * 1024 + 1],
    )
    .unwrap();
    assert_eq!(scan(&e)["sources"][0]["state"], "partial");
}
#[test]
fn cache_cleanup_preserves_referenced_and_latest_versions() {
    let (_d, e, root) = fixture();
    let path = Path::new(&root).join("a.md");
    fs::write(&path, "first").unwrap();
    scan(&e);
    let old = e.knowledge().list_project_documents("p", 0).unwrap()["documents"][0]["versionId"]
        .as_str()
        .unwrap()
        .to_owned();
    e.knowledge()
        .pin_document_version(&old, "accepted-evidence")
        .unwrap();
    fs::write(&path, "second").unwrap();
    scan(&e);
    let c = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    c.execute(
        "UPDATE document_versions SET captured_at='2000-01-01T00:00:00Z' WHERE version_id=?1",
        [&old],
    )
    .unwrap();
    e.knowledge().cleanup_document_cache().unwrap();
    assert!(e.knowledge().read_document_version(&old, 1, 1).is_ok());
}

#[test]
fn cleanup_commit_failure_never_removes_cache_bytes() {
    let (_d, e, root) = fixture();
    let p = Path::new(&root).join("a.md");
    fs::write(&p, "first").unwrap();
    scan(&e);
    let old = e.knowledge().list_project_documents("p", 0).unwrap()["documents"][0]["versionId"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(&p, "second").unwrap();
    scan(&e);
    let c = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    c.execute(
        "UPDATE document_versions SET captured_at='2000-01-01T00:00:00Z' WHERE version_id=?1",
        [&old],
    )
    .unwrap();
    c.execute_batch("CREATE TABLE failure_pin(id TEXT REFERENCES document_versions(version_id) DEFERRABLE INITIALLY DEFERRED); CREATE TRIGGER fail_cleanup AFTER DELETE ON document_versions BEGIN INSERT INTO failure_pin VALUES('missing'); END;").unwrap();
    assert!(e.knowledge().cleanup_document_cache().is_err());
    assert!(e.knowledge().read_document_version(&old, 1, 1).is_ok());
}

#[test]
fn cache_cleanup_preserves_an_older_version_when_it_becomes_current_again() {
    let (_d, e, root) = fixture();
    let p = Path::new(&root).join("a.md");
    fs::write(&p, "first").unwrap();
    scan(&e);
    let k = e.knowledge();
    let old = k.list_project_documents("p", 0).unwrap()["documents"][0]["versionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let c = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    c.execute(
        "UPDATE document_versions SET captured_at='2000-01-01T00:00:00Z' WHERE version_id=?1",
        [&old],
    )
    .unwrap();
    fs::write(&p, "second").unwrap();
    scan(&e);
    fs::write(&p, "first").unwrap();
    scan(&e);
    k.cleanup_document_cache().unwrap();
    assert_eq!(
        k.read_document_version(&old, 1, 1).unwrap()["text"],
        "first"
    );
}

#[test]
fn failed_scan_ingest_cleans_worker_staging() {
    let (_dir, e, root) = fixture();
    fs::write(Path::new(&root).join("a.md"), "스테이징 파일").unwrap();
    // Fail after the actual worker has staged bytes, before any DB row can commit.
    let c = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    c.execute_batch("CREATE TRIGGER fail_scan BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'fixture'); END;").unwrap();
    assert!(e
        .knowledge()
        .scan_with_executable(
            &["s".into()],
            true,
            Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            Duration::from_secs(5)
        )
        .is_err());
    assert_eq!(
        fs::read_dir(e.data_dir().join("document-staging"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn leftover_lock_files_do_not_block_a_refresh() {
    let (_dir, engine, root) = fixture();
    fs::write(Path::new(&root).join("checklist.md"), "- [x] T1").unwrap();
    for kind in ["nas", "cache"] {
        fs::write(engine.data_dir().join(format!("document-scan-{kind}.lock")), "old-process-token").unwrap();
    }
    let knowledge = engine.knowledge().with_worker_executable(
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf(),
    );
    let reply = knowledge.refresh_project_sources(None).unwrap();
    assert_eq!(reply["sources"][0]["state"], "online", "{reply}");
    assert_eq!(knowledge.list_project_documents("p", 0).unwrap()["documents"][0]["path"], "checklist.md");
}

#[test]
fn an_automatic_scan_waits_for_a_live_cache_writer() {
    let (_dir, engine, root) = fixture();
    fs::write(Path::new(&root).join("checklist.md"), "- [x] T1").unwrap();
    let file = fs::File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .open(engine.data_dir().join("document-scan-cache.lock"))
        .unwrap();
    file.lock().unwrap();
    std::thread::scope(|scope| {
        let scan = scope.spawn(|| engine.knowledge().scan_with_executable(
            &["s".into()],
            false,
            Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            Duration::from_secs(5),
        ));
        let staging = engine.data_dir().join("document-staging");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let worker_ready = || {
            staging.read_dir().ok().into_iter().flatten().flatten()
                .any(|entry| entry.path().join("result.json").is_file())
        };
        while !worker_ready() && !scan.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(worker_ready(), "the scan worker must finish while the cache is locked");
        assert!(!scan.is_finished());
        assert!(engine.knowledge().list_project_documents("p", 0).unwrap()["documents"]
            .as_array().unwrap().is_empty());
        drop(file);
        assert_eq!(scan.join().unwrap().unwrap()["sources"][0]["state"], "online");
    });
}