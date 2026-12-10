// 실제 자식 프로세스로 문서 수집의 격리와 캐시 보존을 검증한다.
use devdock_core::{knowledge::scanner, service::Engine};
use serde_json::json;
use std::{fs, path::Path, time::Duration};
use tempfile::TempDir;
fn fixture() -> (TempDir, Engine, String) {
    fixture_with_location("nas")
}

fn fixture_with_location(location: &str) -> (TempDir, Engine, String) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("문서 폴더");
    fs::create_dir(&root).unwrap();
    let e = Engine::open(d.path().join("data")).unwrap();
    e.mutate(
        json!({"entity":"project","action":"upsert","value":{"id":"p","name":"P","root":root}}),
        None,
    )
    .unwrap();
    e.knowledge().upsert_document_source(json!({"sourceId":"s","scope":"project","projectId":"p","location":location,"root":root,"roles":["handover"],"enabled":true}),0).unwrap();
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
fn refresh_prunes_unrelated_directories_and_preserves_include_prefixes() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge().with_worker_executable(
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf(),
    );
    knowledge.upsert_document_source(json!({
        "sourceId":"s","scope":"project","projectId":"p","location":"local",
        "root":root,"roles":["checklist"],"enabled":true,
        "include":["docs/report","docs/nested/checklist.md"]
    }), 1).unwrap();
    let root = Path::new(&root);
    fs::create_dir_all(root.join("docs/reports")).unwrap();
    fs::create_dir_all(root.join("docs/nested")).unwrap();
    fs::create_dir_all(root.join("docs/artefacts/a/b/c/d/e/f/g/h/i")).unwrap();
    fs::write(root.join("docs/reports/a.md"), "retained prefix").unwrap();
    fs::write(root.join("docs/nested/checklist.md"), "retained exact include").unwrap();

    let result = knowledge.refresh_project_sources(Some("p")).unwrap();
    assert_eq!(result["sources"][0]["state"], "online", "{result}");
    let documents = knowledge.list_project_documents("p", 0).unwrap();
    let mut paths: Vec<_> = documents["documents"].as_array().unwrap().iter()
        .map(|item| item["path"].as_str().unwrap()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["docs/nested/checklist.md", "docs/reports/a.md"]);
}

#[test]
fn discovery_ignores_excluded_and_unsupported_files_in_entry_budget() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    knowledge
        .upsert_document_source(
            json!({
                "sourceId": "s", "scope": "project", "projectId": "p", "location": "local",
                "root": root, "roles": ["handover"], "enabled": true, "exclude": ["draft-"]
            }),
            1,
        )
        .unwrap();
    let root = Path::new(&root);
    for index in 0..5_001 {
        fs::File::create(root.join(format!("asset-{index}.png"))).unwrap();
        fs::File::create(root.join(format!("draft-{index}.md"))).unwrap();
    }
    fs::create_dir(root.join("reports")).unwrap();
    fs::write(root.join("reports/HANDOVER.md"), "handover").unwrap();

    let result = scan(&engine);
    let source = &result["sources"][0];
    assert_eq!(source["state"], "online", "{}", source["problems"]);
    assert_eq!(source["files"].as_array().unwrap().len(), 1);
    assert_eq!(source["files"][0]["path"], "reports/HANDOVER.md");
}

#[test]
fn discovery_reports_when_documents_and_directories_exceed_entry_budget() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("documents");
    let stage = dir.path().join("stage");
    fs::create_dir_all(root.join("reports")).unwrap();
    fs::create_dir_all(root.join("notes")).unwrap();
    fs::create_dir(&stage).unwrap();
    for index in 0..4_999 {
        fs::File::create(root.join(format!("report-{index}.md"))).unwrap();
    }
    let request = stage.join("request.json");
    fs::write(
        &request,
        json!({"sources": [{"sourceId": "s", "root": root, "location": "local"}]}).to_string(),
    )
    .unwrap();

    scanner::run_scan_worker(&request).unwrap();
    let result: serde_json::Value =
        serde_json::from_slice(&fs::read(stage.join("result.json")).unwrap()).unwrap();
    let source = &result["sources"][0];
    assert_eq!(source["state"], "partial");
    assert_eq!(source["problemCounts"], json!({"entryLimit": 1}));
}

#[test]
fn refresh_reports_relative_paths_sizes_and_traversal_failures() {
    let (_dir, engine, root) = fixture_with_location("local");
    let root = Path::new(&root);
    fs::create_dir_all(root.join("a/b/c/d/e/f/g/h/i/j")).unwrap();
    fs::write(root.join("bad.md"), [0xff]).unwrap();
    fs::File::create(root.join("large.json")).unwrap().set_len(2_097_153).unwrap();
    let knowledge = engine.knowledge().with_worker_executable(
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf(),
    );
    let result = knowledge.refresh_project_sources(Some("p")).unwrap();
    let source = &result["sources"][0];
    assert_eq!(source["state"], "partial");
    assert_eq!(source["problemCount"], 3, "{source}");
    let problems = source["problems"].as_array().unwrap();
    let problem = |code: &str| problems.iter().find(|item| item["code"] == code).unwrap();
    assert_eq!(problem("invalidUtf8")["path"], "bad.md");
    assert_eq!(problem("depthLimit")["path"], "a/b/c/d/e/f/g/h/i");
    assert_eq!(problem("fileLimit")["path"], "large.json");
    assert_eq!(problem("fileLimit")["actualBytes"], 2_097_153);
    assert_eq!(problem("fileLimit")["limitBytes"], 2_097_152);
    let states = knowledge.source_states().unwrap();
    assert_eq!(states["sources"][0]["problems"], source["problems"]);
}

#[test]
fn refresh_reads_every_local_official_source_before_discovering_references() {
    let (dir, engine, root) = fixture_with_location("local");
    let first = Path::new(&root);
    let second = dir.path().join("second");
    fs::create_dir(&second).unwrap();
    let knowledge = engine.knowledge().with_worker_executable(
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf(),
    );
    knowledge.upsert_document_source(json!({
        "sourceId":"t","scope":"project","projectId":"p","location":"local",
        "root":second,"roles":["checklist"],"enabled":true
    }), 1).unwrap();
    fs::write(first.join("s.md"), "- [ ] S01 첫 번째").unwrap();
    fs::write(second.join("t.md"), "- [ ] T01 두 번째").unwrap();
    knowledge.refresh_project_sources(Some("p")).unwrap();
    let documents = knowledge.list_project_documents("p", 0).unwrap();
    for (index, (source, task, title)) in [("s", "S01", "첫 번째"), ("t", "T01", "두 번째")].into_iter().enumerate() {
        let document = documents["documents"].as_array().unwrap().iter()
            .find(|item| item["sourceId"] == source).unwrap();
        knowledge.save_progress_basis(json!({
            "basisId":source,"version":1,"projectId":"p","name":title,"kind":"development",
            "authoritativeSourceIds":[source],"sourceVersionIds":[document["versionId"]],
            "tasks":[{"taskId":task,"title":title,"revision":1,"state":"pending"}]
        }), index as i64).unwrap();
    }
    fs::write(first.join("bad-reference.txt"), [0xff]).unwrap();

    let result = knowledge.refresh_project_sources(Some("p")).unwrap();
    let reports = result["sources"].as_array().unwrap();
    assert_eq!(reports[0]["state"], "partial", "{result}");
    assert_eq!(reports[1]["state"], "online", "{result}");
    let timings = result["documentTimings"].as_array().expect("document stage timings");
    assert_eq!(timings.len(), 1);
    let local = &timings[0];
    assert_eq!(local["location"], "local");
    assert!(local["lockWaitMs"].is_u64());
    assert!(local["officialMs"].is_u64());
    assert!(local["discoveryMs"].is_u64());
    let first_discovery = reports.iter().map(|item| item["checkedAt"].as_str().unwrap()).min().unwrap();
    let db = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    let (count, last_official): (i64, String) = db.query_row(
        "SELECT COUNT(*), MAX(checked_at) FROM document_official_observations
         WHERE observation_id=?1 AND sha256 IS NOT NULL",
        [result["observationId"].as_str().unwrap()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).unwrap();
    assert_eq!(count, 2);
    assert!(last_official.as_str() <= first_discovery);

    let official_only = knowledge
        .refresh_project_sources_selected(Some("p"), None, true, Some("s"))
        .unwrap();
    let timings = official_only["documentTimings"].as_array().unwrap();
    assert_eq!(timings.len(), 1);
    assert!(timings[0]["officialMs"].is_u64());
    assert!(timings[0].get("discoveryMs").is_none());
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
    let timings = value["documentTimings"].as_array().expect("document stage timings");
    assert_eq!(timings.len(), 2);
    for location in ["local", "nas"] {
        let timing = timings.iter().find(|timing| timing["location"] == location).unwrap();
        assert!(timing["lockWaitMs"].is_u64());
        assert!(timing.get("officialMs").is_none());
        assert!(timing["discoveryMs"].is_u64());
    }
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

const MIB: usize = 1024 * 1024;

#[test]
fn local_shared_handover_stages_up_to_96_mib_but_keeps_other_source_limits() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    knowledge.upsert_document_source(json!({
        "sourceId":"shared","scope":"global","location":"local",
        "root":root,"roles":["handover"],"enabled":true
    }), 1).unwrap();
    knowledge.upsert_document_source(json!({
        "sourceId":"shared-nas","scope":"global","location":"nas",
        "root":root,"roles":["handover"],"enabled":true
    }), 2).unwrap();
    let root = Path::new(&root);
    for index in 0..97 {
        fs::File::create(root.join(format!("report-{index:02}.txt")))
            .unwrap()
            .set_len(MIB as u64)
            .unwrap();
    }
    let result = knowledge.scan_with_executable(
        &[],
        true,
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
        Duration::from_secs(30),
    ).unwrap();
    let sources = result["sources"].as_array().unwrap();
    for (id, accepted, rejected) in [("shared", 96, 1), ("s", 64, 33), ("shared-nas", 64, 33)] {
        let source = sources.iter().find(|source| source["sourceId"] == id).unwrap();
        assert_eq!(source["state"], "partial");
        assert_eq!(source["bytesRead"], accepted * MIB, "{id}");
        assert_eq!(source["files"].as_array().unwrap().len(), accepted, "{id}");
        assert_eq!(source["problemCounts"], json!({"scanByteLimit": rejected}), "{id}");
    }
}

#[test]
fn local_shared_handover_discovery_is_bounded_at_6000_entries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("documents");
    let stage = dir.path().join("stage");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&stage).unwrap();
    for index in 0..6_001 {
        fs::File::create(root.join(format!("report-{index:04}.md"))).unwrap();
    }
    let request = stage.join("request.json");
    fs::write(&request, json!({
        "sources": [{"sourceId":"s","root":root,"location":"local","scope":"global","roles":["handover"]}]
    }).to_string()).unwrap();

    scanner::run_scan_worker(&request).unwrap();
    let result: serde_json::Value =
        serde_json::from_slice(&fs::read(stage.join("result.json")).unwrap()).unwrap();
    let source = &result["sources"][0];
    assert_eq!(source["state"], "partial");
    assert_eq!(source["files"].as_array().unwrap().len(), 6_000);
    assert_eq!(source["problemCounts"], json!({"entryLimit": 1}));
}

#[test]
fn shared_local_handover_skips_browser_profiles_and_reads_large_browser_proof() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    knowledge.upsert_document_source(json!({
        "sourceId":"s","scope":"global","location":"local",
        "root":root,"roles":["handover"],"enabled":true
    }), 1).unwrap();
    let root = Path::new(&root);
    for name in ["chrome-profile", "OWNED-CHROME-PROFILE"] {
        let profile = root.join("run/evidence").join(name);
        fs::create_dir_all(profile.join("Default/a/b/c/d/e/f/g/h")).unwrap();
        fs::write(profile.join("metadata.json"), "{}").unwrap();
    }
    let evidence = root.join("run/evidence");
    let notes = evidence.join("owned-chrome-profile-notes");
    fs::create_dir(&notes).unwrap();
    fs::write(notes.join("HANDOVER.md"), "# 인수인계").unwrap();
    let proof = evidence.join("browser-proof.json");
    let mut body = Vec::from(b"{\n".as_slice());
    body.resize(3 * MIB - 2, b' ');
    body.extend(b"\n}");
    fs::write(&proof, &body).unwrap();

    let result = scan(&engine);
    let source = &result["sources"][0];
    assert_eq!(source["state"], "online", "{}", source["problems"]);
    let mut paths: Vec<_> = source["files"].as_array().unwrap().iter()
        .map(|file| file["path"].as_str().unwrap()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["run/evidence/browser-proof.json", "run/evidence/owned-chrome-profile-notes/HANDOVER.md"]);
    let documents = knowledge.list_unlinked_documents(0).unwrap();
    let document = documents["documents"].as_array().unwrap().iter()
        .find(|item| item["path"] == "run/evidence/browser-proof.json").unwrap();
    assert_eq!(document["bytes"], 3 * MIB);
    let excerpt = knowledge.read_document_version(document["versionId"].as_str().unwrap(), 1, 1).unwrap();
    assert_eq!(excerpt["text"], "{");

    fs::File::options().write(true).open(&proof).unwrap().set_len((4 * MIB + 1) as u64).unwrap();
    fs::File::create(evidence.join("archived-browser-proof.json")).unwrap().set_len((2 * MIB + 1) as u64).unwrap();
    let result = scan(&engine);
    let source = &result["sources"][0];
    assert_eq!(source["problemCounts"], json!({"fileLimit": 2}));
    let problems = source["problems"].as_array().unwrap();
    for (path, limit) in [("browser-proof.json", 4 * MIB), ("archived-browser-proof.json", 2 * MIB)] {
        assert!(problems.iter().any(|p| p["path"] == format!("run/evidence/{path}") && p["limitBytes"] == limit), "{problems:?}");
    }
}

#[test]
fn project_source_keeps_ordinary_folder_and_file_rules_for_browser_evidence() {
    let (_dir, engine, root) = fixture_with_location("local");
    let root = Path::new(&root);
    let folder = root.join("owned-chrome-profile");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("note.md"), "note").unwrap();
    fs::File::create(root.join("browser-proof.json")).unwrap().set_len((2 * MIB + 1) as u64).unwrap();

    let result = scan(&engine);
    let source = &result["sources"][0];
    assert_eq!(source["files"][0]["path"], "owned-chrome-profile/note.md");
    assert_eq!(source["problems"][0]["limitBytes"], 2 * MIB);
}

fn write_ledger(path: &Path, bytes: usize) {
    let start = b"{\"tasks\":[],\"padding\":\"";
    let end = b"\"}";
    let mut contents = Vec::from(start.as_slice());
    contents.resize(bytes - end.len(), b'a');
    contents.extend_from_slice(end);
    fs::write(path, contents).unwrap();
}

#[test]
fn explicit_local_project_ledger_uses_four_mib_in_both_scan_processes() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    knowledge.upsert_document_source(json!({
        "sourceId":"s","scope":"project","projectId":"p","location":"local",
        "root":root,"roles":["checklist"],"enabled":true,
        "include":["docs/delivery-tasks.json"]
    }), 1).unwrap();
    let docs = Path::new(&root).join("docs");
    fs::create_dir(&docs).unwrap();
    let ledger = docs.join("delivery-tasks.json");
    for size in [2_146_954, 4 * MIB] {
        write_ledger(&ledger, size);
        let result = scan(&engine);
        assert_eq!(result["sources"][0]["state"], "online", "{result}");
        let listed = knowledge.list_project_documents("p", 0).unwrap();
        assert_eq!(listed["documents"][0]["bytes"], size);
        let version = listed["documents"][0]["versionId"].as_str().unwrap();
        assert!(knowledge.read_document_version(version, 1, 1)
            .unwrap_err().contains("excerpt"));
        assert!(knowledge.create_analysis_job(json!({
            "projectId":"p", "inputVersionIds":[version]
        })).is_ok());
    }
    write_ledger(&ledger, 4 * MIB + 1);
    let result = scan(&engine);
    assert_eq!(result["sources"][0]["state"], "partial");
    let detail = result["sources"][0]["errors"][0].as_str().unwrap();
    assert!(detail.contains("4194305") && detail.contains("4194304"), "{detail}");
    assert_eq!(knowledge.list_project_documents("p", 0).unwrap()["documents"][0]["bytes"], 4 * MIB);
}

#[test]
fn other_documents_keep_the_two_mib_scan_limit() {
    for (location, name, include) in [
        ("nas", "delivery-tasks.json", "delivery-tasks.json"),
        ("local", "notes.json", "notes.json"),
        ("local", "delivery-tasks.json", ""),
        ("local", "docs/delivery-tasks.json", "docs"),
    ] {
        let (_dir, engine, root) = fixture_with_location(location);
        engine.knowledge().upsert_document_source(json!({
            "sourceId":"s","scope":"project","projectId":"p","location":location,
            "root":root,"roles":["checklist"],"enabled":true,
            "include":if include.is_empty() { json!([]) } else { json!([include]) }
        }), 1).unwrap();
        let path = Path::new(&root).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        write_ledger(&path, 2 * MIB + 1);
        let result = scan(&engine);
        assert_eq!(result["sources"][0]["state"], "partial", "{result}");
        let detail = result["sources"][0]["errors"][0].as_str().unwrap();
        assert!(detail.contains("2097153") && detail.contains("2097152"), "{detail}");
    }
}

#[test]
fn parent_checks_config_and_actual_staging_bytes_before_replacing_a_version() {
    let (dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    knowledge.upsert_document_source(json!({
        "sourceId":"s","scope":"project","projectId":"p","location":"local",
        "root":root,"roles":["checklist"],"enabled":true,
        "include":["delivery-tasks.json", "notes.json"]
    }), 1).unwrap();
    fs::write(Path::new(&root).join("delivery-tasks.json"), "{}").unwrap();
    assert_eq!(scan(&engine)["sources"][0]["state"], "online");
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();
    let candidate = vec![b'a'; 2 * MIB + 1];
    let hash = scanner::sha256(&candidate);
    fs::write(stage.join(&hash), &candidate).unwrap();
    let result = |path: &str, size: usize, hash: &str| {
        json!({"revision":2,"sources":[{"sourceId":"s","state":"online","files":[
            {"path":path,"sha256":hash,"bytes":size}
        ]}]})
    };
    assert!(knowledge.ingest_scan_result(result("unregistered.json", 2, &hash), &stage)
        .unwrap_err().contains("outside source configuration"));
    let error = knowledge.ingest_scan_result(result("notes.json", 2 * MIB, &hash), &stage)
        .unwrap_err();
    assert!(error.contains("2097153") && error.contains("2097152"), "{error}");
    assert!(knowledge.ingest_scan_result(result("delivery-tasks.json", 2, &hash), &stage)
        .unwrap_err().contains("length mismatch"));
    let wrong_hash = scanner::sha256(b"wrong");
    fs::write(stage.join(&wrong_hash), &candidate).unwrap();
    assert!(knowledge.ingest_scan_result(
        result("delivery-tasks.json", candidate.len(), &wrong_hash), &stage,
    ).unwrap_err().contains("hash mismatch"));
    let invalid = vec![0xff; 2 * MIB + 1];
    let invalid_hash = scanner::sha256(&invalid);
    fs::write(stage.join(&invalid_hash), &invalid).unwrap();
    assert!(knowledge.ingest_scan_result(
        result("delivery-tasks.json", invalid.len(), &invalid_hash), &stage,
    ).unwrap_err().contains("invalid UTF-8"));
    let docs = knowledge.list_project_documents("p", 0).unwrap();
    assert_eq!(docs["documents"].as_array().unwrap().len(), 1);
    assert_eq!(docs["documents"][0]["bytes"], 2);
}

#[test]
fn accepted_ledger_remains_readable_after_disabling_its_source() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    let source = json!({
        "sourceId":"s","scope":"project","projectId":"p","location":"local",
        "root":root,"roles":["checklist"],"enabled":true,"include":["delivery-tasks.json"]
    });
    knowledge.upsert_document_source(source.clone(), 1).unwrap();
    let path = Path::new(&root).join("delivery-tasks.json");
    let mut body = Vec::from("\u{feff}{\n".as_bytes());
    body.resize(4 * MIB - 2, b' ');
    body.extend(b"\n}");
    fs::write(&path, &body).unwrap();
    assert_eq!(scan(&engine)["sources"][0]["state"], "online");
    let docs = knowledge.list_project_documents("p", 0).unwrap();
    let version = docs["documents"][0]["versionId"].as_str().unwrap();
    let mut disabled = source;
    disabled["enabled"] = json!(false);
    knowledge.upsert_document_source(disabled, 2).unwrap();
    let excerpt = knowledge.read_document_version(version, 1, 1).unwrap();
    let hash = scanner::sha256(&body);
    assert_eq!(excerpt["text"], "{");
    assert_eq!(excerpt["sha256"], hash);
    fs::write(engine.data_dir().join("document-cache").join(&hash), "{}").unwrap();
    assert!(knowledge.read_document_version(version, 1, 1)
        .unwrap_err().contains("cache length mismatch"));
}

#[test]
fn expanded_ledgers_share_the_existing_per_source_scan_budget() {
    let (dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    let includes: Vec<_> = (0..17).map(|i| format!("{i}/delivery-tasks.json")).collect();
    let source = json!({
        "sourceId":"s","scope":"project","projectId":"p","location":"local",
        "root":root,"roles":["checklist"],"enabled":true,"include":includes
    });
    knowledge.upsert_document_source(source.clone(), 1).unwrap();
    for relative in &includes {
        let path = Path::new(&root).join(relative);
        fs::create_dir(path.parent().unwrap()).unwrap();
        fs::File::create(path).unwrap().set_len((4 * MIB) as u64).unwrap();
    }
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();
    let request = stage.join("request.json");
    fs::write(&request, json!({
        "jobId":"budget","revision":2,"sources":[source],"force":true
    }).to_string()).unwrap();
    scanner::run_scan_worker(&request).unwrap();
    let result: serde_json::Value =
        serde_json::from_slice(&fs::read(stage.join("result.json")).unwrap()).unwrap();
    let state = &result["sources"][0];
    assert_eq!(state["state"], "partial");
    assert_eq!(state["errors"][0], "scan byte limit");
    let scanned = state["files"].as_array().unwrap();
    assert_eq!(scanned.len(), 16);
    let mut over_budget = result.clone();
    let absent = includes.iter().find(|path| !scanned.iter().any(|file| file["path"] == **path)).unwrap();
    let mut extra = scanned[0].clone();
    extra["path"] = json!(absent);
    over_budget["sources"][0]["files"].as_array_mut().unwrap().push(extra);
    assert!(knowledge.ingest_scan_result(over_budget, &stage)
        .unwrap_err().contains("scan byte limit"));
    assert_eq!(knowledge.list_project_documents("p", 0).unwrap()["documents"], json!([]));
}

#[test]
fn official_ledger_refresh_admits_new_version_after_previous_cache_limit() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
    knowledge.upsert_document_source(json!({
        "sourceId":"s","scope":"project","projectId":"p","location":"local",
        "root":root,"roles":["checklist"],"enabled":true,"include":["delivery-tasks.json"]
    }), 1).unwrap();
    let path = Path::new(&root).join("delivery-tasks.json");
    fs::write(&path, "{}").unwrap();
    assert_eq!(scan(&engine)["sources"][0]["state"], "online");
    let previous = knowledge.list_project_documents("p", 0).unwrap();
    let previous_id = previous["documents"][0]["versionId"].as_str().unwrap();
    let filler = engine.data_dir().join("document-cache").join("quota-fixture");
    fs::File::create(&filler).unwrap().set_len((256 * MIB - 2) as u64).unwrap();
    write_ledger(&path, 2 * MIB + 1);

    let refresh = knowledge.refresh_project_sources(Some("p")).unwrap();
    assert_eq!(refresh["sources"][0]["state"], "online", "{refresh}");
    let versions = knowledge.list_project_documents("p", 0).unwrap();
    let documents = versions["documents"].as_array().unwrap();
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[0]["sha256"], scanner::sha256(&fs::read(&path).unwrap()));
    assert_eq!(knowledge.read_document_version(previous_id, 1, 1).unwrap()["text"], "{}");
    assert_eq!(fs::metadata(filler).unwrap().len(), (256 * MIB - 2) as u64);
}

#[test]
fn expanded_ledger_respects_the_cache_quota_and_keeps_previous_evidence() {
    let (_dir, engine, root) = fixture_with_location("local");
    let knowledge = engine.knowledge();
    knowledge.upsert_document_source(json!({
        "sourceId":"s","scope":"project","projectId":"p","location":"local",
        "root":root,"roles":["checklist"],"enabled":true,"include":["delivery-tasks.json"]
    }), 1).unwrap();
    let path = Path::new(&root).join("delivery-tasks.json");
    fs::write(&path, "{}").unwrap();
    assert_eq!(scan(&engine)["sources"][0]["state"], "online");
    let filler = engine.data_dir().join("document-cache").join("quota-fixture");
    fs::File::create(filler).unwrap().set_len((512 * MIB - 2) as u64).unwrap();
    write_ledger(&path, 2 * MIB + 1);
    let result = engine.knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf())
        .refresh_project_sources(Some("p")).unwrap();
    assert_eq!(result["sources"][0]["state"], "error");
    assert!(result["sources"][0]["detail"].as_str().unwrap().contains("document_cache_quota"));
    assert_eq!(result["sources"][0]["cacheQuota"], json!({
        "usedBytes":512 * MIB,
        "requiredAdditionalBytes":2 * MIB + 1,
        "limitBytes":512 * MIB,
        "reclaimedBytes":0
    }));
    let docs = knowledge.list_project_documents("p", 0).unwrap();
    let version = docs["documents"][0]["versionId"].as_str().unwrap();
    assert_eq!(knowledge.read_document_version(version, 1, 1).unwrap()["text"], "{}");
}

#[test]
fn cache_quota_checks_the_entire_batch_before_publishing_any_blobs() {
    let (dir, engine, _) = fixture();
    let cache = engine.data_dir().join("document-cache");
    fs::create_dir(&cache).unwrap();
    fs::File::create(cache.join("quota-fixture"))
        .unwrap()
        .set_len(512 * MIB as u64 - 5)
        .unwrap();
    let stage = dir.path().join("stage");
    fs::create_dir(&stage).unwrap();
    let files: Vec<_> = [("a.md", "abcd"), ("b.md", "unique")].into_iter().map(|(path, body)| {
        let hash = scanner::sha256(body.as_bytes());
        fs::write(stage.join(&hash), body).unwrap();
        json!({"path":path,"sha256":hash,"bytes":body.len()})
    }).collect();
    let result = json!({"revision":1,"sources":[{
        "sourceId":"s","state":"online","checkedAt":"2026-12-09T00:00:00Z","files":files
    }]});
    for _ in 0..2 {
        assert!(engine.knowledge().ingest_scan_result(result.clone(), &stage)
            .unwrap_err().contains("document_cache_quota"));
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    }
    assert_eq!(engine.knowledge().list_project_documents("p", 0).unwrap()["documents"], json!([]));
}

#[test]
fn cache_reclaims_a_fresh_orphan_to_admit_new_content() {
    let (_dir, engine, root) = fixture();
    let path = Path::new(&root).join("retained.md");
    fs::write(&path, "keep").unwrap();
    assert_eq!(scan(&engine)["sources"][0]["state"], "online");
    let cache = engine.data_dir().join("document-cache");
    let retained = cache.join(scanner::sha256(b"keep"));
    let orphan = cache.join(scanner::sha256(b"orphan"));
    fs::File::create(&orphan).unwrap().set_len(512 * MIB as u64 - 4).unwrap();
    fs::write(Path::new(&root).join("new.md"), "new content").unwrap();
    assert_eq!(scan(&engine)["sources"][0]["state"], "online");
    assert!(retained.is_file());
    assert!(!orphan.exists());
    assert!(cache.join(scanner::sha256(b"new content")).is_file());
}

#[test]
fn cache_counts_a_new_hash_once_even_when_two_documents_use_it() {
    let (_dir, engine, root) = fixture();
    let root = Path::new(&root);
    fs::write(root.join("a.md"), "same").unwrap();
    fs::write(root.join("b.md"), "same").unwrap();
    let cache = engine.data_dir().join("document-cache");
    fs::create_dir(&cache).unwrap();
    fs::File::create(cache.join("quota-fixture"))
        .unwrap()
        .set_len(512 * MIB as u64 - 4)
        .unwrap();
    assert_eq!(scan(&engine)["sources"][0]["state"], "online");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 2);
    assert_eq!(engine.knowledge().list_project_documents("p", 0).unwrap()["documents"].as_array().unwrap().len(), 2);
}

#[test]
fn cache_commit_failure_reclaims_only_new_unreferenced_blobs() {
    let (_dir, engine, root) = fixture();
    let root = Path::new(&root);
    fs::write(root.join("retained.md"), "keep").unwrap();
    scan(&engine);
    fs::write(root.join("shared.md"), "keep").unwrap();
    fs::write(root.join("new.md"), "uncommitted").unwrap();
    let c = rusqlite::Connection::open(engine.data_dir().join("devdock.sqlite3")).unwrap();
    c.execute_batch("CREATE TABLE failure_blob(id TEXT REFERENCES document_versions(version_id) DEFERRABLE INITIALLY DEFERRED); CREATE TRIGGER fail_version AFTER INSERT ON document_versions BEGIN INSERT INTO failure_blob VALUES('missing'); END;").unwrap();
    let result = engine.knowledge().scan_with_executable(
        &["s".into()],
        true,
        Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
        Duration::from_secs(5),
    );
    assert!(result.unwrap_err().contains("FOREIGN KEY constraint failed"));
    let cache = engine.data_dir().join("document-cache");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 1);
    assert!(cache.join(scanner::sha256(b"keep")).is_file());
    assert_eq!(engine.knowledge().list_project_documents("p", 0).unwrap()["documents"].as_array().unwrap().len(), 1);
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

#[test]
fn invalid_staged_payload_is_rejected_before_waiting_for_cache() {
    let (temp, engine, _) = fixture();
    let staging = temp.path().join("untrusted-stage");
    fs::create_dir(&staging).unwrap();
    let hash = scanner::sha256(b"correct");
    fs::write(staging.join(&hash), b"corrupt").unwrap();
    let lock = fs::File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .open(engine.data_dir().join("document-scan-cache.lock"))
        .unwrap();
    lock.lock().unwrap();
    let knowledge = engine.knowledge();
    let revision = knowledge.get_document_config().unwrap()["revision"].clone();
    let result = json!({
        "revision":revision,
        "sources":[{"sourceId":"s","state":"online","files":[{
            "path":"handover.md","bytes":7,"sha256":hash
        }]}]
    });

    let error = knowledge.ingest_scan_result(result, &staging).unwrap_err();

    assert!(error.contains("scan hash mismatch"), "{error}");
}

#[test]
fn phased_reference_refresh_saves_original_worker_result_after_cache_wait() {
    let (_temp, engine, root) = fixture();
    let source = Path::new(&root).join("handover.md");
    fs::write(&source, "# Read from NAS").unwrap();
    let lock = fs::File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .open(engine.data_dir().join("document-scan-cache.lock"))
        .unwrap();
    lock.lock().unwrap();
    let (events, waiting) = std::sync::mpsc::channel();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf())
        .with_reference_cache_wait(move |source, active| {
            let _ = events.send((source.to_owned(), active));
        });

    std::thread::scope(|scope| {
        let refresh = scope.spawn(move || {
            knowledge.execute_command(
                json!({"command":"finish_project_refresh_references","sourceIds":["s"]}),
                false,
                false,
            )
        });
        assert_eq!(
            waiting.recv_timeout(Duration::from_secs(10)).unwrap(),
            ("s".into(), true)
        );
        fs::write(&source, "# Changed after scanning").unwrap();
        drop(lock);
        assert_eq!(
            waiting.recv_timeout(Duration::from_secs(10)).unwrap(),
            ("s".into(), false)
        );

        let result = refresh.join().unwrap().unwrap();
        assert_eq!(result["sources"][0]["state"], "online", "{result}");
        let timing = &result["documentTimings"][0]["sourceTimings"][0];
        assert!(timing["cacheWaitMs"].is_u64(), "{result}");
        let knowledge = engine.knowledge();
        let documents = knowledge.list_project_documents("p", 0).unwrap();
        let version = documents["documents"][0]["versionId"].as_str().unwrap();
        assert_eq!(
            knowledge.read_document_version(version, 1, 1).unwrap()["text"],
            "# Read from NAS"
        );
    });
}
