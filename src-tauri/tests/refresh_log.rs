// 갱신 로그의 실제 파일 누적, 레코드 경계와 순환을 검증한다.
use devdock_core::refresh_log::{append, RefreshLog};
use serde_json::{json, Value};
use std::fs;

fn report(message: &str) -> RefreshLog {
    serde_json::from_value(json!({
        "projectId": "p",
        "entries": [{"category": "documents", "state": "partial", "message": message}]
    }))
    .unwrap()
}

#[test]
fn appends_one_utf8_json_line_per_failed_refresh() {
    let data = tempfile::tempdir().unwrap();
    let path = data.path().join("logs/refresh.log");
    append(
        data.path(),
        serde_json::from_value(json!({"entries": []})).unwrap(),
    )
    .unwrap();
    assert!(!path.exists());

    append(data.path(), report("한글\n오류")).unwrap();
    append(data.path(), report("재시도")).unwrap();
    let text = fs::read_to_string(path).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["projectId"], "p");
    assert_eq!(lines[0]["entries"][0]["message"], "한글\n오류");
    assert_eq!(lines[1]["entries"][0]["message"], "재시도");
    assert!(chrono::DateTime::parse_from_rfc3339(lines[0]["at"].as_str().unwrap()).is_ok());
}

#[test]
fn rotates_to_one_previous_file_when_the_current_log_reaches_its_size_limit() {
    let data = tempfile::tempdir().unwrap();
    let dir = data.path().join("logs");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("refresh.log.1"), b"older").unwrap();
    let current = dir.join("refresh.log");
    let file = fs::File::create(&current).unwrap();
    file.set_len(5 * 1024 * 1024).unwrap();
    drop(file);

    append(data.path(), report("다음 갱신")).unwrap();

    assert_eq!(
        fs::metadata(dir.join("refresh.log.1")).unwrap().len(),
        5 * 1024 * 1024
    );
    let written: Value = serde_json::from_str(&fs::read_to_string(current).unwrap()).unwrap();
    assert_eq!(written["entries"][0]["message"], "다음 갱신");
}
