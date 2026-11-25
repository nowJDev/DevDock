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
