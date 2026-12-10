// 수동 갱신의 단계별 소요 시간과 오류를 로컬 UTF-8 로그에 누적한다.
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    sync::Mutex,
};

const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
static LOG_WRITE: Mutex<()> = Mutex::new(());

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshLog {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub basis_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_ready_ms: Option<u64>,
    pub entries: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<RefreshStageTiming>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub document_timings: Vec<RefreshDocumentTiming>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshStageTiming {
    pub id: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshDocumentTiming {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    pub location: String,
    pub lock_wait_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovery_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_timings: Vec<RefreshDocumentSourceTiming>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshDocumentSourceTiming {
    pub source_id: String,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_prepare_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_wait_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_ms: Option<u64>,
}

#[derive(Serialize)]
struct Record {
    at: String,
    #[serde(flatten)]
    report: RefreshLog,
}

pub fn append(data_dir: &Path, report: RefreshLog) -> io::Result<()> {
    if report.entries.is_empty() && report.stages.is_empty() && report.document_timings.is_empty() {
        return Ok(());
    }
    let _write = LOG_WRITE
        .lock()
        .map_err(|_| io::Error::other("refresh log lock unavailable"))?;
    let mut line = serde_json::to_vec(&Record {
        at: Local::now().to_rfc3339(),
        report,
    })?;
    line.push(b'\n');

    let directory = data_dir.join("logs");
    fs::create_dir_all(&directory)?;
    let path = directory.join("refresh.log");
    match fs::metadata(&path) {
        Ok(info)
            if info.len() > 0 && info.len().saturating_add(line.len() as u64) > MAX_LOG_BYTES =>
        {
            fs::rename(&path, directory.join("refresh.log.1"))?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(&line)
}
