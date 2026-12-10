// 안전 모드와 데스크톱 명령의 실행 경계를 관리한다.
pub fn verification_mode(debug: bool, safe: bool) -> bool {
    debug || safe
}
use std::{
    ffi::OsString,
    path::PathBuf,
    sync::{Condvar, Mutex},
    time::Duration,
};
pub fn data_directory(
    override_dir: Option<OsString>,
    local_app_data: Option<OsString>,
) -> Result<PathBuf, String> {
    override_dir
        .map(PathBuf::from)
        .or_else(|| local_app_data.map(|p| PathBuf::from(p).join("DevDock")))
        .ok_or_else(|| "data directory unavailable".into())
}
pub fn data_directory_from_env() -> Result<PathBuf, String> {
    data_directory(
        std::env::var_os("DEVDOCK_DATA_DIR"),
        std::env::var_os("LOCALAPPDATA"),
    )
}
#[derive(Default)]
pub struct PollGate {
    held: Mutex<bool>,
    released: Condvar,
}
pub struct PollGuard<'a>(&'a PollGate);
impl PollGate {
    pub fn try_acquire(&self) -> Option<PollGuard<'_>> {
        let mut held = self.held.try_lock().ok()?;
        self.take(&mut held)
    }
    pub fn acquire_for(&self, wait: Duration) -> Option<PollGuard<'_>> {
        let held = self.held.lock().ok()?;
        let (mut held, _) = self.released.wait_timeout_while(held, wait, |held| *held).ok()?;
        self.take(&mut held)
    }
    fn take(&self, held: &mut bool) -> Option<PollGuard<'_>> {
        if *held {
            return None;
        }
        *held = true;
        Some(PollGuard(self))
    }
}
impl Drop for PollGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut held) = self.0.held.lock() {
            *held = false;
            self.0.released.notify_one();
        }
    }
}
pub fn checkout_prompt_allowed(snapshot: &serde_json::Value, date: &str) -> bool {
    snapshot["attendance"]["runs"]
        .as_array()
        .is_some_and(|runs| {
            !runs
                .iter()
                .any(|run| run["date"] == date && run["action"] == "checkOut")
        })
}
pub fn claim_ready_prompt(
    engine: &crate::service::Engine,
    safe: bool,
    ready: bool,
    date: &str,
) -> Result<bool, String> {
    if safe || !ready {
        return Ok(false);
    }
    engine.claim_prompt(date)
}
pub fn claim_ready_checkin_prompt(
    engine: &crate::service::Engine,
    safe: bool,
    ready: bool,
    schedule: &serde_json::Value,
) -> Result<bool, String> {
    if safe || !ready || schedule["checkIn"] != true {
        return Ok(false);
    }
    engine.claim_checkin_prompt(schedule["date"].as_str().ok_or("invalid schedule date")?)
}
pub fn maintenance_worker(mut run: impl FnMut(), mut wait: impl FnMut() -> bool) {
    loop {
        run();
        if !wait() {
            break;
        }
    }
}
pub fn daemon_sources(registry: &serde_json::Value) -> Result<Vec<&'static str>, String> {
    let monitors = registry["monitors"]
        .as_array()
        .ok_or("invalid monitor registry")?;
    Ok(["A", "B"]
        .into_iter()
        .filter(|id| {
            monitors.iter().any(|m| {
                m["kind"] == "daemon"
                    && m["enabled"] == true
                    && m["archived"] != true
                    && m["source"] == *id
            })
        })
        .collect())
}
pub fn observe_daemons(
    registry: Result<serde_json::Value, String>,
    observe: impl Fn(&str) -> serde_json::Value + Sync,
) -> Vec<serde_json::Value> {
    let selected = registry.and_then(|r| daemon_sources(&r));
    std::thread::scope(|scope| {
        let jobs: Vec<_> = ["A", "B"]
            .into_iter()
            .map(|id| {
                if selected.as_ref().is_ok_and(|ids| ids.contains(&id)) {
                    let observe = &observe;
                    Some(scope.spawn(move || observe(id)))
                } else {
                    None
                }
            })
            .collect();
        jobs.into_iter()
            .zip(["A", "B"])
            .map(|(job, id)| match job {
                Some(job) => job.join().unwrap_or_else(|_| {
                    crate::daemon::observation_from_error(id, "관측을 확인할 수 없습니다.")
                }),
                None => crate::daemon::observation_from_error(
                    id,
                    if selected.is_err() {
                        "데몬 등록 정보를 확인할 수 없습니다."
                    } else {
                        "활성 데몬 모니터가 없습니다."
                    },
                ),
            })
            .collect()
    })
}
pub fn apply_autostart_change(
    safe: bool,
    old: &serde_json::Value,
    new: &serde_json::Value,
    apply: &mut impl FnMut(bool) -> Result<(), String>,
) -> Result<(), String> {
    let old = old["autostartEnabled"]
        .as_bool()
        .ok_or("invalid previous autostart")?;
    let new = new["autostartEnabled"]
        .as_bool()
        .ok_or("invalid autostart")?;
    if old != new {
        if safe {
            return Err("검증 모드에서는 자동 시작을 변경하지 않습니다.".into());
        }
        apply(new)?;
    }
    Ok(())
}
pub fn save_settings_with_startup(
    engine: &crate::service::Engine,
    settings: serde_json::Value,
    safe: bool,
    mut apply: impl FnMut(bool) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    engine.save_settings_with(settings, |old, new| {
        apply_autostart_change(safe, old, new, &mut apply)
    })
}
pub fn checkout_response(
    date: &str,
    answer: bool,
    now: &str,
    resolve: impl FnOnce(&str, bool, &str) -> Result<serde_json::Value, String>,
    action: &mut impl FnMut() -> Result<serde_json::Value, String>,
) -> Result<serde_json::Value, String> {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| "invalid prompt date")?;
    chrono::NaiveDate::parse_from_str(now, "%Y-%m-%d").map_err(|_| "invalid current date")?;
    let result = resolve(date, answer, now)?;
    if result["date"] != date || !result["expired"].is_boolean() || !result["answer"].is_boolean() {
        return Err("invalid prompt response".into());
    }
    Ok(run_confirmed_attendance(
        result,
        date == now && answer,
        action,
    ))
}
pub fn checkin_response(
    engine: &crate::service::Engine,
    safe: bool,
    date: &str,
    answer: bool,
    now: &str,
    action: &mut impl FnMut() -> Result<serde_json::Value, String>,
) -> Result<serde_json::Value, String> {
    if safe {
        return Err("검증 모드에서는 출근 처리를 실행하지 않습니다.".into());
    }
    let result = engine.resolve_checkin_prompt_at(date, answer, now)?;
    Ok(run_confirmed_attendance(result, answer, action))
}
fn run_confirmed_attendance(
    mut result: serde_json::Value,
    allowed: bool,
    action: &mut impl FnMut() -> Result<serde_json::Value, String>,
) -> serde_json::Value {
    if allowed && result["answer"] == true && result["expired"] == false {
        if let Err(error) = action() {
            result["attendanceError"] = serde_json::Value::String(error);
        }
    }
    result
}
#[cfg(feature = "desktop")]
pub mod desktop {
    use crate::{
        daemon,
        refresh_log::{self, RefreshLog},
        service::Engine,
        smartone,
    };
    use chrono::{DateTime, Local};
    use serde_json::{json, Value};
    use std::{
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        time::Duration,
    };
    use tauri::{AppHandle, Emitter, Manager, State};
    #[derive(Clone)]
    pub struct Runtime {
        pub engine: Engine,
        pub safe: bool,
        pub running: Arc<AtomicBool>,
        pub bridge: PathBuf,
        pub poll_gate: Arc<super::PollGate>,
        pub ui_ready: Arc<AtomicBool>,
    }
    impl Runtime {
        pub fn attendance(&self, action: &str) -> Result<Value, String> {
            self.attendance_for_date(action, None)
        }
        fn check_prompt_window(
            &self,
            action: &str,
            date: &str,
            now: &DateTime<Local>,
        ) -> Result<(), String> {
            if action == "checkIn" {
                let schedule = self.engine.evaluate_schedule(&now.to_rfc3339())?;
                if schedule["date"] != date || schedule["checkIn"] != true {
                    return Err("출근 알림이 만료되었습니다.".into());
                }
            } else if date != now.date_naive().to_string() {
                return Err("퇴근 알림 날짜가 만료되었습니다.".into());
            }
            Ok(())
        }
        fn attendance_for_date(
            &self,
            action: &str,
            expected_date: Option<&str>,
        ) -> Result<Value, String> {
            if self.safe {
                return Err("검증 모드에서는 근태를 실행하지 않습니다.".into());
            }
            if !["checkIn", "checkOut"].contains(&action) {
                return Err("invalid action".into());
            }
            let settings = self.engine.settings()?;
            let script = settings["smartoneScript"].as_str().unwrap_or("");
            if script.is_empty() || !PathBuf::from(script).is_file() || !self.bridge.is_file() {
                return Err("스마트원 스크립트가 설정되지 않았습니다.".into());
            }
            if self
                .running
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return Err("근태 처리 중입니다.".into());
            }
            let result = (|| {
                let now = Local::now();
                let date = now.date_naive().to_string();
                if let Some(expected) = expected_date {
                    self.check_prompt_window(action, expected, &now)?;
                }
                let id = self
                    .engine
                    .claim_run(&date, action)?
                    .ok_or("오늘 이미 처리했거나 확인이 필요합니다.")?;
                if let Some(expected) = expected_date {
                    if let Err(message) = self.check_prompt_window(action, expected, &Local::now())
                    {
                        let refused = self
                            .engine
                            .finish_run(&id, json!({"state":"refused","message":message}))?;
                        return if action == "checkIn" {
                            Err(message)
                        } else {
                            Ok(refused)
                        };
                    }
                }
                let result = smartone::execute(
                    PathBuf::from(script).as_path(),
                    &self.bridge,
                    action,
                )
                .unwrap_or_else(
                    |_| json!({"state":"uncertain","message":"실행 결과를 확인할 수 없습니다."}),
                );
                self.engine.finish_run(&id, result)
            })();
            self.running.store(false, Ordering::SeqCst);
            result
        }
    }
    fn changed(app: &AppHandle) {
        let _ = app.emit("dashboard-updated", ());
    }
    fn update_daemon_tooltip(app: &AppHandle, daemons: &Value) {
        if let Some(tray) = app.tray_by_id("devdock") {
            let state = |i: usize| daemons[i]["activityState"].as_str().unwrap_or("unknown");
            let _ = tray.set_tooltip(Some(format!("DevDock · A: {} · B: {}", state(0), state(1))));
        }
    }
    async fn blocking<F>(f: F) -> Result<Value, String>
    where
        F: FnOnce() -> Result<Value, String> + Send + 'static,
    {
        tauri::async_runtime::spawn_blocking(f)
            .await
            .map_err(|e| e.to_string())?
    }
    #[tauri::command]
    pub async fn knowledge_command(
        app: AppHandle,
        s: State<'_, Runtime>,
        operation: Value,
        cache_wait_request_id: Option<String>,
    ) -> Result<Value, String> {
        let r = s.inner().clone();
        let read_only = crate::knowledge::commands::read_only(&operation);
        let request_id = cache_wait_request_id
            .filter(|_| operation["command"] == "finish_project_refresh_references")
            .and_then(|id| uuid::Uuid::parse_str(&id).ok());
        let events = app.clone();
        let value = blocking(move || {
            let mut knowledge = r.engine.knowledge();
            if let Some(request_id) = request_id {
                let request_id = request_id.to_string();
                knowledge = knowledge.with_reference_cache_wait(move |source_id, waiting| {
                    let _ = events.emit("reference-cache-wait", json!({
                        "requestId":request_id, "sourceId":source_id, "waiting":waiting
                    }));
                });
            }
            knowledge.execute_command(operation, false, r.safe)
        })
        .await?;
        if !read_only {
            changed(&app);
        }
        Ok(value)
    }
    #[tauri::command]
    pub async fn get_snapshot(app: AppHandle, s: State<'_, Runtime>) -> Result<Value, String> {
        let r = s.inner().clone();
        let snapshot = blocking(move || {
            let mut v = r.engine.snapshot()?;
            v["verificationMode"] = json!(r.safe);
            Ok(v)
        })
        .await?;
        update_daemon_tooltip(&app, &snapshot["daemons"]);
        Ok(snapshot)
    }
    #[tauri::command]
    pub async fn get_registry(s: State<'_, Runtime>) -> Result<Value, String> {
        let e = s.engine.clone();
        blocking(move || e.registry()).await
    }
    #[tauri::command]
    pub async fn check_project_git(
        s: State<'_, Runtime>,
        project_id: String,
        remote: bool,
    ) -> Result<Value, String> {
        static CHECKS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
        let permit = CHECKS.acquire().await.map_err(|e| e.to_string())?;
        let engine = s.engine.clone();
        blocking(move || {
            let _permit = permit;
            let registry = engine
                .registry()
                .map_err(|_| "프로젝트 등록 정보를 읽을 수 없습니다.".to_owned())?;
            let root = registry["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|project| project["id"] == project_id && project["archived"] != true)
                .and_then(|project| project["root"].as_str())
                .map(std::path::Path::new)
                .filter(|root| root.is_absolute());
            Ok(match root {
                Some(root) => crate::project_git::inspect(root, remote),
                None => crate::project_git::unavailable("등록된 프로젝트 작업 폴더가 없습니다."),
            })
        })
        .await
    }
    #[tauri::command]
    pub async fn mutate_registry(
        app: AppHandle,
        s: State<'_, Runtime>,
        operation: Value,
        expected_revision: Option<u64>,
    ) -> Result<Value, String> {
        let e = s.engine.clone();
        let v = blocking(move || e.mutate(operation, expected_revision)).await?;
        changed(&app);
        Ok(v)
    }
    #[tauri::command]
    pub async fn save_settings(
        app: AppHandle,
        s: State<'_, Runtime>,
        settings: Value,
    ) -> Result<Value, String> {
        let r = s.inner().clone();
        let v = blocking(move || {
            super::save_settings_with_startup(&r.engine, settings, r.safe, set_startup_entry)
        })
        .await?;
        changed(&app);
        Ok(v)
    }
    #[tauri::command]
    pub async fn get_history(
        s: State<'_, Runtime>,
        monitor_id: String,
        hours: u32,
    ) -> Result<Value, String> {
        let e = s.engine.clone();
        blocking(move || e.history(&monitor_id, hours)).await
    }
    #[tauri::command]
    pub async fn run_attendance(
        app: AppHandle,
        s: State<'_, Runtime>,
        action: String,
    ) -> Result<Value, String> {
        let r = s.inner().clone();
        let v = blocking(move || r.attendance(&action)).await?;
        changed(&app);
        Ok(v)
    }
    #[tauri::command]
    pub async fn answer_checkin(
        app: AppHandle,
        s: State<'_, Runtime>,
        answer: bool,
        prompt_date: String,
    ) -> Result<Value, String> {
        let r = s.inner().clone();
        let v = blocking(move || {
            super::checkin_response(
                &r.engine,
                r.safe,
                &prompt_date,
                answer,
                &Local::now().to_rfc3339(),
                &mut || r.attendance_for_date("checkIn", Some(&prompt_date)),
            )
        })
        .await?;
        changed(&app);
        Ok(v)
    }
    #[tauri::command]
    pub async fn answer_checkout(
        app: AppHandle,
        s: State<'_, Runtime>,
        answer: bool,
        prompt_date: String,
    ) -> Result<Value, String> {
        let r = s.inner().clone();
        let v = blocking(move || {
            if r.safe {
                return Err("검증 모드에서는 퇴근 처리를 실행하지 않습니다.".into());
            }
            let today = Local::now().date_naive().to_string();
            super::checkout_response(
                &prompt_date,
                answer,
                &today,
                |date, answer, current| r.engine.resolve_prompt_at(date, answer, current),
                &mut || r.attendance_for_date("checkOut", Some(&prompt_date)),
            )
        })
        .await?;
        changed(&app);
        Ok(v)
    }
    #[cfg(windows)]
    fn set_startup_entry(enabled: bool) -> Result<(), String> {
        use windows_sys::Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
            System::Registry::{
                RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY_CURRENT_USER,
                KEY_SET_VALUE, REG_SZ,
            },
        };
        let path: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Run"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let name: Vec<u16> = "DevDock".encode_utf16().chain(Some(0)).collect();
        let mut key = std::ptr::null_mut();
        let open =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_SET_VALUE, &mut key) };
        if open == ERROR_FILE_NOT_FOUND && !enabled {
            return Ok(());
        }
        if open != ERROR_SUCCESS {
            return Err(format!("자동 시작 열기 실패 ({open})"));
        }
        let result = if enabled {
            let exe = match std::env::current_exe() {
                Ok(p) => p,
                Err(e) => {
                    unsafe {
                        RegCloseKey(key);
                    };
                    return Err(e.to_string());
                }
            };
            let command: Vec<u16> = format!("\"{}\" --background", exe.display())
                .encode_utf16()
                .chain(Some(0))
                .collect();
            unsafe {
                RegSetValueExW(
                    key,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                )
            }
        } else {
            unsafe { RegDeleteValueW(key, name.as_ptr()) }
        };
        unsafe {
            RegCloseKey(key);
        }
        if result == ERROR_SUCCESS || (!enabled && result == ERROR_FILE_NOT_FOUND) {
            Ok(())
        } else {
            Err(format!("자동 시작 설정 실패 ({result})"))
        }
    }
    #[cfg(not(windows))]
    fn set_startup_entry(_enabled: bool) -> Result<(), String> {
        Err("자동 시작은 Windows에서만 지원합니다.".into())
    }
    #[tauri::command]
    pub async fn set_autostart(
        app: AppHandle,
        s: State<'_, Runtime>,
        enabled: bool,
    ) -> Result<Value, String> {
        let r = s.inner().clone();
        let v = blocking(move || {
            let mut settings = r.engine.settings()?;
            settings["autostartEnabled"] = json!(enabled);
            super::save_settings_with_startup(&r.engine, settings, r.safe, set_startup_entry)
        })
        .await?;
        changed(&app);
        Ok(v)
    }
    #[tauri::command]
    pub fn frontend_ready(s: State<'_, Runtime>) {
        s.ui_ready.store(true, Ordering::Release);
    }
    #[tauri::command]
    pub async fn write_refresh_log(s: State<'_, Runtime>, report: RefreshLog) -> Result<(), String> {
        let engine = s.engine.clone();
        blocking(move || {
            refresh_log::append(engine.data_dir(), report).map_err(|error| error.to_string())?;
            Ok(Value::Null)
        })
        .await?;
        Ok(())
    }
    #[tauri::command]
    pub async fn refresh_now(app: AppHandle, s: State<'_, Runtime>) -> Result<Value, String> {
        let r = s.inner().clone();
        let v = blocking(move || {
            let Some(_guard) = r.poll_gate.acquire_for(Duration::from_secs(5)) else {
                return Ok(json!({"pollState": "delayed"}));
            };
            let mut issues = poll(&r);
            let mut result = json!({"pollState": "completed"});
            match r.engine.daemon_view() {
                Ok(view) => result["daemonView"] = view,
                Err(error) => issues.push(json!({"category":"daemon","state":"viewReadFailed",
                    "message":format!("데몬 상태를 읽지 못했습니다. {error}")})),
            }
            result["daemonIssues"] = json!(issues);
            Ok(result)
        })
        .await?;
        if let Some(view) = v.get("daemonView") {
            update_daemon_tooltip(&app, &view["daemons"]);
        }
        changed(&app);
        Ok(v)
    }
    fn poll(r: &Runtime) -> Vec<Value> {
        let cli = daemon::locate_cli();
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let observations = super::observe_daemons(r.engine.registry(), |id| match (&cli, &home) {
            (Some(c), Some(h)) => daemon::observe(
                id,
                c,
                &h.join(if id == "A" { ".codex" } else { ".codex-B" }),
            ),
            _ => daemon::observation_from_error(id, "Codex CLI 또는 사용자 홈을 찾지 못했습니다."),
        });
        let current = r.engine.registry().and_then(|v| super::daemon_sources(&v));
        let mut issues = Vec::new();
        if current.is_err() {
            issues.push(json!({"category":"daemon","state":"registryFailed",
                "message":"데몬 등록 정보를 확인할 수 없습니다."}));
        }
        for mut observation in observations {
            let id = observation["id"].as_str().unwrap_or("").to_owned();
            if current.as_ref().is_ok_and(|ids| ids.contains(&id.as_str())) {
                let transport = observation["transportState"].as_str().unwrap_or("unknown");
                if transport != "healthy" {
                    let message = if transport == "slow" {
                        Some("데몬 상태 응답이 지연됐습니다.")
                    } else {
                        observation["reason"].as_str()
                    };
                    issues.push(json!({"category":"daemon","state":transport,"daemonId":id,
                        "message":message,"latencyMs":observation["latencyMs"]}));
                }
                if observation["activityState"] == "failed" {
                    issues.push(json!({"category":"daemon","state":"failed","daemonId":id,
                        "message":"데몬이 작업 실패를 보고했습니다."}));
                }
            } else {
                observation = daemon::observation_from_error(
                    &id,
                    if current.is_err() {
                        "데몬 등록 정보를 확인할 수 없습니다."
                    } else {
                        "활성 데몬 모니터가 없습니다."
                    },
                );
            }
            if let Err(error) = r.engine.record_observation(observation) {
                issues.push(json!({"category":"daemon","state":"observationWriteFailed",
                    "daemonId":id,"message":error}));
            }
        }
        issues
    }
    pub async fn refresh_background(app: AppHandle, r: Runtime) -> Result<(), String> {
        let result = blocking(move || {
            let entries = match r.poll_gate.try_acquire() {
                Some(_guard) => poll(&r),
                None => vec![json!({
                    "category":"daemon","state":"delayed","message":"다른 데몬 확인 작업이 진행 중입니다."
                })],
            };
            let report = RefreshLog {
                run_id: None,
                project_id: None,
                source_ids: None,
                basis_id: None,
                observation_id: None,
                screen_ready_ms: None,
                entries,
                stages: vec![],
                document_timings: vec![],
            };
            refresh_log::append(r.engine.data_dir(), report).map_err(|error| error.to_string())?;
            Ok(Value::Null)
        })
        .await;
        changed(&app);
        result.map(|_| ())
    }
    pub fn background(app: AppHandle, r: Runtime) {
        let maintenance_engine = r.engine.clone();
        std::thread::spawn(move || {
            super::maintenance_worker(
                || {
                    let _ = maintenance_engine.maintain_history(&Local::now().to_rfc3339());
                    let _ = maintenance_engine.knowledge().cleanup_document_cache();
                },
                || {
                    std::thread::sleep(Duration::from_secs(3600));
                    true
                },
            )
        });
        std::thread::spawn(move || loop {
            let tick = std::time::Instant::now();
            if !r.safe {
                if let Ok(s) = r.engine.evaluate_schedule(&Local::now().to_rfc3339()) {
                    let date = s["date"].as_str().unwrap_or("");
                    if let Some(w) = app.get_webview_window("main").filter(|_| {
                        super::claim_ready_checkin_prompt(
                            &r.engine,
                            r.safe,
                            r.ui_ready.load(Ordering::Acquire),
                            &s,
                        )
                        .unwrap_or(false)
                    }) {
                        let _ = w.unminimize();
                        let _ = w.show();
                        let _ = w.set_focus();
                        let _ = app.emit("checkin-prompt", json!({"date":date}));
                    }
                    if s["checkoutPrompt"] == true
                        && super::claim_ready_prompt(
                            &r.engine,
                            r.safe,
                            r.ui_ready.load(Ordering::Acquire),
                            date,
                        )
                        .unwrap_or(false)
                    {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                        let _ = app.emit("checkout-prompt", json!({"date":date}));
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(5).saturating_sub(tick.elapsed()));
        });
    }
}
