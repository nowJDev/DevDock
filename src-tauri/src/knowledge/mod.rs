// 프로젝트 문서와 진행 근거를 기존 엔진에 연결한다.
mod auto_refresh;
pub mod commands;
mod daily_history;
pub mod history;
pub mod jobs;
pub mod models;
pub mod nas_folder;
mod official_observations;
pub mod parser;
pub mod progress;
pub mod publish_files;
pub mod publisher;
mod refresh_ack;
mod refresh_changes;
mod refresh_cutover;
pub(crate) mod refresh_run;
mod reviewed_refresh;
pub mod report_ipc;
mod report_picker;
mod resume_documents;
pub mod report_worker;
pub mod reports;
pub mod scanner;
pub(crate) mod store;
use crate::service::Engine;
use rusqlite::Connection;
use serde_json::Value;
pub type Result<T> = std::result::Result<T, String>;
pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub(crate) fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
type ReferenceCacheWaitObserver = std::sync::Arc<dyn Fn(&str, bool) + Send + Sync>;

#[derive(Clone)]
pub struct KnowledgeService {
    pub(crate) engine: Engine,
    worker: Option<std::path::PathBuf>,
    reference_cache_wait: Option<ReferenceCacheWaitObserver>,
}
impl KnowledgeService {
    pub(crate) fn new(engine: Engine) -> Self {
        Self {
            engine,
            worker: None,
            reference_cache_wait: None,
        }
    }
    pub fn with_worker_executable(mut self, path: std::path::PathBuf) -> Self {
        self.worker = Some(path);
        self
    }
    pub fn with_reference_cache_wait(
        mut self,
        observer: impl Fn(&str, bool) + Send + Sync + 'static,
    ) -> Self {
        self.reference_cache_wait = Some(std::sync::Arc::new(observer));
        self
    }
    pub(crate) fn worker_executable(&self) -> Result<std::path::PathBuf> {
        self.worker
            .clone()
            .map(Ok)
            .unwrap_or_else(|| std::env::current_exe().map_err(err))
    }
    pub(crate) fn db(&self) -> Result<Connection> {
        self.engine.db()
    }
    pub(crate) fn require_project(&self, id: &str) -> Result<()> {
        if !self.engine.registry()?["projects"]
            .as_array()
            .is_some_and(|ps| ps.iter().any(|p| p["id"] == id && p["archived"] != true))
        {
            return Err("project unavailable".into());
        }
        Ok(())
    }
    pub fn get_document_config(&self) -> Result<Value> {
        store::config(&self.db()?)
    }
}
