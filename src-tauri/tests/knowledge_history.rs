// 과거 반영의 원자성·중복 방지·현재 상태 분리와 의존성 있는 취소를 검증한다.
use devdock_core::service::Engine;
use serde_json::{json, Value};
fn fixture() -> (tempfile::TempDir, Engine, String) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("docs");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(
        root.join("a.md"),
        "# 기록\n작성일: 2026-01-17\n업무일: 2026-01-13\n## 결과\n- 메뉴 구현",
    )
    .unwrap();
    let e = Engine::open(d.path().join("data")).unwrap();
    e.mutate(
        json!({"entity":"project","action":"upsert","value":{"id":"p","name":"P","root":root}}),
        None,
    )
    .unwrap();
    let k = e.knowledge();
    k.upsert_document_source(json!({"sourceId":"s","scope":"project","projectId":"p","location":"local","root":root,"roles":["handover"],"enabled":true}),0).unwrap();
    k.scan_with_executable(
        &[],
        true,
        std::path::Path::new(env!("CARGO_BIN_EXE_devdock-cli")),
        std::time::Duration::from_secs(5),
    )
    .unwrap();
    k.save_progress_basis(json!({"basisId":"dev","version":1,"projectId":"p","name":"개발","kind":"development","tasks":[{"taskId":"T1","title":"메뉴","revision":1,"state":"inProgress"}]}),0).unwrap();
    let v = k.list_project_documents("p", 0).unwrap()["documents"][0]["versionId"]
        .as_str()
        .unwrap()
        .to_owned();
    (d, e, v)
}
fn candidate(e: &Engine, version: &str, kind: &str, changes: Value) -> (String, String) {
    let k = e.knowledge();
    let job = k
        .create_analysis_job(json!({"projectId":"p","basisId":"dev","inputVersionIds":[version]}))
        .unwrap();
    let id = job["jobId"].as_str().unwrap();
    let claim = k.claim_analysis_job(id, "test").unwrap();
    let doc = k.read_document_version(version, 1, 200).unwrap();
    let preview=k.submit_analysis_result(id,claim["leaseToken"].as_str().unwrap(),json!({"candidates":[{"kind":kind,"workDate":"2026-01-13","authoredDate":"2026-01-17","effectiveDate":"2026-01-13","sourceSpans":[{"versionId":version,"sha256":doc["sha256"],"locator":{"lines":{"start":1,"end":5}}}],"proposedChanges":changes}]})).unwrap();
    let cid = preview["candidates"][0]["candidateId"].as_str().unwrap();
    k.review_import_candidate(
        id,
        cid,
        "accepted",
        None,
        "원문 확인",
        job["expectedProjectRevision"].as_i64().unwrap(),
    )
    .unwrap();
    (id.to_owned(), cid.to_owned())
}
fn apply(e: &Engine, job: &str, cid: &str, key: &str, mode: &str) -> Value {
    let rev = e.knowledge().get_project_progress("p", None).unwrap()["revision"]
        .as_i64()
        .unwrap();
    e.knowledge().apply_import(json!({"jobId":job,"candidateIds":[cid],"idempotencyKey":key,"mode":mode,"expectedProjectRevision":rev})).unwrap()
}

#[test]
fn daily_points_choose_one_record_and_split_changed_scopes() {
    let (_dir, e, version_id) = fixture();
    let k = e.knowledge();
    let (job, candidate) = candidate(
        &e,
        &version_id,
        "historicalSnapshot",
        json!({"coverage":"complete","basisVersion":1,"tasks":[{"taskId":"T1","revision":1,"state":"reportedComplete"}]}),
    );
    k.apply_import(json!({"jobId":job,"candidateIds":[candidate],"idempotencyKey":"correct","mode":"history","expectedProjectRevision":1,"correction":true})).unwrap();
    for (version, title) in [(2, "메뉴"), (3, "설정")] {
        k.save_progress_basis(
            json!({"basisId":"dev","version":version,"projectId":"p","name":"개발","kind":"development",
                "tasks":[{"taskId":"T1","title":title,"revision":1,"state":"pending"}]}),
            version,
        ).unwrap();
    }

    let db = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    db.execute("UPDATE project_progress_points SET payload=json_remove(payload,'$.scopeFingerprint') WHERE origin='correction'",[]).unwrap();
    for (date, version, origin, hour, verified) in [
        ("2026-01-10", 1, "observed", "10", 0),
        ("2026-01-11", 1, "observed", "10", 0),
        ("2026-01-11", 2, "observed", "11", 1),
        ("2026-01-12", 2, "observed", "11", 1),
        ("2026-01-13", 2, "observed", "10", 0),
        ("2026-01-14", 2, "observed", "11", 0),
        ("2026-01-14", 3, "observed", "10", 1),
    ] {
        let point = json!({"date":date,"basisVersion":version,"counts":{"total":1,"verified":verified,
            "reportedComplete":0,"inProgress":0,"blocked":0},"origin":origin,"coverage":"complete",
            "sourceSpans":[],"capturedAt":format!("{date}T{hour}:00:00Z")});
        db.execute(
            "INSERT INTO project_progress_points VALUES(?1,'p','dev',?2,?3,1,?4,0,?5,NULL,?6)",
            rusqlite::params![
                format!("{date}-{version}"),
                version,
                date,
                verified,
                origin,
                point.to_string()
            ],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO import_batches VALUES('undone','p','undone',0,'{}')",
        [],
    )
    .unwrap();
    for (date, coverage, verified, batch) in [
        ("2026-01-10", "complete", 1, Some("undone")),
        ("2026-01-11", "partial", 1, None),
        ("2026-01-12", "complete", 2, None),
    ] {
        let point = json!({"date":date,"basisVersion":3,"counts":{"total":1,"verified":verified,
            "reportedComplete":0,"inProgress":0,"blocked":0},"origin":"observed","coverage":coverage,
            "capturedAt":format!("{date}T12:00:00Z")});
        db.execute(
            "INSERT INTO project_progress_points VALUES(?1,'p','dev',3,?2,1,?3,0,'observed',?4,?5)",
            rusqlite::params![
                format!("invalid-{date}"),
                date,
                verified,
                batch,
                point.to_string()
            ],
        )
        .unwrap();
    }

    let history = k
        .get_project_history("p", "dev", "2026-01-01", "2026-01-31")
        .unwrap();
    let points = history["dailyPoints"].as_array().unwrap();
    assert_eq!(history["points"].as_array().unwrap().len(), 10);
    assert_eq!(points.len(), 5);
    assert_eq!(points[0]["basisVersion"], 1);
    assert_eq!(points[1]["basisVersion"], 2);
    assert_eq!(points[2]["basisVersion"], 2);
    assert_eq!(points[3]["origin"], "correction");
    assert_eq!(points[4]["basisVersion"], 3);
    assert_eq!(points[0]["segmentId"], points[3]["segmentId"]);
    assert_ne!(points[3]["segmentId"], points[4]["segmentId"]);
    assert_eq!(points[4]["boundary"], "scopeChanged");
}

#[test]
fn legacy_daily_points_preserve_provenance_and_split_tracking_basis_and_total() {
    let (_dir, e, _version) = fixture();
    let db = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    for (date, total, tracking_basis) in [
        ("2026-01-10", 8, "tasks"),
        ("2026-01-11", 8, "tasks"),
        ("2026-01-12", 8, "checklist"),
        ("2026-01-13", 9, "checklist"),
    ] {
        let source_capture = format!("{date}T09:00:00+09:00");
        db.execute("INSERT INTO daily_progress(project_id,date,at,total,verified,reported,tracking_basis,source_captured_at)
            VALUES('p',?1,?1 || 'T10:00:00+09:00',?2,0,1,?3,?4)",
            rusqlite::params![date,total,tracking_basis,source_capture]).unwrap();
    }
    db.execute(
        "INSERT INTO progress(project_id,collected_date,at,total,verified,reported)
        VALUES('p','2026-01-10','2026-01-10T10:00:00+09:00',8,0,1),
              ('p','2026-01-10','2026-01-10T08:00:00+09:00',8,0,0),
              ('p','2026-01-10','2026-01-10T07:00:00+09:00',8,0,9)",
        [],
    )
    .unwrap();

    let history = e
        .knowledge()
        .get_project_history("p", "legacy", "2026-01-01", "2026-01-31")
        .unwrap();
    let points = history["dailyPoints"].as_array().unwrap();
    let same_day = history["comparisons"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|point| point["date"] == "2026-01-10")
        .collect::<Vec<_>>();
    assert_eq!(same_day.len(), 2);
    assert_eq!(same_day[0]["counts"]["reportedComplete"], 0);
    assert_eq!(same_day[1]["trackingBasis"], "tasks");
    assert_eq!(history["points"][0]["counts"]["reportedComplete"], 1);
    assert_eq!(points[0]["trackingBasis"], "tasks");
    assert_eq!(points[0]["sourceCapturedAt"], "2026-01-10T09:00:00+09:00");
    assert_eq!(points[0]["segmentId"], points[1]["segmentId"]);
    assert_ne!(points[1]["segmentId"], points[2]["segmentId"]);
    assert_eq!(points[2]["boundary"], "scopeChanged");
    assert_ne!(points[2]["segmentId"], points[3]["segmentId"]);
    assert_eq!(points[3]["boundary"], "scopeChanged");
}

#[test]
fn daily_points_mark_old_scope_unverified_after_a_structural_edit() {
    let (_dir, e, _version) = fixture();
    let k = e.knowledge();
    k.update_progress_task(
        "p",
        "dev",
        1,
        "T1",
        json!({"title":"설정","expectedTaskRevision":1}),
        1,
    )
    .unwrap();
    k.save_progress_basis(
        json!({"basisId":"dev","version":2,"projectId":"p","name":"개발","kind":"development",
        "tasks":[{"taskId":"T1","title":"메뉴","revision":1,"state":"pending"}]}),
        2,
    )
    .unwrap();
    let db = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    for (date, version) in [("2026-01-12", 1), ("2026-01-13", 2)] {
        let point = json!({"date":date,"basisVersion":version,"counts":{"total":1,"verified":0,
            "reportedComplete":0,"inProgress":0,"blocked":0},"origin":"observed","coverage":"complete",
            "capturedAt":format!("{date}T10:00:00Z")});
        db.execute("INSERT INTO project_progress_points VALUES(?1,'p','dev',?2,?1,1,0,0,'observed',NULL,?3)",
            rusqlite::params![date,version,point.to_string()]).unwrap();
    }
    let history = k
        .get_project_history("p", "dev", "2026-01-01", "2026-01-31")
        .unwrap();
    assert_ne!(
        history["dailyPoints"][0]["segmentId"],
        history["dailyPoints"][1]["segmentId"]
    );
    assert_eq!(history["dailyPoints"][1]["boundary"], "scopeUnknown");
}
#[test]
fn daily_points_split_when_a_leaf_moves_with_its_parent() {
    let (_dir, e, _version) = fixture();
    let k = e.knowledge();
    for (version, root) in [(2, "A"), (3, "X")] {
        k.save_progress_basis(json!({"basisId":"dev","version":version,"projectId":"p","name":"개발","kind":"development",
            "tasks":[
                {"taskId":root,"title":"그룹","revision":1,"state":"pending"},
                {"taskId":"B","title":"메뉴 그룹","parentId":root,"revision":1,"state":"pending"},
                {"taskId":"T1","title":"메뉴","parentId":"B","revision":1,"state":"pending"}
            ]}), version - 1).unwrap();
    }
    let db = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    for (date, version) in [("2026-01-12", 2), ("2026-01-13", 3)] {
        let point = json!({"date":date,"basisVersion":version,"counts":{"total":1,"verified":0,
            "reportedComplete":0,"inProgress":0,"blocked":0},"origin":"observed","coverage":"complete",
            "capturedAt":format!("{date}T10:00:00Z")});
        db.execute("INSERT INTO project_progress_points VALUES(?1,'p','dev',?2,?1,1,0,0,'observed',NULL,?3)",
            rusqlite::params![date,version,point.to_string()]).unwrap();
    }
    let history = k
        .get_project_history("p", "dev", "2026-01-01", "2026-01-31")
        .unwrap();
    assert_eq!(history["dailyPoints"][1]["boundary"], "scopeChanged");
}

#[test]
fn historical_import_does_not_change_current_task_and_date_is_not_shifted() {
    let (_d, e, v) = fixture();
    let (job, c) = candidate(
        &e,
        &v,
        "workEntry",
        json!({"text":"메뉴 구현","coverage":"partial"}),
    );
    apply(&e, &job, &c, "one", "history");
    assert_eq!(
        e.knowledge()
            .get_project_progress("p", Some("dev"))
            .unwrap()["counts"]["inProgress"],
        1
    );
    let h = e
        .knowledge()
        .get_project_history("p", "dev", "2026-01-01", "2026-01-31")
        .unwrap();
    assert!(h["points"].as_array().unwrap().is_empty());
    assert_eq!(h["workEntries"][0]["workDate"], "2026-01-13");
}
#[test]
fn duplicate_apply_is_idempotent() {
    let (_d, e, v) = fixture();
    let (job, c) = candidate(&e, &v, "workEntry", json!({"text":"완료"}));
    let a = apply(&e, &job, &c, "same", "history");
    let b = apply(&e, &job, &c, "same", "history");
    assert_eq!(a["batchId"], b["batchId"]);
}
#[test]
fn undo_keeps_later_manual_change() {
    let (_d, e, v) = fixture();
    let (job, c) = candidate(
        &e,
        &v,
        "currentTaskUpdate",
        json!({"taskId":"T1","state":"reportedComplete","expectedTaskRevision":1}),
    );
    let a = apply(&e, &job, &c, "change", "current");
    e.knowledge()
        .update_progress_task(
            "p",
            "dev",
            1,
            "T1",
            json!({"state":"blocked","expectedTaskRevision":1}),
            2,
        )
        .unwrap();
    e.knowledge()
        .undo_import(a["batchId"].as_str().unwrap(), 3)
        .unwrap();
    assert_eq!(
        e.knowledge()
            .get_project_progress("p", Some("dev"))
            .unwrap()["counts"]["blocked"],
        1
    );
}
#[test]
fn undo_dependency_is_rejected() {
    let (_d, e, v) = fixture();
    let (job, c) = candidate(
        &e,
        &v,
        "basisDefinition",
        json!({"basisId":"new","version":1,"name":"신규","kind":"acceptance","tasks":[{"taskId":"U1","title":"실기기","revision":1,"state":"pending"}]}),
    );
    let a = apply(&e, &job, &c, "basis", "basis");
    e.knowledge()
        .update_progress_task(
            "p",
            "new",
            1,
            "U1",
            json!({"state":"blocked","expectedTaskRevision":1}),
            2,
        )
        .unwrap();
    assert!(e
        .knowledge()
        .undo_import(a["batchId"].as_str().unwrap(), 3)
        .unwrap_err()
        .contains("undo_dependency_conflict"));
}
#[test]
fn incomplete_snapshot_is_rejected_and_range_is_bounded() {
    let (_d, e, v) = fixture();
    let (job, c) = candidate(
        &e,
        &v,
        "historicalSnapshot",
        json!({"coverage":"partial","basisVersion":1,"counts":{"total":1,"verified":0,"reportedComplete":1}}),
    );
    let k = e.knowledge();
    assert!(k.apply_import(json!({"jobId":job,"candidateIds":[c],"idempotencyKey":"partial","mode":"history","expectedProjectRevision":1})).is_err());
    assert!(k
        .get_project_history("p", "dev", "2025-01-01", "2026-01-02")
        .is_err());
}
#[test]
fn import_failure_rolls_back_all_rows() {
    let (_d, e, v) = fixture();
    let (job, c) = candidate(&e, &v, "workEntry", json!({"text":"완료"}));
    let db = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_import BEFORE INSERT ON project_work_entries BEGIN SELECT RAISE(ABORT,'disk failure fixture'); END;").unwrap();
    assert!(e.knowledge().apply_import(json!({"jobId":job,"candidateIds":[c],"idempotencyKey":"failed","expectedProjectRevision":1})).is_err());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM import_batches", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        e.knowledge().get_project_progress("p", None).unwrap()["revision"],
        1
    );
}

#[test]
fn complete_snapshot_survives_retention_and_observed_is_default() {
    let (_d, e, v) = fixture();
    let (job, c) = candidate(
        &e,
        &v,
        "historicalSnapshot",
        json!({"coverage":"complete","basisVersion":1,"tasks":[{"taskId":"T1","revision":1,"state":"reportedComplete"}]}),
    );
    apply(&e, &job, &c, "snapshot", "history");
    e.maintain_history("2026-11-18T12:00:00+09:00").unwrap();
    let k = e.knowledge();
    let h = k
        .get_project_history("p", "dev", "2026-01-01", "2026-01-31")
        .unwrap();
    assert_eq!(h["points"][0]["origin"], "reconstructed");
    assert!(h["points"][0]["scopeFingerprint"].as_str().is_some());
    let db = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    let point = json!({"date":"2026-01-13","basisVersion":1,"counts":{"total":1,"verified":0,"reportedComplete":0,"inProgress":1,"blocked":0},"origin":"observed","coverage":"complete","sourceSpans":[],"capturedAt":"2026-01-13T10:00:00Z"});
    db.execute("INSERT INTO project_progress_points VALUES('observed','p','dev',1,'2026-01-13',1,0,0,'observed',NULL,?1)",[point.to_string()]).unwrap();
    let h = k
        .get_project_history("p", "dev", "2026-01-01", "2026-01-31")
        .unwrap();
    assert_eq!(h["points"][0]["origin"], "observed");
    assert_eq!(h["comparisons"].as_array().unwrap().len(), 2);
}
#[test]
fn explicit_legacy_archive_survives_old_observation_cleanup() {
    let (_d, e, _v) = fixture();
    let db = rusqlite::Connection::open(e.data_dir().join("devdock.sqlite3")).unwrap();
    db.execute("INSERT INTO daily_progress(project_id,date,at,total,verified,reported) VALUES('p','2026-01-01','2026-01-01T01:00:00Z',8,0,6)",[]).unwrap();
    let k = e.knowledge();
    let preview = k
        .preview_legacy_archive("p", "2026-01-01", "2026-01-31")
        .unwrap();
    k.archive_legacy_history(
        "p",
        "2026-01-01",
        "2026-01-31",
        1,
        preview["previewHash"].as_str().unwrap(),
    )
    .unwrap();
    db.execute(
        "UPDATE project_progress_points SET payload=json_set(payload,'$.counts.inProgress',0) WHERE basis_id='legacy:p'",
        [],
    ).unwrap();
    e.maintain_history("2026-11-18T12:00:00+09:00").unwrap();
    let h = k
        .get_project_history("p", "legacy:p", "2026-01-01", "2026-01-31")
        .unwrap();
    assert_eq!(h["points"][0]["counts"]["reportedComplete"], 6);
    assert_eq!(h["points"][0]["coverage"], "legacyUnknown");
    assert!(h["points"][0]["counts"]["inProgress"].is_null());
}

#[test]
fn same_analysis_can_apply_history_then_basis() {
    let (_dir, e, version) = fixture();
    let k = e.knowledge();
    let job = k
        .create_analysis_job(json!({"projectId":"p","inputVersionIds":[version]}))
        .unwrap();
    let id = job["jobId"].as_str().unwrap();
    let token = k.claim_analysis_job(id, "test").unwrap();
    let doc = k.read_document_version(&version, 1, 30).unwrap();
    let span =
        json!({"versionId":version,"sha256":doc["sha256"],"locator":{"lines":{"start":1,"end":5}}});
    let result=k.submit_analysis_result(id,token["leaseToken"].as_str().unwrap(),json!({"candidates":[
        {"kind":"workEntry","workDate":"2026-01-13","sourceSpans":[span],"proposedChanges":{"text":"업무 기록"}},
        {"kind":"basisDefinition","sourceSpans":[span],"proposedChanges":{"basisId":"new","version":1,"name":"검증 기준","kind":"acceptance","tasks":[{"taskId":"U1","title":"실기","revision":1,"state":"pending"}]}}
    ]})).unwrap();
    let entries = result["candidates"].as_array().unwrap();
    let past = entries[0]["candidateId"].as_str().unwrap();
    let basis = entries[1]["candidateId"].as_str().unwrap();
    k.review_import_candidate(id, past, "accepted", None, "검토", 1)
        .unwrap();
    apply(&e, id, past, "history-part", "history");
    let preview = k.get_import_preview(id).unwrap();
    assert_eq!(preview["expectedProjectRevision"], 2);
    assert_eq!(preview["candidates"][0]["applied"], true);
    k.review_import_candidate(id, basis, "accepted", None, "검토", 2)
        .unwrap();
    apply(&e, id, basis, "basis-part", "basis");
    assert_eq!(
        k.get_project_progress("p", Some("new")).unwrap()["counts"]["total"],
        1
    );
}

#[test]
fn restores_explicit_earlier_basis_without_changing_current_projection() {
    let (_dir, e, version) = fixture();
    let k = e.knowledge();
    k.save_progress_basis(
        json!({"basisId":"dev","version":2,"projectId":"p","name":"개발","kind":"development",
        "tasks":[{"taskId":"T1","title":"현재 작업","revision":1,"state":"pending"}]}),
        1,
    )
    .unwrap();
    let job = k
        .create_analysis_job(
            json!({"projectId":"p","basisId":"dev","basisVersion":1,"inputVersionIds":[version]}),
        )
        .unwrap();
    let id = job["jobId"].as_str().unwrap();
    let claim = k.claim_analysis_job(id, "test").unwrap();
    let doc = k.read_document_version(&version, 1, 200).unwrap();
    let review=k.submit_analysis_result(id,claim["leaseToken"].as_str().unwrap(),json!({"candidates":[{
        "kind":"historicalSnapshot","effectiveDate":"2026-01-13",
        "sourceSpans":[{"versionId":version,"sha256":doc["sha256"],"locator":{"lines":{"start":1,"end":5}}}],
        "proposedChanges":{"coverage":"complete","basisVersion":1,"tasks":[{"taskId":"T1","revision":1,"state":"reportedComplete"}]}
    }]})).unwrap();
    let candidate = review["candidates"][0]["candidateId"].as_str().unwrap();
    k.review_import_candidate(id, candidate, "accepted", None, "과거 원문", 2)
        .unwrap();
    apply(&e, id, candidate, "old-version", "history");
    let history = k
        .get_project_history("p", "dev", "2026-01-01", "2026-01-31")
        .unwrap();
    assert_eq!(history["points"][0]["basisVersion"], 1);
    assert_eq!(history["points"][0]["counts"]["reportedComplete"], 1);
    assert_eq!(
        k.get_project_progress("p", Some("dev")).unwrap()["counts"]["reportedComplete"],
        0
    );
}
