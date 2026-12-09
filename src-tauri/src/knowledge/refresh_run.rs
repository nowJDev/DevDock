// 수동 프로젝트 갱신의 두 단계 사이에 검증된 실행 범위를 유지한다.
use super::{err, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

const PLAN_TTL: Duration = Duration::from_secs(120);

pub(super) struct ReferencePlan {
    pub(super) run_id: String,
    pub(super) project_id: Option<String>,
    pub(super) revision: i64,
    pub(super) registry_revision: u64,
    pub(super) source_ids: Vec<String>,
    pub(super) source_filter: Option<Vec<String>>,
    pub(super) metadata: HashMap<String, Value>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Running,
    AwaitingReferences(Instant, ReferencePlan),
}

#[derive(Default)]
pub(crate) struct ProjectRefreshState(Mutex<State>);

impl ProjectRefreshState {
    fn expire(state: &mut State) {
        if matches!(state, State::AwaitingReferences(at, _) if at.elapsed() >= PLAN_TTL) {
            *state = State::Idle;
        }
    }

    pub(super) fn start(&self) -> Result<RefreshPermit<'_>> {
        let mut state = self.0.lock().map_err(err)?;
        Self::expire(&mut state);
        if !matches!(*state, State::Idle) {
            return Err("project_refresh_running".into());
        }
        *state = State::Running;
        Ok(RefreshPermit {
            state: self,
            active: true,
        })
    }

    pub(super) fn resume(&self, run_id: &str) -> Result<(RefreshPermit<'_>, ReferencePlan)> {
        let mut state = self.0.lock().map_err(err)?;
        Self::expire(&mut state);
        if !matches!(&*state, State::AwaitingReferences(_, plan) if plan.run_id == run_id) {
            return Err("project_refresh_plan_unavailable".into());
        }
        let State::AwaitingReferences(_, plan) = std::mem::replace(&mut *state, State::Running)
        else {
            unreachable!("reference plan was verified under the same lock")
        };
        Ok((
            RefreshPermit {
                state: self,
                active: true,
            },
            plan,
        ))
    }
}

pub(super) struct RefreshPermit<'a> {
    state: &'a ProjectRefreshState,
    active: bool,
}

impl RefreshPermit<'_> {
    pub(super) fn save_reference_plan(mut self, plan: ReferencePlan) -> Result<()> {
        *self.state.0.lock().map_err(err)? = State::AwaitingReferences(Instant::now(), plan);
        self.active = false;
        Ok(())
    }
}

impl Drop for RefreshPermit<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if let Ok(mut state) = self.state.0.lock() {
            if matches!(*state, State::Running) {
                *state = State::Idle;
            }
        }
    }
}
