// 문서를 별도 자식 프로세스로 읽고 불변 해시 캐시와 연결 상태를 보존한다.
use super::{err, now, official_observations, KnowledgeService, Result};
use crate::refresh_log::RefreshDocumentTiming;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;
const MAX_FILE: u64 = 2 * 1024 * 1024;
const MAX_EXTENDED_FILE: u64 = 4 * 1024 * 1024;
const MAX_SCAN: u64 = 64 * 1024 * 1024;
const LOCAL_SHARED_HANDOVER_MAX_SCAN: u64 = 96 * 1024 * 1024;
const MAX_CACHE: u64 = 256 * 1024 * 1024;
const MAX_DEPTH: usize = 8;
const MAX_ENTRIES: usize = 5000;
const LOCAL_SHARED_HANDOVER_MAX_ENTRIES: usize = 6000;
const MAX_PROBLEMS: usize = 100;
const WORKER_TIMEOUT: Duration = Duration::from_secs(30);
const REFRESH_TIMEOUT: Duration = Duration::from_secs(45);
const LOCK_WAIT: Duration = Duration::from_secs(5);
const SCAN_BUSY: &str = "scan already running";
const REFRESH_DELAYED: &str = "document_refresh_delayed";

#[derive(Clone, Copy)]
struct ScanRun<'a> {
    id: &'a str,
    revision: &'a Value,
    executable: &'a Path,
    force: bool,
    worker_timeout: Duration,
    deadline: Option<Instant>,
    official_only: bool,
    basis_scope: Option<(&'a str, &'a str)>,
}

struct ScanIngest<'a, 'b> {
    run: &'a ScanRun<'b>,
    required_paths: &'a [String],
    rehashed: bool,
    discovery_seed: Option<&'a Value>,
}

impl ScanRun<'_> {
    fn timeout(&self) -> Result<Duration> {
        let Some(deadline) = self.deadline else {
            return Ok(self.worker_timeout);
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(REFRESH_DELAYED.into());
        }
        Ok(remaining.min(self.worker_timeout))
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn relative_path(text: &str) -> Result<PathBuf> {
    let p = Path::new(text);
    if text.is_empty()
        || text.contains(':')
        || text.contains('\0')
        || p.is_absolute()
        || p.components().any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err("invalid relative path".into());
    }
    Ok(p.into())
}
pub fn run_bounded(mut command: Command, timeout: Duration) -> Result<()> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let (mut child, _owner) = crate::child_process::spawn(&mut command).map_err(err)?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("worker failed: {status}"))
                }
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err(e));
            }
            Ok(None) => {}
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err("document_worker_timeout".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
fn read_json(p: &Path) -> Result<Value> {
    serde_json::from_slice(&fs::read(p).map_err(err)?).map_err(err)
}
fn write_json(p: &Path, v: &Value) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(p)
        .map_err(err)?;
    f.write_all(v.to_string().as_bytes()).map_err(err)?;
    f.sync_all().map_err(err)
}
fn is_shared_handover(source: &Value) -> bool {
    source["scope"] == "global"
        && source["roles"].as_array().is_some_and(|roles| roles.iter().any(|role| role == "handover"))
}

fn is_local_shared_handover(source: &Value) -> bool {
    source["location"] == "local" && is_shared_handover(source)
}

fn discovery_limits(source: &Value) -> (u64, usize) {
    if is_local_shared_handover(source) {
        (LOCAL_SHARED_HANDOVER_MAX_SCAN, LOCAL_SHARED_HANDOVER_MAX_ENTRIES)
    } else {
        (MAX_SCAN, MAX_ENTRIES)
    }
}

fn excluded(path: &Path, source: &Value) -> bool {
    let local_handover = is_local_shared_handover(source);
    path.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        [
            ".git",
            "node_modules",
            "Library",
            "Builds",
            "Logs",
            "temp",
            ".superpowers",
            "게시 이전본",
        ]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
            || (local_handover
                && (name.eq_ignore_ascii_case("chrome-profile")
                    || name.eq_ignore_ascii_case("owned-chrome-profile")))
    }) || source["exclude"].as_array().is_some_and(|xs| {
        xs.iter().any(|x| {
            x.as_str().is_some_and(|s| {
                path.to_string_lossy()
                    .replace('\\', "/")
                    .starts_with(&s.replace('\\', "/"))
            })
        })
    })
}

fn in_include_scope(relative: &str, source: &Value, ancestor: bool) -> bool {
    source["include"].as_array().is_none_or(|includes| {
        includes.is_empty()
            || includes.iter().filter_map(Value::as_str).any(|entry| {
                let prefix = entry.replace('\\', "/");
                relative.starts_with(&prefix)
                    || (ancestor
                        && prefix
                            .strip_prefix(relative)
                            .is_some_and(|remaining| remaining.starts_with('/')))
            })
    })
}

fn eligible_document(path: &Path, relative: &str, source: &Value) -> bool {
    let extension = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
    ["md", "txt", "json"]
        .iter()
        .any(|s| extension.eq_ignore_ascii_case(s))
        // The NAS allocation map is control metadata and is read separately.
        && !(source["location"] == "nas" && relative == super::publish_files::MAP)
        && in_include_scope(relative, source, false)
}

fn source_file_limit(relative: &str, source: &Value) -> u64 {
    if source["enabled"] != true || source["archived"] == true || source["location"] != "local" {
        return MAX_FILE;
    }
    let name = relative.rsplit('/').next().unwrap_or_default();
    if is_shared_handover(source) && name.eq_ignore_ascii_case("browser-proof.json") {
        return MAX_EXTENDED_FILE;
    }
    if source["scope"] == "project"
        && source["projectId"].as_str().is_some_and(|id| !id.is_empty())
        && name == "delivery-tasks.json"
        && source["include"].as_array().is_some_and(|includes| {
            includes.iter().any(|entry| {
                entry
                    .as_str()
                    .is_some_and(|entry| relative == entry.replace('\\', "/"))
            })
        })
    {
        MAX_EXTENDED_FILE
    } else {
        MAX_FILE
    }
}

fn file_limit_error(path: &str, size: u64, limit: u64) -> String {
    format!("{path}: file limit ({size} bytes, limit {limit} bytes)")
}

fn read_bounded(file: fs::File, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn read_verified_cache(path: &Path, size: u64, hash: &str) -> Result<String> {
    if size > MAX_EXTENDED_FILE {
        return Err("document cache byte limit".into());
    }
    let file = fs::File::open(path).map_err(err)?;
    if file.metadata().map_err(err)?.len() != size {
        return Err("document cache length mismatch".into());
    }
    let bytes = read_bounded(file, size).map_err(err)?;
    if bytes.len() as u64 != size {
        return Err("document cache length mismatch".into());
    }
    if sha256(&bytes) != hash {
        return Err("document cache hash mismatch".into());
    }
    String::from_utf8(bytes).map_err(err)
}

fn modified(meta: &fs::Metadata) -> String {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_default()
}
fn is_redirected(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

#[derive(Default)]
struct ScanProblems {
    count: usize,
    by_code: BTreeMap<String, usize>,
    details: Vec<Value>,
    errors: Vec<String>,
}

impl ScanProblems {
    fn add(&mut self, code: &str, path: &str, error: String, official: bool) {
        self.add_detail(code, path, error, official, None);
    }

    fn add_detail(
        &mut self,
        code: &str,
        path: &str,
        error: String,
        official: bool,
        bounds: Option<(u64, u64)>,
    ) {
        self.count += 1;
        *self.by_code.entry(code.to_owned()).or_default() += 1;
        if self.details.len() >= MAX_PROBLEMS {
            return;
        }
        let mut detail = json!({"code": code});
        if !path.is_empty() {
            detail["path"] = json!(path);
        }
        if official {
            detail["official"] = json!(true);
        }
        if let Some((actual, limit)) = bounds {
            detail["actualBytes"] = json!(actual);
            detail["limitBytes"] = json!(limit);
        }
        self.details.push(detail);
        self.errors.push(error);
    }

    fn io(&mut self, path: &str, error: &std::io::Error, official: bool) {
        let code = match error.kind() {
            std::io::ErrorKind::PermissionDenied => "accessDenied",
            std::io::ErrorKind::NotFound if official => "missingFile",
            _ => "io",
        };
        self.add(code, path, format!("{path}: {error}"), official);
    }
}

struct Walker<'a> {
    root: &'a Path,
    stage: &'a Path,
    source: &'a Value,
    files: Vec<Value>,
    official_files: Vec<Value>,
    official_paths: HashSet<String>,
    problems: ScanProblems,
    entries: usize,
    bytes: u64,
    discovery_byte_limit: u64,
    discovery_entry_limit: usize,
    force: bool,
    known: &'a Value,
}

impl Walker<'_> {
    fn report(&self, source_id: &str, publication: Value) -> Value {
        json!({
            "sourceId":source_id, "state":if self.problems.count == 0 {"online"} else {"partial"},
            "files":self.files, "officialFiles":self.official_files, "errors":self.problems.errors,
            "problems":self.problems.details, "problemCount":self.problems.count,
            "problemCounts":self.problems.by_code,
            "checkedAt":now(), "publication":publication, "bytesRead":self.bytes
        })
    }

    fn reuse_checked_files(&mut self, seed: &Value, official_paths: &[Value]) -> Result<()> {
        self.bytes = seed["bytesRead"].as_u64().unwrap_or(0);
        if self.bytes > MAX_SCAN {
            return Err("scan byte limit".into());
        }
        self.official_paths.extend(official_paths.iter().filter_map(Value::as_str).map(str::to_lowercase));
        for file in seed["files"].as_array().into_iter().flatten() {
            let mut cached = file.clone();
            cached["unchanged"] = json!(true);
            self.files.push(cached);
        }
        if seed["problems"].is_array() {
            self.problems = ScanProblems {
                count: seed["problemCount"].as_u64().unwrap_or(0) as usize,
                by_code: serde_json::from_value(seed["problemCounts"].clone()).map_err(err)?,
                details: seed["problems"].as_array().cloned().unwrap_or_default(),
                errors: seed["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            };
        } else if seed["state"] != "online" {
            let code = match seed["state"].as_str() {
                Some("offline") => "offline",
                Some("denied") => "accessDenied",
                Some("invalidRoot") => "invalidRoot",
                Some("timeout") => "timeout",
                Some("delayed") => "delayed",
                _ => "io",
            };
            self.problems.add(
                code, "", seed["error"].as_str().unwrap_or("official document check failed").to_owned(), true,
            );
        }
        Ok(())
    }

    fn walk(&mut self, dir: &Path, depth: usize) {
        let relative = dir.strip_prefix(self.root).expect("scan directory under source root");
        let directory = relative.to_string_lossy().replace('\\', "/");
        if depth > MAX_DEPTH {
            self.problems.add("depthLimit", &directory, "depth limit".into(), false);
            return;
        }
        let listing = match fs::read_dir(dir) {
            Ok(v) => v,
            Err(e) => {
                self.problems.io(&directory, &e, false);
                return;
            }
        };
        for item in listing {
            if self.entries > self.discovery_entry_limit {
                return;
            }
            let item = match item {
                Ok(v) => v,
                Err(e) => {
                    self.problems.io(&directory, &e, false);
                    continue;
                }
            };
            let path = item.path();
            let relative = match path.strip_prefix(self.root) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let rel = relative.to_string_lossy().replace('\\', "/");
            if excluded(relative, self.source) || !in_include_scope(&rel, self.source, true) {
                continue;
            }
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) => {
                    self.problems.io(&rel, &error, false);
                    continue;
                }
            };
            if is_redirected(&meta) {
                continue;
            }
            let directory_entry = meta.is_dir();
            if !directory_entry
                && (!meta.is_file()
                    || !eligible_document(relative, &rel, self.source)
                    || self.official_paths.contains(&rel.to_lowercase()))
            {
                continue;
            }
            self.entries += 1;
            if self.entries > self.discovery_entry_limit {
                self.problems.add("entryLimit", &directory, "entry limit".into(), false);
                return;
            }
            if directory_entry {
                self.walk(&path, depth + 1);
            } else if let Some(file) = self.read_file(&path, &rel, &meta, false) {
                self.files.push(file);
            }
        }
    }

    fn check_official_path(&mut self, relative: &str) -> Result<()> {
        let path = relative_path(relative)?;
        if !self.official_paths.insert(relative.to_lowercase()) {
            return Ok(());
        }
        if excluded(&path, self.source) || !eligible_document(&path, relative, self.source) {
            self.problems.add("excludedFile", relative, format!("{relative}: outside source configuration"), true);
            return Ok(());
        }
        let mut target = self.root.to_path_buf();
        let mut components = path.components().peekable();
        while let Some(component) = components.next() {
            target.push(component.as_os_str());
            let meta = match fs::symlink_metadata(&target) {
                Ok(meta) => meta,
                Err(error) => {
                    self.problems.io(relative, &error, true);
                    return Ok(());
                }
            };
            if is_redirected(&meta) || if components.peek().is_some() { !meta.is_dir() } else { !meta.is_file() } {
                self.problems.add("invalidPath", relative, format!("{relative}: invalid document path"), true);
                return Ok(());
            }
            if components.peek().is_none() {
                if let Some(file) = self.read_file(&target, relative, &meta, true) {
                    self.official_files.push(json!({"path": relative, "sha256": file["sha256"]}));
                    self.files.push(file);
                }
            }
        }
        Ok(())
    }

    fn read_file(&mut self, path: &Path, relative: &str, meta: &fs::Metadata, official: bool) -> Option<Value> {
        let file_limit = source_file_limit(relative, self.source);
        if meta.len() > file_limit {
            self.problems.add_detail("fileLimit", relative, file_limit_error(relative, meta.len(), file_limit), official, Some((meta.len(), file_limit)));
            return None;
        }
        let mtime = modified(meta);
        if !official && !self.force
            && self.known[relative]["bytes"] == meta.len()
            && self.known[relative]["mtime"] == mtime
        {
            return Some(json!({"path":relative,"unchanged":true,"sha256":self.known[relative]["sha256"],"bytes":meta.len(),"mtime":mtime}));
        }
        let byte_limit = if official { MAX_SCAN } else { self.discovery_byte_limit };
        let remaining = byte_limit - self.bytes;
        if meta.len() > remaining {
            self.problems.add("scanByteLimit", relative, "scan byte limit".into(), official);
            return None;
        }
        let read = fs::File::open(path).and_then(|file| read_bounded(file, file_limit.min(remaining)));
        let bytes = match read {
            Ok(bytes) => bytes,
            Err(error) => {
                self.problems.io(relative, &error, official);
                return None;
            }
        };
        let size = bytes.len() as u64;
        let after = fs::symlink_metadata(path).ok();
        self.bytes += size.min(remaining);
        if size > file_limit {
            let actual = after.as_ref().map_or(size, |meta| meta.len().max(size));
            self.problems.add_detail("fileLimit", relative, file_limit_error(relative, actual, file_limit), official, Some((actual, file_limit)));
            return None;
        }
        if size > remaining {
            self.problems.add("scanByteLimit", relative, "scan byte limit".into(), official);
            return None;
        }
        if size != meta.len()
            || after.is_none_or(|after| {
                is_redirected(&after) || after.len() != meta.len() || modified(&after) != mtime
            })
        {
            self.problems.add("changingFile", relative, format!("{relative}: changing file"), official);
            return None;
        }
        if std::str::from_utf8(&bytes).is_err() {
            self.problems.add("invalidUtf8", relative, format!("{relative}: invalid UTF-8"), official);
            return None;
        }
        let hash = sha256(&bytes);
        if let Err(error) = fs::write(self.stage.join(&hash), &bytes) {
            self.problems.io(relative, &error, official);
            return None;
        }
        Some(json!({"path":relative,"sha256":hash,"bytes":size,"mtime":mtime}))
    }
}

pub fn run_scan_worker(request_path: &Path) -> Result<()> {
    let request = read_json(request_path)?;
    let stage = request_path.parent().ok_or("invalid staging")?;
    let official_only = request["officialOnly"] == true;
    let mut sources = Vec::new();
    for source in request["sources"].as_array().ok_or("invalid sources")? {
        let root = Path::new(source["root"].as_str().ok_or("invalid root")?);
        let source_id = source["sourceId"].as_str().ok_or("missing source")?;
        let state = match fs::symlink_metadata(root) {
            Ok(meta) => {
                if !meta.is_dir() || is_redirected(&meta) {
                    Some("invalidRoot")
                } else {
                    None
                }
            }
            Err(e) => Some(if e.kind() == std::io::ErrorKind::PermissionDenied {
                "denied"
            } else {
                "offline"
            }),
        };
        if let Some(state) = state {
            sources.push(
                json!({"sourceId":source_id,"state":state,"files":[],"checkedAt":now()}),
            );
            continue;
        }
        let known = &request["known"][source_id];
        let (discovery_byte_limit, discovery_entry_limit) = discovery_limits(source);
        let mut w = Walker {
            root,
            stage,
            source,
            known,
            files: vec![],
            official_files: vec![],
            official_paths: HashSet::new(),
            problems: ScanProblems::default(),
            entries: 0,
            bytes: 0,
            discovery_byte_limit,
            discovery_entry_limit,
            force: request["force"] == true,
        };
        if let Some(official_paths) = request["officialPaths"][source_id].as_array() {
            if let Some(seed) = request.get("officialSeed").filter(|value| value.is_object()) {
                w.reuse_checked_files(seed, official_paths)?;
            } else {
                for value in official_paths.iter().take(MAX_ENTRIES) {
                    w.check_official_path(value.as_str().ok_or("invalid official document path")?)?;
                }
                if official_paths.len() > MAX_ENTRIES {
                    w.problems.add("entryLimit", "", "entry limit".into(), true);
                }
            }
        }
        if !official_only {
            w.walk(root, 0);
        }
        let publication = if source["location"] == "nas" && !official_only {
            super::publish_files::receipt_status(root)
        } else {
            Value::Null
        };
        sources.push(w.report(source_id, publication));
    }
    write_json(
        &stage.join("result.json"),
        &json!({"jobId":request["jobId"],"revision":request["revision"],"sources":sources}),
    )
}
struct ScanStage(PathBuf);
impl Drop for ScanStage {
    fn drop(&mut self) {
        if let Ok(files) = fs::read_dir(&self.0) {
            for entry in files.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}
fn acquire(data: &Path, location: &str) -> Result<fs::File> {
    let path = data.join(format!("document-scan-{location}.lock"));
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(err)?;
    // 파일을 유지하고 프로세스의 열린 핸들로만 잠금 소유권을 결정한다.
    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => SCAN_BUSY.into(),
        fs::TryLockError::Error(error) => err(error),
    })?;
    Ok(file)
}

fn wait_for_lock(data: &Path, location: &str, deadline: Instant) -> Result<fs::File> {
    loop {
        match acquire(data, location) {
            Err(error) if error == SCAN_BUSY && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

fn refresh_report(source: &Value, projects: &[&str], result: Result<Value>) -> Value {
    let history_error = result.as_ref().ok().and_then(|value| value["historyError"].as_str()).map(str::to_owned);
    let (state, detail, problems, problem_count, problem_counts, checked_at) = match result {
        Ok(value) => {
            let detail = value["error"].as_str().or_else(|| {
                value["errors"].as_array()?.iter().find_map(Value::as_str)
            });
            (
                value["state"].as_str().unwrap_or("error").to_owned(),
                detail.map(str::to_owned),
                value["problems"].clone(),
                value["problemCount"].as_u64().or_else(|| {
                    value["errors"].as_array().map(|items| items.len() as u64)
                }),
                value["problemCounts"].clone(),
                value["checkedAt"].clone(),
            )
        }
        Err(error) => (
            if error == SCAN_BUSY || error == REFRESH_DELAYED { "delayed" } else { "error" }.into(),
            Some(error), Value::Null, None, Value::Null, Value::Null,
        ),
    };
    let reason = match state.as_str() {
        "online" => None,
        "offline" => Some("문서 폴더에 연결할 수 없습니다."),
        "denied" => Some("문서 폴더를 읽을 권한이 없습니다."),
        "invalidRoot" => Some("문서 폴더 경로를 확인해 주세요."),
        "partial" => Some("일부 문서를 읽지 못했습니다."),
        "timeout" => Some("문서 읽기 제한 시간을 초과했습니다."),
        "delayed" if detail.as_deref() == Some(SCAN_BUSY) => Some("다른 문서 확인 작업이 진행 중입니다."),
        "delayed" => Some("이번 새로고침의 전체 확인 시간 안에 이 원본을 읽지 못했습니다."),
        _ if detail.as_deref() == Some("scan_config_conflict") => {
            Some("문서 연결 설정이 변경됐습니다. 다시 확인해 주세요.")
        }
        _ => Some("문서 자료를 확인하지 못했습니다."),
    };
    let mut report = json!({
        "sourceId":source["sourceId"],
        "scope":source["scope"],
        "location":source["location"],
        "state":state,
        "projectIds":projects
    });
    if let Some(name) = source["root"].as_str().and_then(|root| Path::new(root).file_name()).and_then(|name| name.to_str()) {
        report["name"] = if is_shared_handover(source) {
            json!(format!("공용 인수인계 ({name})"))
        } else {
            json!(name)
        };
    }
    if checked_at.is_string() {
        report["checkedAt"] = checked_at;
    }
    if state != "online" {
        let diagnostic = match state.as_str() {
            "offline" => "offline",
            "denied" => "accessDenied",
            "invalidRoot" => "invalidRoot",
            "timeout" => "timeout",
            "delayed" => "delayed",
            _ if detail.as_deref() == Some("scan_config_conflict") => "configConflict",
            _ => "io",
        };
        report["problems"] = if problems.as_array().is_some_and(|items| !items.is_empty()) {
            problems
        } else {
            json!([{"code":diagnostic}])
        };
        report["problemCount"] = json!(problem_count.unwrap_or(1).max(1));
        report["problemCounts"] = if problem_counts.is_object() {
            problem_counts
        } else {
            json!({(diagnostic):report["problemCount"]})
        };
    }
    if let Some(reason) = reason {
        report["reason"] = json!(reason);
    }
    if let Some(detail) = detail {
        report["detail"] = json!(detail);
    }
    if let Some(error) = history_error {
        report["historyError"] = json!(error);
    }
    report
}

impl KnowledgeService {
    pub fn list_unlinked_documents(&self, page: u32) -> Result<Value> {
        let c = self.db()?;
        let mut q=c.prepare("SELECT v.version_id,v.document_id,d.source_id,json_extract(v.payload,'$.path'),v.sha256,v.bytes,v.captured_at,v.kind FROM document_versions v JOIN documents d USING(document_id) JOIN document_sources s USING(source_id) WHERE json_extract(s.payload,'$.scope')='global' AND json_extract(s.payload,'$.archived') IS NOT 1 AND v.sha256=json_extract(d.payload,'$.sha256') AND NOT EXISTS(SELECT 1 FROM document_project_links l WHERE l.document_id=d.document_id AND l.review_state='accepted') ORDER BY v.captured_at DESC LIMIT 100 OFFSET ?1").map_err(err)?;
        let rows=q.query_map([i64::from(page)*100],|r|Ok(json!({"versionId":r.get::<_,String>(0)?,"documentId":r.get::<_,String>(1)?,"sourceId":r.get::<_,String>(2)?,"path":r.get::<_,String>(3)?,"sha256":r.get::<_,String>(4)?,"bytes":r.get::<_,i64>(5)?,"capturedAt":r.get::<_,String>(6)?,"kind":r.get::<_,String>(7)?}))).map_err(err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(err)?;
        Ok(json!({"documents":rows,"page":page,"pageSize":100}))
    }
    pub fn set_document_project_link(
        &self,
        project: &str,
        document: &str,
        linked: bool,
        expected: i64,
    ) -> Result<Value> {
        let mut c = self.db()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        self.require_project(project)?;
        let source:String=tx.query_row("SELECT s.payload FROM document_sources s JOIN documents d USING(source_id) WHERE document_id=?1",[document],|r|r.get(0)).map_err(err)?;
        let source: Value = serde_json::from_str(&source).map_err(err)?;
        if source["scope"] == "project" && source["projectId"] != project {
            return Err("document belongs to another project source".into());
        }
        super::jobs::control(&tx, project)?;
        super::progress::bump(&tx, project, expected)?;
        tx.execute("INSERT INTO document_project_links VALUES(?1,?2,'manual',?3) ON CONFLICT(document_id,project_id) DO UPDATE SET method='manual',review_state=excluded.review_state",params![document,project,if linked{"accepted"}else{"rejected"}]).map_err(err)?;
        tx.commit().map_err(err)?;
        self.get_project_progress(project, None)
    }
    pub fn pin_document_version(&self, id: &str, owner: &str) -> Result<()> {
        self.db()?
            .execute(
                "INSERT OR IGNORE INTO document_version_pins VALUES(?1,?2)",
                params![id, owner],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn cleanup_document_cache(&self) -> Result<Value> {
        let _cache_lock = acquire(self.engine.data_dir(), "cache")?;
        let mut c = self.db()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut q=tx.prepare("SELECT v.version_id,v.cache_path FROM document_versions v WHERE julianday(v.captured_at)<julianday('now','-30 days') AND NOT EXISTS(SELECT 1 FROM documents d WHERE d.document_id=v.document_id AND json_extract(d.payload,'$.sha256')=v.sha256) AND NOT EXISTS(SELECT 1 FROM document_version_pins p WHERE p.version_id=v.version_id) AND NOT EXISTS(SELECT 1 FROM import_batch_items i WHERE i.version_id=v.version_id) AND EXISTS(SELECT 1 FROM document_versions newer WHERE newer.document_id=v.document_id AND julianday(newer.captured_at)>julianday(v.captured_at))").map_err(err)?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        drop(q);
        let mut removed = 0;
        let mut unused = Vec::new();
        for (id, path) in rows {
            tx.execute("DELETE FROM document_versions WHERE version_id=?1", [&id])
                .map_err(err)?;
            let references: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM document_versions WHERE cache_path=?1)",
                    [&path],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if !references {
                unused.push(path);
            }
            removed += 1;
        }
        tx.commit().map_err(err)?;
        for path in unused {
            let p = Path::new(&path);
            if p.parent() == Some(self.engine.data_dir().join("document-cache").as_path()) {
                let _ = fs::remove_file(p);
            }
        }
        let cache = self.engine.data_dir().join("document-cache");
        let mut orphaned = 0;
        if let Ok(entries) = fs::read_dir(cache) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if name.len() != 64 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    continue;
                }
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    continue;
                }
                let old = entry
                    .metadata()
                    .and_then(|info| info.modified())
                    .ok()
                    .and_then(|time| time.elapsed().ok())
                    .is_some_and(|age| age.as_secs() > 30 * 86400);
                if !old {
                    continue;
                }
                let referenced: bool = c
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM document_versions WHERE sha256=?1)",
                        [name],
                        |row| row.get(0),
                    )
                    .map_err(err)?;
                if !referenced && fs::remove_file(entry.path()).is_ok() {
                    orphaned += 1;
                }
            }
        }
        Ok(json!({"removed":removed,"orphaned":orphaned}))
    }
    pub fn scan_document_sources(&self, ids: &[String], force: bool) -> Result<Value> {
        self.scan_with_executable(ids, force, &self.worker_executable()?, WORKER_TIMEOUT)
    }
    pub fn scan_with_executable(
        &self,
        ids: &[String],
        force: bool,
        executable: &Path,
        timeout: Duration,
    ) -> Result<Value> {
        let cfg = self.get_document_config()?;
        let job = Uuid::new_v4().to_string();
        let sources: Vec<_> = cfg["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| {
                s["enabled"] == true
                    && s["archived"] != true
                    && (ids.is_empty() || ids.iter().any(|id| s["sourceId"] == *id))
            })
            .cloned()
            .collect();
        if ids
            .iter()
            .any(|id| !sources.iter().any(|s| s["sourceId"] == *id))
        {
            return Err("source unavailable".into());
        }
        let run = ScanRun {
            id: &job,
            revision: &cfg["revision"],
            executable,
            force,
            worker_timeout: timeout,
            deadline: None,
            official_only: false,
            basis_scope: None,
        };
        let all = std::thread::scope(|scope| {
            let handles: Vec<_> = ["local", "nas"]
                .into_iter()
                .map(|location| {
                    let subset: Vec<_> = sources
                        .iter()
                        .filter(|source| source["location"] == location)
                        .collect();
                    let run = &run;
                    scope.spawn(move || -> Result<Vec<Value>> {
                        if subset.is_empty() {
                            return Ok(vec![]);
                        }
                        let manual_gate = format!("{location}-manual");
                        let scheduling = acquire(self.engine.data_dir(), &manual_gate)?;
                        let _lock = acquire(self.engine.data_dir(), location)?;
                        drop(scheduling);
                        subset
                            .into_iter()
                            .map(|source| {
                                let c = self.db()?;
                                let id = source["sourceId"].as_str().ok_or("missing source")?;
                                let paths = official_observations::required_paths(&c, id)?;
                                self.scan_source(source, run, &paths, None)
                            })
                            .collect()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().map_err(|_| "scan thread failed".to_string())?)
                .collect::<Result<Vec<_>>>()
        })?;
        Ok(
            json!({"jobId":job,"state":"completed","sources":all.into_iter().flatten().collect::<Vec<_>>()}),
        )
    }

    pub fn refresh_project_sources(&self, project_id: Option<&str>) -> Result<Value> {
        self.refresh_project_sources_selected(project_id, None, false, None)
    }

    pub fn refresh_project_sources_selected(
        &self,
        project_id: Option<&str>,
        source_ids: Option<&[String]>,
        official_only: bool,
        basis_id: Option<&str>,
    ) -> Result<Value> {
        if basis_id.is_some() && (!official_only || project_id.is_none()) {
            return Err("official basis retry requires a project".into());
        }
        let requested_at = chrono::Utc::now();
        let started = Instant::now();
        let registry = self.engine.registry()?;
        let projects: Vec<_> = registry["projects"]
            .as_array()
            .ok_or("invalid project registry")?
            .iter()
            .filter(|project| project["archived"] != true)
            .filter_map(|project| project["id"].as_str())
            .filter(|id| project_id.is_none_or(|wanted| wanted == *id))
            .collect();
        if projects.is_empty() {
            if project_id.is_some() {
                return Err("project unavailable".into());
            }
            return Ok(json!({"sources":[]}));
        }
        let cfg = self.get_document_config()?;
        let linked_before = self.global_source_project_ids()?;
        let mut sources: Vec<_> = cfg["sources"]
            .as_array()
            .ok_or("invalid document configuration")?
            .iter()
            .filter(|source| source["enabled"] == true && source["archived"] != true)
            .filter(|source| {
                source_ids.is_none_or(|ids| ids.iter().any(|id| source["sourceId"] == *id))
            })
            .filter_map(|source| {
                if source["scope"] == "global" {
                    // 전역 문서의 신규 프로젝트 연결은 스캔에서 확인한다.
                    if let (Some(project_id), Some(linked)) = (
                        project_id,
                        source["sourceId"].as_str().and_then(|id| linked_before.get(id)),
                    ) {
                        if !linked.contains(project_id) {
                            return None;
                        }
                    }
                    return Some((source, projects.as_slice()));
                }
                let id = source["projectId"].as_str()?;
                projects.iter().position(|p| *p == id).map(|i| (source, &projects[i..=i]))
            })
            .collect();
        let mut required_paths = HashMap::new();
        let c = self.db()?;
        let basis_scope = project_id.zip(basis_id);
        for (source, _) in &sources {
            let id = source["sourceId"].as_str().ok_or("missing source")?;
            let paths = if let Some((project, basis)) = basis_scope {
                official_observations::required_basis_paths(&c, id, project, basis)?
            } else {
                official_observations::required_paths(&c, id)?
            };
            if !paths.is_empty() {
                required_paths.insert(id, paths);
            }
        }
        if official_only {
            sources.retain(|(source, _)| {
                source["sourceId"].as_str().is_some_and(|id| required_paths.contains_key(id))
            });
        }
        sources.sort_by_key(|(source, _)| {
            source["sourceId"].as_str().is_none_or(|id| !required_paths.contains_key(id))
        });
        drop(c);
        let executable = self.worker_executable()?;
        let job = Uuid::new_v4().to_string();
        let run = ScanRun {
            id: &job,
            revision: &cfg["revision"],
            executable: &executable,
            force: true,
            worker_timeout: WORKER_TIMEOUT,
            deadline: Some(started + REFRESH_TIMEOUT),
            official_only,
            basis_scope,
        };
        let all = std::thread::scope(|scope| {
            let handles: Vec<_> = ["local", "nas"]
                .into_iter()
                .map(|location| {
                    let subset: Vec<_> = sources
                        .iter()
                        .copied()
                        .filter(|(source, _)| source["location"] == location)
                        .collect();
                    let run = &run;
                    let required_paths = &required_paths;
                    scope.spawn(move || {
                        self.refresh_location(
                            location,
                            subset,
                            run,
                            requested_at,
                            started + REFRESH_TIMEOUT,
                            required_paths,
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().map_err(|_| "scan thread failed".to_owned()))
                .collect::<Result<Vec<_>>>()
        })?;
        let mut reports = Vec::new();
        let mut document_timings = Vec::new();
        for (location_reports, timing) in all.into_iter().flatten() {
            reports.extend(location_reports);
            document_timings.push(timing);
        }
        if sources.iter().any(|(source, _)| source["scope"] == "global") {
            let linked_after = self.global_source_project_ids()?;
            for report in &mut reports {
                let id = report["sourceId"].as_str().unwrap_or_default();
                let previous = linked_before.get(id);
                let current = linked_after.get(id);
                if previous.is_some() || current.is_some() {
                    report["projectIds"] = json!(projects.iter().copied().filter(|project| {
                        previous.is_some_and(|ids| ids.contains(*project))
                            || current.is_some_and(|ids| ids.contains(*project))
                    }).collect::<Vec<_>>());
                }
            }
        }
        official_observations::record_run(
            &self.db()?,
            &job,
            cfg["revision"].as_i64().ok_or("invalid document config revision")?,
            project_id,
            source_ids,
            basis_id,
        )?;
        let history_error = reports.iter().find_map(|report| report["historyError"].as_str());
        let mut response = json!({"sources":reports,"observationId":job,"historyError":history_error});
        if !document_timings.is_empty() {
            response["documentTimings"] = json!(document_timings);
        }
        Ok(response)
    }

    fn global_source_project_ids(&self) -> Result<HashMap<String, HashSet<String>>> {
        let c = self.db()?;
        let mut q = c.prepare(
            "SELECT DISTINCT d.source_id, l.project_id
               FROM document_project_links l
               JOIN documents d USING(document_id)
               JOIN document_sources s USING(source_id)
              WHERE l.review_state='accepted'
                AND json_extract(s.payload, '$.scope')='global'",
        ).map_err(err)?;
        let rows = q.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }).map_err(err)?;
        let mut linked: HashMap<String, HashSet<String>> = HashMap::new();
        for row in rows {
            let (source, project) = row.map_err(err)?;
            linked.entry(source).or_default().insert(project);
        }
        Ok(linked)
    }

    fn refresh_location(
        &self,
        location: &str,
        sources: Vec<(&Value, &[&str])>,
        run: &ScanRun<'_>,
        requested_at: chrono::DateTime<chrono::Utc>,
        lock_deadline: Instant,
        required_paths: &HashMap<&str, Vec<String>>,
    ) -> Option<(Vec<Value>, RefreshDocumentTiming)> {
        if sources.is_empty() {
            return None;
        }
        let lock_started = Instant::now();
        let manual_gate = format!("{location}-manual");
        let locks = wait_for_lock(self.engine.data_dir(), &manual_gate, lock_deadline)
            .and_then(|manual| {
                let first = acquire(self.engine.data_dir(), location);
                let shared_scan = first.as_ref().err().is_some_and(|error| error == SCAN_BUSY);
                let lock = if shared_scan {
                    wait_for_lock(self.engine.data_dir(), location, lock_deadline)
                } else {
                    first
                }?;
                Ok((manual, lock, shared_scan))
            });
        let mut timing = RefreshDocumentTiming {
            location: location.to_owned(),
            lock_wait_ms: lock_started.elapsed().as_millis() as u64,
            official_ms: None,
            discovery_ms: None,
        };
        let (_manual, _location_lock, shared_scan) = match locks {
            Ok(locks) => locks,
            Err(error) => {
                let reports = sources
                    .into_iter()
                    .map(|(source, projects)| refresh_report(source, projects, Err(error.clone())))
                    .collect();
                return Some((reports, timing));
            }
        };
        let recent = shared_scan.then(|| self.source_states().ok()).flatten();
        let official_started = Instant::now();
        let official_run = ScanRun { official_only: true, ..*run };
        let mut official = HashMap::new();
        for (source, _) in &sources {
            let id = source["sourceId"].as_str().unwrap_or_default();
            if let Some(required) = required_paths.get(id) {
                official.insert(id, self.scan_source(source, &official_run, required, None));
            }
        }
        if !official.is_empty() {
            timing.official_ms = Some(official_started.elapsed().as_millis() as u64);
        }
        let discovery_started = Instant::now();
        let reports = sources
            .into_iter()
            .map(|(source, projects)| {
                let id = source["sourceId"].as_str().unwrap_or_default();
                let required = required_paths.get(id).map_or(&[][..], Vec::as_slice);
                let direct = official.remove(id);
                if run.official_only {
                    return refresh_report(source, projects, direct.unwrap_or_else(|| Err("official documents unavailable".into())));
                }
                let observed = recent.as_ref().filter(|_| required.is_empty()).and_then(|recent| {
                    recent["sources"].as_array()?.iter().find(|state| {
                        let after_request = |field: &str| {
                            state[field]
                                .as_str()
                                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                                .is_some_and(|at| at >= requested_at)
                        };
                        state["sourceId"] == source["sourceId"]
                            && state["state"] != "unknown"
                            && after_request("checkedAt")
                            && (state["state"] != "online" || after_request("lastHashAt"))
                    })
                });
                let outcome = if let Some(observed) = observed {
                    Ok(observed.clone())
                } else {
                    let seed = direct.map(|result| match result {
                        Ok(value) => value,
                        Err(error) => json!({
                            "state": if error == SCAN_BUSY || error == REFRESH_DELAYED { "delayed" } else { "error" },
                            "error": error,
                        }),
                    });
                    self.scan_source(source, run, required, seed.as_ref())
                };
                refresh_report(source, projects, outcome)
            })
            .collect();
        if !run.official_only {
            timing.discovery_ms = Some(discovery_started.elapsed().as_millis() as u64);
        }
        Some((reports, timing))
    }

    fn scan_source(
        &self,
        source: &Value,
        run: &ScanRun<'_>,
        required_paths: &[String],
        discovery_seed: Option<&Value>,
    ) -> Result<Value> {
        run.timeout()?;
        let id = source["sourceId"].as_str().ok_or("missing source")?;
        let stage = self
            .engine
            .data_dir()
            .join("document-staging")
            .join(Uuid::new_v4().to_string());
        fs::create_dir_all(&stage).map_err(err)?;
        let _cleanup = ScanStage(stage.clone());
        let rehash = run.force
            || self.source_states()?["sources"]
                .as_array()
                .and_then(|sources| sources.iter().find(|state| state["sourceId"] == id))
                .and_then(|last| last["lastHashAt"].as_str())
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_none_or(|at| chrono::Utc::now().signed_duration_since(at).num_seconds() >= 300);
        let mut known = json!({});
        if !rehash {
            let c = self.db()?;
            let mut q = c
                .prepare("SELECT normalized_path,payload FROM documents WHERE source_id=?1")
                .map_err(err)?;
            let rows = q
                .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .map_err(err)?;
            for row in rows {
                let (path, text) = row.map_err(err)?;
                let value: Value = serde_json::from_str(&text).map_err(err)?;
                let key = value["path"].as_str().unwrap_or(&path).to_owned();
                known[id][key] = value;
            }
        }
        let request = json!({
            "jobId":run.id, "revision":run.revision, "sources":[source], "known":known,
            "force":rehash, "officialOnly":run.official_only, "officialPaths":{ (id):required_paths },
            "officialSeed":discovery_seed
        });
        let request_path = stage.join("request.json");
        write_json(&request_path, &request)?;
        let mut command = Command::new(run.executable);
        command.arg("--document-scan-worker").arg(request_path);
        let worker_result = run_bounded(command, run.timeout()?);
        let cache_deadline = Some(run.deadline.unwrap_or_else(|| Instant::now() + LOCK_WAIT));
        if let Err(error) = worker_result {
            let state = if error == "document_worker_timeout" {
                "timeout"
            } else {
                "error"
            };
            let failure = json!({"sourceId":id,"state":state,"error":error,"checkedAt":now()});
            self.record_scan_failure(id, run, &failure, discovery_seed.is_some())?;
            return Ok(failure);
        }
        let result = read_json(&stage.join("result.json"))?;
        if !Self::matches_scan(&result, id, run) {
            return Err("scan job mismatch".into());
        }
        if let Err(error) = self.ingest_scan_result_before(&result, &stage, cache_deadline, Some(ScanIngest {
            run, required_paths, rehashed: rehash, discovery_seed,
        })) {
            if error != "scan_config_conflict" && error != SCAN_BUSY {
                self.record_scan_failure(
                    id, run, &json!({"state":"error","error":error,"checkedAt":now()}), discovery_seed.is_some(),
                )?;
            }
            return Err(error);
        }
        let mut source = result["sources"][0].clone();
        if !run.official_only {
            if let Err(error) = self.record_observed_progress() {
                source["historyError"] = json!(error);
            }
        }
        Ok(source)
    }

    fn matches_scan(result: &Value, source_id: &str, run: &ScanRun<'_>) -> bool {
        result["jobId"] == run.id
            && result["revision"] == *run.revision
            && result["sources"].as_array().map(Vec::len) == Some(1)
            && result["sources"][0]["sourceId"] == source_id
    }

    pub fn ingest_scan_result(&self, v: Value, stage: &Path) -> Result<Value> {
        self.ingest_scan_result_before(&v, stage, None, None)?;
        self.record_observed_progress()?;
        Ok(v)
    }

    fn ingest_scan_result_before(
        &self,
        v: &Value,
        stage: &Path,
        deadline: Option<Instant>,
        observation: Option<ScanIngest<'_, '_>>,
    ) -> Result<()> {
        let cfg = self.get_document_config()?;
        if v["revision"] != cfg["revision"] {
            return Err("scan_config_conflict".into());
        }
        let _cache_lock = match deadline {
            Some(deadline) => wait_for_lock(self.engine.data_dir(), "cache", deadline),
            None => acquire(self.engine.data_dir(), "cache"),
        }?;
        let cache = self.engine.data_dir().join("document-cache");
        fs::create_dir_all(&cache).map_err(err)?;
        let mut cache_size = fs::read_dir(&cache)
            .map_err(err)?
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum::<u64>();
        let mut prepared = vec![];
        let mut checked_paths = Vec::new();
        let mut seen = HashSet::new();
        let mut staged_sizes = HashMap::new();
        for s in v["sources"].as_array().ok_or("invalid scan result")? {
            let sid = s["sourceId"].as_str().ok_or("missing source")?;
            let source = cfg["sources"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["sourceId"] == sid && x["enabled"] == true && x["archived"] != true)
                .ok_or("source unavailable")?;
            if !matches!(
                s["state"].as_str(),
                Some("online" | "partial" | "offline" | "denied" | "invalidRoot")
            ) {
                return Err("invalid source state".into());
            }
            let (discovery_byte_limit, _) = discovery_limits(source);
            let scan_byte_limit = if observation.as_ref().is_some_and(|scan| scan.run.official_only) {
                MAX_SCAN
            } else {
                discovery_byte_limit
            };
            let mut reported = HashMap::new();
            if let Some(scan) = &observation {
                if let Some(seed) = scan.discovery_seed {
                    let already_read = seed["bytesRead"].as_u64().unwrap_or(0);
                    if already_read > MAX_SCAN {
                        return Err("scan byte limit".into());
                    }
                    staged_sizes.insert(sid, already_read);
                }
                for entry in s["officialFiles"].as_array().into_iter().flatten() {
                    let path = entry["path"].as_str().ok_or("missing checked path")?;
                    let hash = entry["sha256"].as_str().ok_or("missing checked hash")?;
                    if scan.discovery_seed.is_some() || !scan.required_paths.iter().any(|item| item == path) || reported.insert(path, hash).is_some() {
                        return Err("unexpected official observation".into());
                    }
                }
            }
            for f in s["files"].as_array().ok_or("invalid scan files")? {
                let path = f["path"].as_str().ok_or("missing relative path")?;
                let relative = path.replace('\\', "/");
                let parsed_path = relative_path(&relative)?;
                if excluded(&parsed_path, source)
                    || !eligible_document(&parsed_path, &relative, source)
                {
                    return Err(format!("{path}: scan path outside source configuration"));
                }
                if !seen.insert((sid, relative.to_lowercase())) {
                    return Err("duplicate scan path".into());
                }
                let limit = source_file_limit(&relative, source);
                let size = f["bytes"].as_u64().ok_or("invalid bytes")?;
                if size > limit {
                    return Err(file_limit_error(path, size, limit));
                }
                let hash = f["sha256"].as_str().ok_or("missing hash")?;
                if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err("invalid hash".into());
                }
                if let Some(reported_hash) = reported.remove(path) {
                    if reported_hash != hash || f["unchanged"] == true {
                        return Err("official observation does not match staged file".into());
                    }
                    checked_paths.push(path.to_owned());
                } else if observation.as_ref().is_some_and(|scan| scan.run.official_only) {
                    return Err("unrelated file in official scan".into());
                }
                if let Some(scan) = &observation {
                    if let Some(seed) = scan.discovery_seed {
                        if scan.required_paths.iter().any(|item| item.eq_ignore_ascii_case(path))
                            && (f["unchanged"] != true || !seed["files"].as_array().is_some_and(|files| {
                                files.iter().any(|file| file["path"] == path && file["sha256"] == hash && file["bytes"] == size)
                            }))
                        {
                            return Err("discovery file does not match checked official file".into());
                        }
                    }
                }
                let target = cache.join(hash);
                if f["unchanged"] != true {
                    let file = fs::File::open(stage.join(hash)).map_err(err)?;
                    let actual = file.metadata().map_err(err)?.len();
                    if actual > limit {
                        return Err(file_limit_error(path, actual, limit));
                    }
                    if actual != size {
                        return Err(format!("{path}: scan length mismatch"));
                    }
                    let source_bytes = staged_sizes.entry(sid).or_insert(0);
                    if *source_bytes + actual > scan_byte_limit {
                        return Err(format!("{path}: scan byte limit"));
                    }
                    let bytes = read_bounded(file, limit.min(scan_byte_limit - *source_bytes)).map_err(err)?;
                    let read_size = bytes.len() as u64;
                    if read_size > limit {
                        let actual = fs::metadata(stage.join(hash))
                            .map_or(read_size, |meta| meta.len().max(read_size));
                        return Err(file_limit_error(path, actual, limit));
                    }
                    if read_size != size {
                        return Err(format!("{path}: scan length mismatch"));
                    }
                    if sha256(&bytes) != hash {
                        return Err(format!("{path}: scan hash mismatch"));
                    }
                    if std::str::from_utf8(&bytes).is_err() {
                        return Err(format!("{path}: invalid UTF-8"));
                    }
                    *source_bytes += read_size;
                    if !target.exists() {
                        if cache_size + read_size > MAX_CACHE {
                            return Err("document_cache_quota; retained evidence preserved".into());
                        }
                        let mut out = fs::OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&target)
                            .map_err(err)?;
                        if let Err(error) = out.write_all(&bytes).and_then(|_| out.sync_all()) {
                            drop(out);
                            let _ = fs::remove_file(&target);
                            return Err(err(error));
                        }
                        cache_size += read_size;
                    }
                } else if !target.is_file() {
                    return Err("unchanged cache missing".into());
                }
                let mut record = f.clone();
                if !observation.as_ref().is_some_and(|scan| scan.run.official_only) {
                    record["lastSeenAt"] = s["checkedAt"].clone();
                }
                prepared.push((sid, source, record, target, size));
            }
            if !reported.is_empty() {
                return Err("official observation missing staged file".into());
            }
        }
        let mut c = self.db()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        if super::store::config(&tx)?["revision"] != v["revision"] {
            return Err("scan_config_conflict".into());
        }
        for (sid, source, f, target, size) in prepared {
            let path = f["path"].as_str().unwrap();
            let normalized = path.replace('\\', "/").to_lowercase();
            let id: Option<String> = tx
                .query_row(
                    "SELECT document_id FROM documents WHERE source_id=?1 AND normalized_path=?2",
                    params![sid, normalized],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            let id = id.unwrap_or_else(|| Uuid::new_v4().to_string());
            tx.execute(
                "INSERT INTO documents VALUES(?1,?2,?3,?4)
                 ON CONFLICT(source_id,normalized_path) DO UPDATE SET payload=CASE
                    WHEN json_extract(excluded.payload,'$.lastSeenAt') IS NULL
                      AND json_extract(documents.payload,'$.lastSeenAt') IS NOT NULL
                      AND json_extract(excluded.payload,'$.sha256')=json_extract(documents.payload,'$.sha256')
                    THEN json_set(excluded.payload,'$.lastSeenAt',json_extract(documents.payload,'$.lastSeenAt'))
                    ELSE excluded.payload END",
                params![id,sid,normalized,f.to_string()],
            ).map_err(err)?;
            let hash = f["sha256"].as_str().unwrap();
            let body = read_verified_cache(&target, size, hash)
                .map_err(|error| format!("{path}: {error}"))?;
            let owner = if source["scope"] == "global" {
                let registry = self.engine.registry()?;
                let full = Path::new(source["root"].as_str().ok_or("source root missing")?)
                    .join(relative_path(path)?);
                let projects = super::parser::match_projects(
                    &full.to_string_lossy(),
                    &body,
                    registry["projects"].as_array().unwrap(),
                );
                if projects.len() == 1 {
                    Some(projects[0].clone())
                } else {
                    None
                }
            } else {
                None
            };
            let kind = if super::publish_files::generated(&body) {
                "generatedPublication"
            } else if path.ends_with(".json") {
                "structured"
            } else if path.to_lowercase().contains("handover") {
                "handover"
            } else {
                "document"
            };
            tx.execute(
                "INSERT OR IGNORE INTO document_versions VALUES(?1,?2,?3,?4,?5,?6,NULL,?7,?8)",
                params![
                    Uuid::new_v4().to_string(),
                    id,
                    hash,
                    target.to_string_lossy(),
                    size as i64,
                    now(),
                    kind,
                    json!({"sourceId":sid,"path":path,"crossCheckedProject":owner}).to_string()
                ],
            )
            .map_err(err)?;
            if let Some(project) = source["projectId"].as_str() {
                self.require_project(project)?;
                tx.execute("INSERT OR IGNORE INTO document_project_links VALUES(?1,?2,'source','accepted')",params![id,project]).map_err(err)?;
            } else if source["scope"] == "global" {
                tx.execute("UPDATE document_versions SET payload=json_set(payload,'$.crossCheckedProject',?1) WHERE document_id=?2 AND sha256=?3",
                    params![owner,id,hash]).map_err(err)?;
                tx.execute("UPDATE document_project_links SET review_state='rejected' WHERE document_id=?1 AND method='crossChecked' AND project_id IS NOT ?2",
                    params![id,owner]).map_err(err)?;
                if let Some(project) = owner {
                    tx.execute("INSERT INTO document_project_links VALUES(?1,?2,'crossChecked','accepted')
                        ON CONFLICT(document_id,project_id) DO UPDATE SET review_state='accepted' WHERE method='crossChecked'",
                        params![id,project]).map_err(err)?;
                }
            }
        }
        for s in v["sources"].as_array().unwrap() {
            let id = s["sourceId"].as_str().unwrap();
            if let Some(scan) = &observation {
                if scan.discovery_seed.is_none() {
                    Self::store_official_observation(&tx, id, scan.run, s, &checked_paths)?;
                }
                if !scan.run.official_only {
                    Self::update_source_state(&tx, id, s, scan.rehashed)?;
                }
            } else {
                Self::update_source_state(&tx, id, s, false)?;
            }
        }
        tx.commit().map_err(err)?;
        Ok(())
    }

    fn store_official_observation(
        db: &Connection,
        id: &str,
        run: &ScanRun<'_>,
        source: &Value,
        checked_paths: &[String],
    ) -> Result<()> {
        let revision = run.revision.as_i64().ok_or("invalid document config revision")?;
        let checked_at = source["checkedAt"].as_str().ok_or("scan timestamp missing")?;
        if let Some((project, basis)) = run.basis_scope {
            official_observations::record_basis_source(
                db, id, run.id, revision, checked_at, checked_paths, project, basis,
            )
        } else {
            official_observations::record_source(db, id, run.id, revision, checked_at, checked_paths)
        }
    }

    fn record_scan_failure(
        &self,
        id: &str,
        run: &ScanRun<'_>,
        failure: &Value,
        discovery_after_official: bool,
    ) -> Result<()> {
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate).map_err(err)?;
        if super::store::config(&tx)?["revision"] != *run.revision {
            return Err("scan_config_conflict".into());
        }
        if !discovery_after_official {
            Self::store_official_observation(&tx, id, run, failure, &[])?;
        }
        if !run.official_only {
            Self::update_source_state(&tx, id, failure, false)?;
        }
        tx.commit().map_err(err)
    }

    fn update_source_state(
        c: &Connection,
        id: &str,
        value: &Value,
        rehashed: bool,
    ) -> Result<()> {
        let old: Option<String> = c
            .query_row(
                "SELECT payload FROM document_scan_state WHERE source_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let mut state: Value = old
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(err)?
            .unwrap_or(json!({"sourceId":id}));
        state["state"] = value["state"].clone();
        state["checkedAt"] = value["checkedAt"].clone();
        state["errors"] = value.get("errors").cloned().unwrap_or_else(|| json!([value["error"]]));
        state["problems"] = value["problems"].clone();
        state["problemCount"] = value["problemCount"].clone();
        state["problemCounts"] = value["problemCounts"].clone();
        if value["publication"].is_object() {
            state["publication"] = value["publication"].clone();
        }
        if value["state"] == "online" {
            state["lastSuccessAt"] = value["checkedAt"].clone();
            state["failures"] = json!(0);
            if let Some(fields) = state.as_object_mut() {
                fields.remove("nextRetryAt");
            }
        } else {
            let n = state["failures"].as_u64().unwrap_or(0) + 1;
            state["failures"] = json!(n);
            state["nextRetryAt"] = json!((chrono::Utc::now()
                + chrono::Duration::seconds([30, 60, 120, 300][(n as usize - 1).min(3)]))
                .to_rfc3339());
        }
        if rehashed {
            state["lastHashAt"] = json!(now());
        }
        c.execute("INSERT INTO document_scan_state VALUES(?1,?2) ON CONFLICT(source_id) DO UPDATE SET payload=excluded.payload",params![id,state.to_string()]).map_err(err)?;
        Ok(())
    }
    pub fn source_states(&self) -> Result<Value> {
        let c = self.db()?;
        c.execute_batch("CREATE TABLE IF NOT EXISTS document_scan_state(source_id TEXT PRIMARY KEY REFERENCES document_sources(source_id) ON DELETE RESTRICT,payload TEXT NOT NULL)").map_err(err)?;
        let mut q = c
            .prepare("SELECT payload FROM document_scan_state")
            .map_err(err)?;
        let rows = q
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .map(|v| serde_json::from_str::<Value>(&v.map_err(err)?).map_err(err))
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"sources":rows}))
    }
    pub fn list_project_documents(&self, project: &str, page: u32) -> Result<Value> {
        self.require_project(project)?;
        let c = self.db()?;
        let mut q=c.prepare("SELECT v.version_id,v.document_id,d.source_id,json_extract(v.payload,'$.path'),v.sha256,v.bytes,v.captured_at,v.kind FROM document_versions v JOIN documents d USING(document_id) JOIN document_project_links l USING(document_id) WHERE l.project_id=?1 AND l.review_state='accepted' AND (l.method!='crossChecked' OR json_extract(v.payload,'$.crossCheckedProject')=l.project_id) ORDER BY (v.sha256=json_extract(d.payload,'$.sha256')) DESC,v.captured_at DESC,v.version_id LIMIT 100 OFFSET ?2").map_err(err)?;
        let rows=q.query_map(params![project,i64::from(page)*100],|r|Ok(json!({"versionId":r.get::<_,String>(0)?,"documentId":r.get::<_,String>(1)?,"sourceId":r.get::<_,String>(2)?,"path":r.get::<_,String>(3)?,"sha256":r.get::<_,String>(4)?,"bytes":r.get::<_,i64>(5)?,"capturedAt":r.get::<_,String>(6)?,"kind":r.get::<_,String>(7)?}))).map_err(err)?.collect::<std::result::Result<Vec<_>,_>>().map_err(err)?;
        Ok(json!({"documents":rows,"page":page,"pageSize":100}))
    }
    pub fn read_document_version(&self, id: &str, start: usize, limit: usize) -> Result<Value> {
        if start == 0 || limit == 0 || limit > 1000 {
            return Err("invalid line range".into());
        }
        let (hash, text) = self.read_cached_document(id)?;
        let lines = text.lines();
        let total_lines = lines.clone().count();
        let mut excerpt = String::new();
        for (index, line) in lines.skip(start - 1).take(limit).enumerate() {
            if excerpt.len() + usize::from(index != 0) + line.len() > MAX_FILE as usize {
                return Err("document excerpt byte limit; request fewer lines".into());
            }
            if index != 0 {
                excerpt.push('\n');
            }
            excerpt.push_str(line);
        }
        Ok(json!({"versionId":id,"sha256":hash,"start":start,"totalLines":total_lines,"text":excerpt}))
    }

    pub(super) fn read_cached_document(&self, id: &str) -> Result<(String, String)> {
        let c = self.db()?;
        let (hash, path, size): (String, String, i64) = c
            .query_row(
                "SELECT sha256,cache_path,bytes FROM document_versions WHERE version_id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(err)?;
        let size = u64::try_from(size).map_err(|_| "document cache length mismatch")?;
        let mut text = read_verified_cache(Path::new(&path), size, &hash)?;
        let bom_length = text.len() - text.trim_start_matches('\u{feff}').len();
        if bom_length != 0 {
            text.drain(..bom_length);
        }
        Ok((hash, text))
    }
}
