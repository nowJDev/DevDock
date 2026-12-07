// 자동 진행 반영의 출처, 작업 상태, 레거시 전환 경계를 검증한다.
use devdock_core::service::Engine;
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

const DOCUMENT: &str = "feature-checklist.md";
const OLD: &str = "| ID | 기능 | 코드 | 수락 | 주차 |\n| --- | --- | --- | --- | --- |\n| A01 | 메뉴 | 반영 | 미수락 | W1 |\n| A02 | 탐색 | 미반영 | 미수락 | W1 |\n| A03 | 표시 | 부분 | 미수락 | W1 |\n| B04 | 구기능 | 제거·대체 | 미수락 | W1 |";
const NEW: &str = "| ID | 기능 | 코드 | 수락 | 주차 |\n| --- | --- | --- | --- | --- |\n| A01 | 메뉴 | 반영 | 수락 | W1 |\n| A02 | 탐색 | 반영 | 수락 | W1 |\n| A03 | 표시 | 부분 | 미수락 | W1 |\n| B04 | 구기능 | 제거·대체 | 미수락 | W1 |";

fn fixture() -> (tempfile::TempDir, Engine, String) {
    let dir = tempfile::tempdir().unwrap();
    let documents = dir.path().join("documents");
    fs::create_dir(&documents).unwrap();
    let engine = Engine::open(dir.path().join("data")).unwrap();
    engine
        .mutate(
            json!({"entity":"project","action":"upsert","value":{"id":"p","name":"프로젝트","root":documents}}),
            None,
        )
        .unwrap();
    engine
        .knowledge()
        .upsert_document_source(
            json!({"sourceId":"s","scope":"project","projectId":"p","location":"local","root":documents,"roles":["checklist"],"enabled":true}),
            0,
        )
        .unwrap();
    fs::write(documents.join(DOCUMENT), OLD).unwrap();
    scan(&engine);
    let original = version(&engine);
    (dir, engine, original)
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

fn version(engine: &Engine) -> String {
    engine.knowledge().list_project_documents("p", 0).unwrap()["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|doc| doc["path"] == DOCUMENT)
        .unwrap()["versionId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn basis(id: &str, original: &str) -> Value {
    json!({
        "basisId":id,"version":1,"projectId":"p","name":"기능","kind":"feature",
        "authoritativeSourceIds":["s"],"sourceVersionIds":[original],
        "tasks":[
            {"taskId":"A01","title":"메뉴","revision":1,"state":"reportedComplete"},
            {"taskId":"A02","title":"탐색","revision":1,"state":"pending"},
            {"taskId":"A03","title":"표시","revision":1,"state":"inProgress"},
            {"taskId":"B04","title":"구기능","revision":1,"state":"cancelled"}
        ]
    })
}

fn sync(engine: &Engine, sources: &[&str]) -> Value {
    engine
        .knowledge()
        .sync_project_progress(
            Some("p"),
            &sources
                .iter()
                .map(|source| source.to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap()
}

fn change(dir: &tempfile::TempDir, engine: &Engine, document: &str) {
    fs::write(dir.path().join("documents").join(DOCUMENT), document).unwrap();
    scan(engine);
}

#[test]
fn refresh_applies_confirmed_official_file_from_a_partial_source() {
    let (dir, engine, original) = fixture();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 1)
        .unwrap();
    let files = dir.path().join("documents");
    fs::write(files.join(DOCUMENT), NEW).unwrap();
    fs::write(files.join("reference.txt"), [0xff]).unwrap();

    let refresh = knowledge
        .execute_command(
            json!({
                "command":"refresh_project_sources","projectId":"p"
            }),
            false,
            false,
        )
        .unwrap();
    assert_eq!(refresh["sources"][0]["state"], "partial");
    let applied = knowledge
        .execute_command(
            json!({
                "command":"sync_project_progress","projectId":"p","successfulSourceIds":[],
                "observationId":refresh["observationId"]
            }),
            false,
            false,
        )
        .unwrap();
    assert_eq!(applied["projects"][0]["updatedTasks"], 1);
    assert_eq!(
        applied["projects"][0]["basisResults"][0]["status"],
        "updated"
    );
    let view = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(view["sourceFreshness"], "fresh");
    assert_eq!(view["counts"]["reportedComplete"], 2);
    assert_eq!(view["counts"]["verified"], 0);

    let repeated = knowledge
        .execute_command(
            json!({
                "command":"sync_project_progress","projectId":"p","successfulSourceIds":[],
                "observationId":refresh["observationId"]
            }),
            false,
            false,
        )
        .unwrap();
    assert_eq!(repeated["projects"][0]["updatedTasks"], 0);
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["revision"],
        view["revision"]
    );

    fs::remove_file(files.join(DOCUMENT)).unwrap();
    let missing = knowledge.execute_command(json!({
        "command":"refresh_project_sources","projectId":"p","sourceIds":["s"],"officialOnly":true
    }), false, false).unwrap();
    let failed = knowledge
        .execute_command(
            json!({
                "command":"sync_project_progress","projectId":"p","successfulSourceIds":[],
                "observationId":missing["observationId"]
            }),
            false,
            false,
        )
        .unwrap();
    assert_eq!(failed["projects"][0]["basisResults"][0]["status"], "failed");
    let retained = &failed["projects"][0]["basisResults"][0]["retainedVersions"][0];
    assert_eq!(retained["versionId"], view["basis"]["sourceVersionIds"][0]);
    assert_eq!(retained["path"], DOCUMENT);
    assert_eq!(
        failed["projects"][0]["basisResults"][0]["lastConfirmedAt"],
        applied["projects"][0]["basisResults"][0]["lastConfirmedAt"]
    );
    let still_visible = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(still_visible["sourceFreshness"], "stale");
    assert_eq!(still_visible["revision"], view["revision"]);
    assert_eq!(
        still_visible["basis"]["sourceVersionIds"],
        view["basis"]["sourceVersionIds"]
    );
    assert_eq!(still_visible["counts"], view["counts"]);
}

#[test]
fn legacy_sync_cannot_apply_cached_bytes_after_official_only_failure() {
    let (dir, engine, original) = fixture();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 1)
        .unwrap();
    change(&dir, &engine, NEW);
    fs::remove_file(dir.path().join("documents").join(DOCUMENT)).unwrap();

    let failed = knowledge.execute_command(json!({
        "command":"refresh_project_sources","projectId":"p","sourceIds":["s"],"officialOnly":true,"basisId":"feature"
    }), false, false).unwrap();
    assert_eq!(failed["sources"][0]["state"], "partial");
    assert_eq!(
        knowledge.source_states().unwrap()["sources"][0]["state"],
        "online"
    );
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["basis"]["sourceVersionIds"],
        json!([original])
    );
}

#[test]
fn a_missing_required_document_blocks_only_its_basis() {
    let (dir, engine, original) = fixture();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
    let files = dir.path().join("documents");
    let other_file = files.join("secondary-checklist.md");
    fs::write(&other_file, OLD.replace("A0", "C0").replace("B04", "D04")).unwrap();
    scan(&engine);
    let documents = knowledge.list_project_documents("p", 0).unwrap();
    let secondary = documents["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|doc| doc["path"] == "secondary-checklist.md")
        .unwrap()["versionId"]
        .clone();
    let mut combined = basis("combined", &original);
    let mut other_tasks = basis("unused", &original)["tasks"]
        .as_array()
        .unwrap()
        .clone();
    for (task, id) in other_tasks.iter_mut().zip(["C01", "C02", "C03", "D04"]) {
        task["taskId"] = json!(id);
    }
    combined["tasks"]
        .as_array_mut()
        .unwrap()
        .extend(other_tasks);
    combined["sourceVersionIds"] = json!([original, secondary]);
    knowledge.save_progress_basis(combined, 0).unwrap();
    knowledge
        .save_progress_basis(basis("feature", &original), 1)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "combined", 2)
        .unwrap();

    fs::write(files.join(DOCUMENT), NEW).unwrap();
    fs::remove_file(other_file).unwrap();
    let refresh = knowledge
        .execute_command(
            json!({
                "command":"refresh_project_sources","projectId":"p"
            }),
            false,
            false,
        )
        .unwrap();
    let sync = knowledge.execute_command(json!({
        "command":"sync_project_progress","projectId":"p","observationId":refresh["observationId"]
    }), false, false).unwrap();
    let statuses = sync["projects"][0]["basisResults"].as_array().unwrap();
    assert_eq!(
        statuses
            .iter()
            .find(|basis| basis["basisId"] == "combined")
            .unwrap()["status"],
        "failed"
    );
    assert_eq!(
        statuses
            .iter()
            .find(|basis| basis["basisId"] == "feature")
            .unwrap()["status"],
        "updated"
    );
    let retained = knowledge
        .get_project_progress("p", Some("combined"))
        .unwrap();
    assert_eq!(
        retained["basis"]["sourceVersionIds"],
        json!([original, secondary])
    );
    assert_eq!(retained["counts"]["reportedComplete"], 2);
    assert_eq!(
        knowledge
            .get_project_progress("p", Some("feature"))
            .unwrap()["counts"]["reportedComplete"],
        2
    );
}

#[test]
fn an_unchanged_official_retry_records_its_basis_chart_after_slow_discovery() {
    let (dir, engine, original) = fixture();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .save_progress_basis(basis("another", &original), 1)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 2)
        .unwrap();

    let refresh = knowledge.execute_command(json!({
        "command":"refresh_project_sources","projectId":"p","sourceIds":["s"],"officialOnly":true,"basisId":"feature"
    }), false, false).unwrap();
    let observation = refresh["observationId"].as_str().unwrap();
    let db = rusqlite::Connection::open(dir.path().join("data").join("devdock.sqlite3")).unwrap();
    let checked = (chrono::Utc::now() - chrono::Duration::seconds(40)).to_rfc3339();
    assert_eq!(
        db.execute(
            "UPDATE document_official_observations SET checked_at=?1 WHERE observation_id=?2",
            rusqlite::params![checked, observation],
        )
        .unwrap(),
        1
    );
    let request =
        json!({"command":"sync_project_progress","projectId":"p","observationId":observation});
    for _ in 0..2 {
        let sync = knowledge
            .execute_command(request.clone(), false, false)
            .unwrap();
        assert_eq!(sync["projects"][0]["updatedTasks"], 0);
        assert_eq!(
            sync["projects"][0]["basisResults"][0]["status"],
            "confirmed"
        );
    }
    assert_eq!(
        knowledge
            .get_project_progress("p", Some("feature"))
            .unwrap()["sourceFreshness"],
        "fresh"
    );
    let history = db
        .prepare("SELECT basis_id,reported FROM project_progress_points ORDER BY basis_id")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(history, vec![("feature".to_owned(), 1)]);
}

#[test]
fn updates_bound_status_and_history_once_without_verifying() {
    let (dir, engine, original) = fixture();
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 1)
        .unwrap();
    change(&dir, &engine, NEW);
    let latest = version(&engine);
    let manual = knowledge.source_states().unwrap();
    knowledge
        .scan_with_executable(
            &[],
            false,
            Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
            Duration::from_secs(5),
        )
        .unwrap();
    let background = knowledge.source_states().unwrap();
    assert_eq!(
        background["sources"][0]["lastHashAt"],
        manual["sources"][0]["lastHashAt"]
    );
    assert_ne!(
        background["sources"][0]["lastSuccessAt"],
        manual["sources"][0]["lastSuccessAt"]
    );

    let result = sync(&engine, &["s"]);
    assert_eq!(
        result["projects"][0],
        json!({"projectId":"p","updatedTasks":1,"appliedDocuments":1})
    );
    assert!(result.get("historyError").is_none(), "{result}");
    let view = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([latest]));
    assert_eq!(view["basis"]["version"], 1);
    assert_eq!(view["basis"]["tasks"][1]["sourceSpan"]["versionId"], latest);
    assert_eq!(view["counts"]["reportedComplete"], 2);
    assert_eq!(view["counts"]["verified"], 0);
    assert_eq!(view["sourceFreshness"], "fresh");
    assert!(knowledge.read_document_version(&original, 1, 6).is_ok());

    let today = chrono::Local::now().date_naive().to_string();
    let history = knowledge
        .get_project_history("p", "feature", &today, &today)
        .unwrap();
    assert_eq!(history["points"][0]["counts"]["reportedComplete"], 2);
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["revision"],
        view["revision"]
    );

    change(&dir, &engine, OLD);
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["counts"]["reportedComplete"],
        2
    );
}

#[test]
fn syncs_official_weekly_completion_notes_without_renaming_approved_tasks() {
    for (path, applied) in [
        ("VTS_PC_VR_통합_뷰어_진행_체크리스트.md", true),
        ("review-checklist.md", false),
    ] {
        let (dir, engine, _) = fixture();
        let knowledge = engine.knowledge();
        let file = dir.path().join("documents").join(path);
        fs::write(
            &file,
            "## W4.\n- [ ] W4-01. 패널을 검증한다.\n- [ ] W4-02. 최신 값을 확인한다.\n",
        )
        .unwrap();
        scan(&engine);
        let original = knowledge.list_project_documents("p", 0).unwrap()["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|document| document["path"] == path)
            .unwrap()["versionId"]
            .clone();
        knowledge.save_progress_basis(json!({
            "basisId":"weekly", "version":1, "projectId":"p", "name":"주차별 개발", "kind":"development",
            "authoritativeSourceIds":["s"], "sourceVersionIds":[original],
            "tasks":[
                {"taskId":"W4-01", "title":"패널 검증", "revision":1, "state":"pending"},
                {"taskId":"W4-02", "title":"최신 값 확인", "revision":1, "state":"pending"}
            ]
        }), 0).unwrap();
        knowledge
            .activate_managed_progress("p", "weekly", 1)
            .unwrap();

        fs::write(&file, "## W4.\n- [x] W4-01. 실제 입력과 자동 시험으로 패널 동작을 확인했다.\n- [x] W4-02. 최신 값을 확인한다.\n").unwrap();
        scan(&engine);
        let completed = if applied { 2 } else { 0 };
        assert_eq!(
            sync(&engine, &["s"])["projects"][0]["updatedTasks"],
            completed
        );
        let view = knowledge.get_project_progress("p", None).unwrap();
        assert_eq!(view["counts"]["reportedComplete"], completed);
        assert_eq!(view["counts"]["verified"], 0);
        assert_eq!(view["basis"]["tasks"][0]["title"], "패널 검증");
        assert_eq!(view["basis"]["sourceVersionIds"][0] != original, applied);
    }
}

#[test]
fn does_not_apply_unscanned_or_manually_conflicting_basis() {
    let (dir, engine, original) = fixture();
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 1)
        .unwrap();
    change(&dir, &engine, NEW);
    assert_eq!(sync(&engine, &["other"])["projects"][0]["updatedTasks"], 0);

    knowledge
        .update_progress_task(
            "p",
            "feature",
            1,
            "A02",
            json!({"state":"blocked","expectedTaskRevision":1}),
            2,
        )
        .unwrap();
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    let view = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(view["counts"]["blocked"], 1);
    assert_eq!(view["basis"]["sourceVersionIds"], json!([original]));
}

fn legacy_snapshot(engine: &Engine) {
    for (id, title, state) in [
        ("p:A01", "메뉴", "reportedComplete"),
        ("p:A02", "탐색", "pending"),
        ("p:A03", "표시", "inProgress"),
    ] {
        engine
            .mutate(
                json!({"entity":"task","action":"upsert","value":{
                    "id":id,"projectId":"p","title":title,"state":state,"revision":"r1"
                }}),
                None,
            )
            .unwrap();
    }
}

#[test]
fn switches_only_a_unique_compatible_legacy_basis_when_status_changes() {
    let (dir, engine, original) = fixture();
    legacy_snapshot(&engine);
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert!(!knowledge.is_managed_project("p").unwrap());

    change(&dir, &engine, NEW);
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 1);
    let project = &engine.snapshot().unwrap()["projects"][0];
    assert_eq!(project["progressMode"], "managed");
    assert_eq!(project["progressBasisId"], "feature");
    assert_eq!(project["reportedComplete"], 2);
    assert_eq!(project["total"], 3);
}

#[test]
fn retains_legacy_mode_if_matching_basis_is_ambiguous_or_structure_changes() {
    let (dir, engine, original) = fixture();
    legacy_snapshot(&engine);
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(basis("first", &original), 0)
        .unwrap();
    let altered = format!("{NEW}\n| C99 | 새 기능 | 부분 | 미수락 | W1 |");
    change(&dir, &engine, &altered);
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert!(!knowledge.is_managed_project("p").unwrap());

    knowledge
        .save_progress_basis(basis("second", &original), 1)
        .unwrap();
    change(&dir, &engine, NEW);
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert!(!knowledge.is_managed_project("p").unwrap());
}

#[test]
fn preserves_explicit_document_acknowledgment() {
    let (dir, engine, original) = fixture();
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 1)
        .unwrap();
    change(&dir, &engine, NEW);
    knowledge
        .acknowledge_refresh_documents("p", &[version(&engine)], 2)
        .unwrap();

    let pending = knowledge.project_refresh_changes(&["p".into()]).unwrap();
    assert!(pending["projects"][0]["documents"].as_array().unwrap().is_empty());
    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["basis"]["sourceVersionIds"],
        json!([original])
    );
}

#[test]
fn preserves_explicit_task_rejection() {
    let (dir, engine, original) = fixture();
    let knowledge = engine.knowledge();
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 1)
        .unwrap();
    change(&dir, &engine, NEW);
    let job = knowledge
        .create_analysis_job(json!({
            "projectId":"p","basisId":"feature","inputVersionIds":[version(&engine)],
        }))
        .unwrap();
    let id = job["jobId"].as_str().unwrap();
    let preview = knowledge.parse_analysis_job(id).unwrap();
    let candidate = preview["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| {
            candidate["kind"] == "currentTaskUpdate"
                && candidate["proposedChanges"]["taskId"] == "A02"
        })
        .unwrap();
    knowledge
        .review_import_candidate(
            id,
            candidate["candidateId"].as_str().unwrap(),
            "rejected",
            None,
            "문서 상태를 적용하지 않음",
            2,
        )
        .unwrap();

    assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["basis"]["sourceVersionIds"],
        json!([original])
    );
}

#[test]
fn preserves_a_manual_title_or_state_even_when_other_source_rows_changed() {
    for (task_id, manual) in [
        (
            "A02",
            json!({"title":"팀에서 관리하는 탭 이동","expectedTaskRevision":1}),
        ),
        ("A03", json!({"state":"blocked","expectedTaskRevision":1})),
    ] {
        let (dir, engine, original) = fixture();
        let knowledge = engine.knowledge();
        knowledge
            .save_progress_basis(basis("feature", &original), 0)
            .unwrap();
        knowledge
            .activate_managed_progress("p", "feature", 1)
            .unwrap();
        knowledge
            .update_progress_task("p", "feature", 1, task_id, manual, 2)
            .unwrap();
        change(&dir, &engine, NEW);

        assert_eq!(sync(&engine, &["s"])["projects"][0]["updatedTasks"], 0);
        let view = knowledge.get_project_progress("p", None).unwrap();
        assert_eq!(view["basis"]["sourceVersionIds"], json!([original]));
        assert_eq!(view["revision"], 3);
    }
}

#[test]
fn refresh_reads_feature_tables_with_a_verification_column() {
    let (dir, engine, original) = fixture();
    let knowledge = engine.knowledge();
    knowledge.save_progress_basis(basis("feature", &original), 0).unwrap();
    knowledge.activate_managed_progress("p", "feature", 1).unwrap();
    let revised = "| ID | 기능 | 코드 | 수락 | 검증 | 주차 |\n\
        | --- | --- | --- | --- | --- | --- |\n\
        | A01 | 메뉴 | 반영 | 수락 | 완료 | W1 |\n\
        | A02 | 탐색 | 반영 | 수락 | 완료 | W1 |\n\
        | A03 | 표시 | 부분 | 미수락 | 완료 | W1 |\n\
        | B04 | 구기능 | 제거·대체 | 미수락 | 대기 | W1 |";
    change(&dir, &engine, revised);

    let result = sync(&engine, &["s"]);
    assert_eq!(result["projects"][0]["updatedTasks"], 1);
    let view = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([version(&engine)]));
    assert_eq!(view["counts"]["reportedComplete"], 2);
    assert_eq!(view["counts"]["verified"], 0);
}

#[test]
fn refresh_rebinds_equivalent_feature_tables_with_manual_progress() {
    let (dir, engine, original) = fixture();
    let knowledge = engine.knowledge();
    knowledge.save_progress_basis(basis("feature", &original), 0).unwrap();
    knowledge.activate_managed_progress("p", "feature", 1).unwrap();
    knowledge
        .update_progress_task(
            "p", "feature", 1, "A03",
            json!({"state":"reportedComplete","expectedTaskRevision":1}), 2,
        )
        .unwrap();
    let before = knowledge.get_project_progress("p", None).unwrap();
    change(&dir, &engine, &format!("{OLD}\n\n## 검증 메모\n로컬 검증 결과를 추가했다."));

    let result = sync(&engine, &["s"]);
    assert_eq!(result["projects"][0]["appliedDocuments"], 1);
    assert_eq!(result["projects"][0]["updatedTasks"], 0);
    let after = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(after["basis"]["sourceVersionIds"], json!([version(&engine)]));
    assert_eq!(after["basis"]["tasks"], before["basis"]["tasks"]);
    assert_eq!(after["counts"], before["counts"]);
    assert_eq!(after["sourceFreshness"], "fresh");
}

#[test]
fn refresh_rebinds_a_source_change_already_applied_with_other_manual_progress() {
    let (dir, engine, original) = fixture();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
    knowledge
        .save_progress_basis(basis("feature", &original), 0)
        .unwrap();
    knowledge
        .activate_managed_progress("p", "feature", 1)
        .unwrap();
    for (id, revision) in [("A02", 2), ("A03", 3)] {
        knowledge
            .update_progress_task(
                "p",
                "feature",
                1,
                id,
                json!({"state":"reportedComplete","expectedTaskRevision":1}),
                revision,
            )
            .unwrap();
    }
    let before = knowledge.get_project_progress("p", None).unwrap();
    fs::write(dir.path().join("documents").join(DOCUMENT), NEW).unwrap();
    let refresh = knowledge.refresh_project_sources(Some("p")).unwrap();
    let request = json!({"command":"sync_project_progress","projectId":"p",
                        "observationId":refresh["observationId"]});
    let result = knowledge
        .execute_command(request.clone(), false, false)
        .unwrap();

    assert_eq!(
        result["projects"][0]["basisResults"][0]["status"],
        "updated"
    );
    assert_eq!(result["projects"][0]["appliedDocuments"], 1);
    assert_eq!(result["projects"][0]["updatedTasks"], 0);
    let after = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(
        after["basis"]["sourceVersionIds"],
        json!([version(&engine)])
    );
    assert_eq!(after["basis"]["tasks"], before["basis"]["tasks"]);
    assert_eq!(after["counts"], before["counts"]);
    assert_eq!(after["sourceFreshness"], "fresh");

    let repeated = knowledge.execute_command(request, false, false).unwrap();
    assert_eq!(
        repeated["projects"][0]["basisResults"][0]["status"],
        "confirmed"
    );
    assert_eq!(repeated["projects"][0]["appliedDocuments"], 0);
    assert_eq!(
        knowledge.get_project_progress("p", None).unwrap()["revision"],
        after["revision"]
    );
}

#[test]
fn refresh_rebinds_acceptance_without_changing_cancelled_rows_absent_from_its_source() {
    let (dir, engine, _) = fixture();
    let knowledge = engine
        .knowledge()
        .with_worker_executable(Path::new(env!("CARGO_BIN_EXE_devdock-cli")).to_path_buf());
    let acceptance = "## 현장 수락\n- [ ] UAT-01 장비 확인\n";
    change(&dir, &engine, acceptance);
    let original = version(&engine);
    knowledge
        .save_progress_basis(
            json!({
                "basisId":"uat","version":1,"projectId":"p","name":"실기","kind":"acceptance",
                "authoritativeSourceIds":["s"],"sourceVersionIds":[original],
                "tasks":[{"taskId":"UAT-01","title":"장비 확인","revision":1,"state":"pending"},
                         {"taskId":"UAT-02","title":"제외된 확인","revision":2,"state":"cancelled"}]
            }),
            0,
        )
        .unwrap();
    knowledge.activate_managed_progress("p", "uat", 1).unwrap();
    let before = knowledge.get_project_progress("p", None).unwrap();
    fs::write(
        dir.path().join("documents").join(DOCUMENT),
        format!("{acceptance}\n## 개발\n- [x] D25 실기 검증\n"),
    )
    .unwrap();
    let refresh = knowledge.refresh_project_sources(Some("p")).unwrap();
    let result = knowledge
        .execute_command(
            json!({"command":"sync_project_progress","projectId":"p",
                   "observationId":refresh["observationId"]}),
            false,
            false,
        )
        .unwrap();
    assert_eq!(result["projects"][0]["basisResults"][0]["status"], "updated");
    assert_eq!(result["projects"][0]["updatedTasks"], 0);
    assert_eq!(result["projects"][0]["appliedDocuments"], 1);
    let latest = version(&engine);
    assert_ne!(latest, original);
    let view = knowledge.get_project_progress("p", None).unwrap();
    assert_eq!(view["basis"]["sourceVersionIds"], json!([latest]));
    assert_eq!(view["basis"]["tasks"], before["basis"]["tasks"]);
    assert_eq!(view["counts"], before["counts"]);
    assert_eq!(view["sourceFreshness"], "fresh");
}

#[test]
fn refresh_keeps_review_for_missing_active_or_reintroduced_cancelled_acceptance_rows() {
    for revised in [
        "## 현장 수락\n- [ ] UAT-02 출시 점검\n",
        "## 현장 수락\n- [ ] UAT-01 장비 확인\n- [ ] UAT-02 출시 점검\n- [ ] UAT-03 제외된 확인\n",
    ] {
        let (dir, engine, _) = fixture();
        let knowledge = engine.knowledge();
        change(&dir, &engine, "## 현장 수락\n- [ ] UAT-01 장비 확인\n- [ ] UAT-02 출시 점검\n");
        let original = version(&engine);
        knowledge
            .save_progress_basis(
                json!({
                    "basisId":"uat","version":1,"projectId":"p","name":"실기","kind":"acceptance",
                    "authoritativeSourceIds":["s"],"sourceVersionIds":[original],
                    "tasks":[{"taskId":"UAT-01","title":"장비 확인","revision":1,"state":"pending"},
                             {"taskId":"UAT-02","title":"출시 점검","revision":1,"state":"pending"},
                             {"taskId":"UAT-03","title":"제외된 확인","revision":2,"state":"cancelled"}]
                }),
                0,
            )
            .unwrap();
        knowledge.activate_managed_progress("p", "uat", 1).unwrap();
        change(&dir, &engine, revised);
        let result = sync(&engine, &["s"]);
        assert_eq!(result["projects"][0]["appliedDocuments"], 0);
        assert_eq!(
            knowledge.get_project_progress("p", None).unwrap()["basis"]["sourceVersionIds"],
            json!([original])
        );
    }
}
