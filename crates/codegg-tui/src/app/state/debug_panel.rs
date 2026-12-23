//! Cached daemon projection and request fences for the Debug panel.

use std::collections::BTreeMap;
use std::time::Duration;

use codegg_protocol::debug::{
    DebugAdapterDto, DebugBreakpointDto, DebugConfigurationDto, DebugControlActionDto,
    DebugEvaluateContextDto, DebugLaunchKindDto, DebugOperationDto, DebugResultDto, DebugScopeDto,
    DebugSessionDto, DebugSessionStateDto, DebugStackFrameDto, DebugThreadDto, DebugVariableDto,
};

pub const DEBUG_PANEL_REFRESH_INTERVAL: Duration = Duration::from_millis(1000);
const MAX_NOTICE_CHARS: usize = 240;
const MAX_WATCHES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugWatch {
    pub expression: String,
    pub value: Option<String>,
    pub type_name: Option<String>,
    pub variables_reference: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugPanelIntent {
    Refresh,
    Request(DebugOperationDto),
    Launch {
        kind: DebugLaunchKindDto,
        label: Option<String>,
    },
    SelectSession(String),
    SelectThread(i64),
    SelectFrame(i64),
    AddWatch(String),
    RemoveWatch(usize),
    Close,
}

/// Cached projections only; debuggee facts always come from the daemon.
pub struct DebugPanelState {
    scope: Option<(String, Option<String>)>,
    generation: u64,
    next_request_id: u64,
    pending: BTreeMap<u64, DebugOperationDto>,
    adapters: Vec<DebugAdapterDto>,
    configurations: Vec<DebugConfigurationDto>,
    sessions: Vec<DebugSessionDto>,
    active_session_id: Option<String>,
    breakpoints: Vec<DebugBreakpointDto>,
    breakpoints_loaded: bool,
    threads: Vec<DebugThreadDto>,
    frames: Vec<DebugStackFrameDto>,
    scopes: Vec<DebugScopeDto>,
    variables: Vec<DebugVariableDto>,
    console: Vec<String>,
    watches: Vec<DebugWatch>,
    selected_thread_id: Option<i64>,
    selected_frame_id: Option<i64>,
    pending_launch: Option<(DebugLaunchKindDto, Option<String>)>,
    pending_breakpoint: Option<(String, u32)>,
    pending_set_breakpoint: Option<(String, u32)>,
    notice: Option<String>,
}

impl Default for DebugPanelState {
    fn default() -> Self {
        Self {
            scope: None,
            generation: 0,
            next_request_id: 0,
            pending: BTreeMap::new(),
            adapters: Vec::new(),
            configurations: Vec::new(),
            sessions: Vec::new(),
            active_session_id: None,
            breakpoints: Vec::new(),
            breakpoints_loaded: false,
            threads: Vec::new(),
            frames: Vec::new(),
            scopes: Vec::new(),
            variables: Vec::new(),
            console: Vec::new(),
            watches: Vec::new(),
            selected_thread_id: None,
            selected_frame_id: None,
            pending_launch: None,
            pending_breakpoint: None,
            pending_set_breakpoint: None,
            notice: None,
        }
    }
}

fn operation_session_id(operation: &DebugOperationDto) -> Option<&str> {
    match operation {
        DebugOperationDto::SessionStatus { debug_session_id }
        | DebugOperationDto::SessionStop { debug_session_id }
        | DebugOperationDto::Control {
            debug_session_id, ..
        }
        | DebugOperationDto::ThreadsGet { debug_session_id }
        | DebugOperationDto::StackGet {
            debug_session_id, ..
        }
        | DebugOperationDto::ScopesGet {
            debug_session_id, ..
        }
        | DebugOperationDto::VariablesGet {
            debug_session_id, ..
        }
        | DebugOperationDto::Evaluate {
            debug_session_id, ..
        }
        | DebugOperationDto::ConsoleInput {
            debug_session_id, ..
        }
        | DebugOperationDto::ConsoleGet { debug_session_id } => Some(debug_session_id),
        DebugOperationDto::SetBreakpoints {
            debug_session_id, ..
        } => debug_session_id.as_deref(),
        DebugOperationDto::AdapterList
        | DebugOperationDto::ConfigurationList
        | DebugOperationDto::SessionList
        | DebugOperationDto::SessionLaunch { .. }
        | DebugOperationDto::SessionAttach { .. }
        | DebugOperationDto::BreakpointsGet => None,
    }
}

impl DebugPanelState {
    /// Drop in-flight requests for a session the daemon has ended so their
    /// late completions cannot re-activate it or replace the reason notice.
    fn abandon_session(&mut self, debug_session_id: &str) {
        self.pending
            .retain(|_, operation| operation_session_id(operation) != Some(debug_session_id));
    }

    pub fn sync_scope(&mut self, project_id: String, workspace_id: Option<String>) -> bool {
        let scope = (project_id, workspace_id);
        if self.scope.as_ref() == Some(&scope) {
            return false;
        }
        let generation = self.generation.wrapping_add(1);
        let next_request_id = self.next_request_id;
        *self = Self {
            scope: Some(scope),
            generation,
            next_request_id,
            ..Self::default()
        };
        true
    }

    pub fn reset(&mut self) {
        let generation = self.generation.wrapping_add(1);
        let next_request_id = self.next_request_id;
        *self = Self {
            generation,
            next_request_id,
            ..Self::default()
        };
    }

    pub fn scope(&self) -> Option<&(String, Option<String>)> {
        self.scope.as_ref()
    }

    pub fn begin_request(&mut self, operation: DebugOperationDto) -> Option<(u64, u64)> {
        self.scope.as_ref()?;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        let id = self.next_request_id;
        self.pending.insert(id, operation);
        Some((id, self.generation))
    }

    pub fn has_pending_requests(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Apply only a completion from this scope and a request still in flight.
    /// A returned operation is a daemon-derived follow-up read or mutation.
    pub fn apply_loaded(
        &mut self,
        id: u64,
        generation: u64,
        result: Option<DebugResultDto>,
        error: Option<String>,
    ) -> Option<DebugOperationDto> {
        if generation != self.generation {
            return None;
        }
        let operation = self.pending.remove(&id)?;
        if let Some(error) = error {
            self.clear_failed_pending(&operation);
            self.set_notice(error);
            return None;
        }
        let Some(result) = result else {
            self.clear_failed_pending(&operation);
            self.set_notice("debug request returned no result".into());
            return None;
        };
        if let DebugResultDto::Error { code, message } = result {
            self.clear_failed_pending(&operation);
            if code == "debug_session_not_found"
                && operation_session_id(&operation)
                    .is_some_and(|id| self.active_session_id.as_deref() != Some(id))
            {
                return None;
            }
            self.set_notice(format!("{message} ({code})"));
            return None;
        }
        match result {
            DebugResultDto::Adapters { adapters } => self.adapters = adapters,
            DebugResultDto::Configurations {
                configurations,
                problems,
            } => {
                self.configurations = configurations;
                if let Some(problem) = problems.first() {
                    self.set_notice(format!("debug configuration: {}", problem.message));
                }
                if let Some((kind, label)) = self.pending_launch.take() {
                    let configuration = match label {
                        Some(label) => self
                            .configurations
                            .iter()
                            .find(|row| row.label == label && row.request == kind),
                        None => self.configurations.iter().find(|row| row.request == kind),
                    };
                    if let Some(configuration) = configuration {
                        return Some(match kind {
                            DebugLaunchKindDto::Launch => DebugOperationDto::SessionLaunch {
                                configuration: configuration.clone(),
                            },
                            DebugLaunchKindDto::Attach => DebugOperationDto::SessionAttach {
                                configuration: configuration.clone(),
                            },
                        });
                    }
                    self.set_notice("matching debug configuration was not found".into());
                }
            }
            DebugResultDto::Sessions { sessions } => {
                self.sessions = sessions;
                if self
                    .active_session_id
                    .as_ref()
                    .is_none_or(|id| !self.sessions.iter().any(|row| &row.id == id))
                {
                    self.active_session_id = self.sessions.first().map(|row| row.id.clone());
                }
                if self.active_session().is_some_and(|row| {
                    matches!(
                        row.state,
                        DebugSessionStateDto::Terminated | DebugSessionStateDto::Failed
                    )
                }) {
                    let message = self
                        .active_session()
                        .and_then(|row| row.failure.clone())
                        .unwrap_or_else(|| "debug session terminated".into());
                    let ended = self
                        .active_session()
                        .map(|row| row.id.clone())
                        .unwrap_or_default();
                    self.set_notice(message);
                    self.active_session_id = None;
                    self.abandon_session(&ended);
                }
                if let Some(debug_session_id) = self.active_session_id.clone() {
                    return Some(DebugOperationDto::SessionStatus { debug_session_id });
                }
            }
            DebugResultDto::Session { session } => {
                let id = session.id.clone();
                if let Some(row) = self.sessions.iter_mut().find(|row| row.id == id) {
                    *row = session.clone();
                } else {
                    self.sessions.push(session.clone());
                }
                if matches!(
                    session.state,
                    DebugSessionStateDto::Terminated | DebugSessionStateDto::Failed
                ) {
                    self.set_notice(
                        session
                            .failure
                            .unwrap_or_else(|| "debug session terminated".into()),
                    );
                    self.active_session_id = None;
                    self.abandon_session(&id);
                } else {
                    self.notice = None;
                    self.active_session_id = Some(id.clone());
                    if session.state == DebugSessionStateDto::Stopped {
                        return Some(DebugOperationDto::ThreadsGet {
                            debug_session_id: id,
                        });
                    }
                }
            }
            DebugResultDto::Breakpoints { breakpoints } => {
                if let DebugOperationDto::SetBreakpoints { source_path, .. } = &operation {
                    self.notice = None;
                    self.breakpoints.retain(|bp| bp.source_path != *source_path);
                    self.breakpoints.extend(breakpoints);
                    self.breakpoints.sort_by(|left, right| {
                        left.source_path
                            .cmp(&right.source_path)
                            .then(left.line.cmp(&right.line))
                    });
                } else {
                    self.breakpoints = breakpoints;
                }
                self.breakpoints_loaded = true;
                if let Some((source_path, line)) = self.pending_breakpoint.take() {
                    return Some(self.toggle_breakpoint_operation(&source_path, line));
                }
                if let Some((source_path, line)) = self.pending_set_breakpoint.take() {
                    return Some(self.set_breakpoint_operation(&source_path, line));
                }
            }
            DebugResultDto::Threads { threads, .. } => {
                self.threads = threads;
                if !self
                    .threads
                    .iter()
                    .any(|row| Some(row.id) == self.selected_thread_id)
                {
                    self.selected_thread_id = self.threads.first().map(|row| row.id);
                }
                if let (Some(debug_session_id), Some(thread_id)) =
                    (self.active_session_id.clone(), self.selected_thread_id)
                {
                    return Some(DebugOperationDto::StackGet {
                        debug_session_id,
                        thread_id,
                    });
                }
            }
            DebugResultDto::Frames { frames, .. } => {
                self.frames = frames;
                if !self
                    .frames
                    .iter()
                    .any(|row| Some(row.id) == self.selected_frame_id)
                {
                    self.selected_frame_id = self.frames.first().map(|row| row.id);
                }
                if let (Some(debug_session_id), Some(frame_id)) =
                    (self.active_session_id.clone(), self.selected_frame_id)
                {
                    return Some(DebugOperationDto::ScopesGet {
                        debug_session_id,
                        frame_id,
                    });
                }
            }
            DebugResultDto::Scopes { scopes, .. } => {
                self.scopes = scopes;
                if let (Some(debug_session_id), Some(scope)) =
                    (self.active_session_id.clone(), self.scopes.first())
                {
                    if scope.variables_reference > 0 {
                        return Some(DebugOperationDto::VariablesGet {
                            debug_session_id,
                            variables_reference: scope.variables_reference,
                        });
                    }
                }
            }
            DebugResultDto::Variables { variables, .. } => self.variables = variables,
            DebugResultDto::Console { lines, .. } => {
                self.notice = None;
                self.console = lines
                    .into_iter()
                    .map(|line| format!("{}: {}", line.category, line.text))
                    .collect();
            }
            DebugResultDto::Value {
                result,
                type_name,
                variables_reference,
            } => match operation {
                DebugOperationDto::Evaluate {
                    expression,
                    context: DebugEvaluateContextDto::Watch,
                    ..
                } => {
                    self.notice = None;
                    if let Some(watch) = self
                        .watches
                        .iter_mut()
                        .find(|watch| watch.expression == expression)
                    {
                        watch.value = Some(result);
                        watch.type_name = type_name;
                        watch.variables_reference = variables_reference;
                    }
                }
                DebugOperationDto::ConsoleInput {
                    debug_session_id, ..
                } => {
                    return Some(DebugOperationDto::ConsoleGet { debug_session_id });
                }
                _ => {}
            },
            DebugResultDto::Error { .. } => unreachable!("handled above"),
        }
        None
    }

    fn clear_failed_pending(&mut self, operation: &DebugOperationDto) {
        if matches!(operation, DebugOperationDto::BreakpointsGet) {
            self.pending_breakpoint = None;
            self.pending_set_breakpoint = None;
        }
        if matches!(operation, DebugOperationDto::ConfigurationList) {
            self.pending_launch = None;
        }
    }

    pub fn request_failed(&mut self, id: u64, generation: u64, message: String) {
        if generation != self.generation {
            return;
        }
        let Some(operation) = self.pending.remove(&id) else {
            return;
        };
        self.clear_failed_pending(&operation);
        self.set_notice(message);
    }

    pub fn set_notice(&mut self, value: String) {
        let mut value = value
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MAX_NOTICE_CHARS)
            .collect::<String>();
        if value.chars().count() >= MAX_NOTICE_CHARS {
            value.pop();
            value.push('…');
        }
        self.notice = Some(value);
    }

    pub fn set_pending_launch(&mut self, kind: DebugLaunchKindDto, label: Option<String>) {
        self.pending_launch = Some((kind, label));
    }

    pub fn set_pending_breakpoint(&mut self, path: String, line: u32) {
        self.pending_breakpoint = Some((path, line));
    }

    pub fn set_pending_set_breakpoint(&mut self, path: String, line: u32) {
        self.pending_set_breakpoint = Some((path, line));
    }

    fn breakpoint_operation_from(&self, path: &str, mut lines: Vec<u32>) -> DebugOperationDto {
        lines.sort_unstable();
        lines.dedup();
        DebugOperationDto::SetBreakpoints {
            debug_session_id: self.active_session_id.clone(),
            source_path: path.into(),
            lines,
        }
    }

    pub fn toggle_breakpoint_operation(&self, path: &str, line: u32) -> DebugOperationDto {
        let mut lines = self
            .breakpoints
            .iter()
            .filter(|bp| bp.source_path == path)
            .map(|bp| bp.line)
            .collect::<Vec<_>>();
        if let Some(index) = lines.iter().position(|existing| *existing == line) {
            lines.remove(index);
        } else {
            lines.push(line);
        }
        self.breakpoint_operation_from(path, lines)
    }

    pub fn set_breakpoint_operation(&self, path: &str, line: u32) -> DebugOperationDto {
        let mut lines = self
            .breakpoints
            .iter()
            .filter(|bp| bp.source_path == path)
            .map(|bp| bp.line)
            .collect::<Vec<_>>();
        lines.push(line);
        self.breakpoint_operation_from(path, lines)
    }

    pub fn breakpoint_lines(&self, path: &str) -> Vec<u32> {
        self.breakpoints
            .iter()
            .filter(|bp| bp.source_path == path)
            .map(|bp| bp.line)
            .collect()
    }

    pub fn active_session(&self) -> Option<&DebugSessionDto> {
        let id = self.active_session_id.as_ref()?;
        self.sessions.iter().find(|row| &row.id == id)
    }

    pub fn active_session_id(&self) -> Option<&str> {
        self.active_session_id.as_deref()
    }
    pub fn adapters(&self) -> &[DebugAdapterDto] {
        &self.adapters
    }
    pub fn configurations(&self) -> &[DebugConfigurationDto] {
        &self.configurations
    }
    pub fn sessions(&self) -> &[DebugSessionDto] {
        &self.sessions
    }
    pub fn breakpoints(&self) -> &[DebugBreakpointDto] {
        &self.breakpoints
    }
    pub fn breakpoints_loaded(&self) -> bool {
        self.breakpoints_loaded
    }
    pub fn threads(&self) -> &[DebugThreadDto] {
        &self.threads
    }
    pub fn frames(&self) -> &[DebugStackFrameDto] {
        &self.frames
    }
    pub fn scopes(&self) -> &[DebugScopeDto] {
        &self.scopes
    }
    pub fn variables(&self) -> &[DebugVariableDto] {
        &self.variables
    }
    pub fn console(&self) -> &[String] {
        &self.console
    }
    pub fn watches(&self) -> &[DebugWatch] {
        &self.watches
    }
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
    pub fn selected_thread_id(&self) -> Option<i64> {
        self.selected_thread_id
    }
    pub fn selected_frame_id(&self) -> Option<i64> {
        self.selected_frame_id
    }

    pub fn select_session(&mut self, id: String) {
        self.active_session_id = Some(id);
        self.threads.clear();
        self.frames.clear();
        self.scopes.clear();
        self.variables.clear();
        self.console.clear();
        self.selected_thread_id = None;
        self.selected_frame_id = None;
    }

    pub fn select_thread(&mut self, id: i64) {
        self.selected_thread_id = Some(id);
        self.frames.clear();
        self.scopes.clear();
        self.variables.clear();
        self.selected_frame_id = None;
    }

    pub fn select_frame(&mut self, id: i64) {
        self.selected_frame_id = Some(id);
        self.scopes.clear();
        self.variables.clear();
    }

    pub fn add_watch(&mut self, expression: String) -> bool {
        let expression = expression.trim();
        if expression.is_empty()
            || expression.len() > codegg_protocol::debug::MAX_DEBUG_EVALUATE_BYTES
            || self.watches.len() >= MAX_WATCHES
            || self
                .watches
                .iter()
                .any(|watch| watch.expression == expression)
        {
            return false;
        }
        self.watches.push(DebugWatch {
            expression: expression.into(),
            value: None,
            type_name: None,
            variables_reference: 0,
        });
        true
    }

    pub fn remove_watch(&mut self, index: usize) -> bool {
        if index >= self.watches.len() {
            return false;
        }
        self.watches.remove(index);
        true
    }

    pub fn operation_for_watch(&self, expression: String) -> Option<DebugOperationDto> {
        let debug_session_id = self.active_session_id.clone()?;
        Some(DebugOperationDto::Evaluate {
            debug_session_id,
            expression,
            frame_id: self.selected_frame_id,
            context: DebugEvaluateContextDto::Watch,
        })
    }

    pub fn operation_for_control(
        &self,
        action: DebugControlActionDto,
    ) -> Option<DebugOperationDto> {
        Some(DebugOperationDto::Control {
            debug_session_id: self.active_session_id.clone()?,
            action,
        })
    }

    pub fn operation_for_threads(&self) -> Option<DebugOperationDto> {
        Some(DebugOperationDto::ThreadsGet {
            debug_session_id: self.active_session_id.clone()?,
        })
    }

    pub fn operation_for_stack(&self) -> Option<DebugOperationDto> {
        Some(DebugOperationDto::StackGet {
            debug_session_id: self.active_session_id.clone()?,
            thread_id: self.selected_thread_id?,
        })
    }

    pub fn operation_for_scopes(&self) -> Option<DebugOperationDto> {
        Some(DebugOperationDto::ScopesGet {
            debug_session_id: self.active_session_id.clone()?,
            frame_id: self.selected_frame_id?,
        })
    }

    pub fn operation_for_variables(&self) -> Option<DebugOperationDto> {
        Some(DebugOperationDto::VariablesGet {
            debug_session_id: self.active_session_id.clone()?,
            variables_reference: self.scopes.first()?.variables_reference,
        })
    }

    pub fn operation_for_console(&self) -> Option<DebugOperationDto> {
        Some(DebugOperationDto::ConsoleGet {
            debug_session_id: self.active_session_id.clone()?,
        })
    }

    pub fn operation_for_console_input(&self, command: String) -> Option<DebugOperationDto> {
        Some(DebugOperationDto::ConsoleInput {
            debug_session_id: self.active_session_id.clone()?,
            command,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_completion_cannot_replace_a_new_project_projection() {
        let mut state = DebugPanelState::default();
        state.sync_scope("project-a".into(), Some("workspace-a".into()));
        let (request_id, generation) = state
            .begin_request(DebugOperationDto::BreakpointsGet)
            .unwrap();
        state.sync_scope("project-b".into(), Some("workspace-b".into()));
        let result = state.apply_loaded(
            request_id,
            generation,
            Some(DebugResultDto::Breakpoints {
                breakpoints: vec![],
            }),
            None,
        );
        assert!(result.is_none());
        assert!(!state.breakpoints_loaded());
    }

    #[test]
    fn breakpoint_toggle_uses_daemon_cache_and_preserves_other_lines() {
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        let (id, generation) = state
            .begin_request(DebugOperationDto::BreakpointsGet)
            .unwrap();
        state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Breakpoints {
                breakpoints: vec![
                    DebugBreakpointDto {
                        source_path: "src/lib.rs".into(),
                        line: 2,
                        verified: true,
                        message: None,
                    },
                    DebugBreakpointDto {
                        source_path: "src/lib.rs".into(),
                        line: 5,
                        verified: true,
                        message: None,
                    },
                    DebugBreakpointDto {
                        source_path: "src/main.rs".into(),
                        line: 7,
                        verified: true,
                        message: None,
                    },
                ],
            }),
            None,
        );
        assert_eq!(
            state.toggle_breakpoint_operation("src/lib.rs", 2),
            DebugOperationDto::SetBreakpoints {
                debug_session_id: None,
                source_path: "src/lib.rs".into(),
                lines: vec![5],
            }
        );
    }

    #[test]
    fn error_retains_the_last_loaded_breakpoint_snapshot() {
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        let (id, generation) = state
            .begin_request(DebugOperationDto::BreakpointsGet)
            .unwrap();
        state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Breakpoints {
                breakpoints: vec![DebugBreakpointDto {
                    source_path: "src/lib.rs".into(),
                    line: 3,
                    verified: true,
                    message: None,
                }],
            }),
            None,
        );
        let (id, generation) = state
            .begin_request(DebugOperationDto::BreakpointsGet)
            .unwrap();
        state.apply_loaded(id, generation, None, Some("offline".into()));
        assert_eq!(state.breakpoint_lines("src/lib.rs"), vec![3]);
        assert_eq!(state.notice(), Some("offline"));
    }

    #[test]
    fn terminated_session_notice_survives_later_snapshot_reads() {
        let session = |session_state: DebugSessionStateDto| DebugSessionDto {
            id: "s1".into(),
            project_id: "project".into(),
            label: "fake dlv launch".into(),
            adapter: "dlv".into(),
            request: DebugLaunchKindDto::Launch,
            state: session_state,
            stop_reason: None,
            thread_id: Some(1),
            frame_id: Some(7),
            source_path: Some("src/main.rs".into()),
            line: Some(3),
            failure: None,
            owner: true,
        };
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        let (id, generation) = state
            .begin_request(DebugOperationDto::SessionStatus {
                debug_session_id: "s1".into(),
            })
            .unwrap();
        state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Session {
                session: session(DebugSessionStateDto::Stopped),
            }),
            None,
        );
        assert_eq!(state.active_session_id(), Some("s1"));
        let (id, generation) = state
            .begin_request(DebugOperationDto::SessionStop {
                debug_session_id: "s1".into(),
            })
            .unwrap();
        state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Session {
                session: session(DebugSessionStateDto::Terminated),
            }),
            None,
        );
        assert_eq!(state.notice(), Some("debug session terminated"));
        assert_eq!(state.active_session_id(), None);
        for (operation, result) in [
            (
                DebugOperationDto::BreakpointsGet,
                DebugResultDto::Breakpoints {
                    breakpoints: Vec::new(),
                },
            ),
            (
                DebugOperationDto::ConfigurationList,
                DebugResultDto::Configurations {
                    configurations: Vec::new(),
                    problems: Vec::new(),
                },
            ),
            (
                DebugOperationDto::AdapterList,
                DebugResultDto::Adapters {
                    adapters: Vec::new(),
                },
            ),
            (
                DebugOperationDto::SessionList,
                DebugResultDto::Sessions {
                    sessions: vec![session(DebugSessionStateDto::Terminated)],
                },
            ),
            (
                DebugOperationDto::SessionList,
                DebugResultDto::Sessions {
                    sessions: Vec::new(),
                },
            ),
        ] {
            let (id, generation) = state.begin_request(operation).unwrap();
            state.apply_loaded(id, generation, Some(result), None);
            assert_eq!(state.notice(), Some("debug session terminated"));
            assert_eq!(state.active_session_id(), None);
        }
    }

    #[test]
    fn late_session_request_completions_cannot_replace_the_termination_notice() {
        let session = |session_state: DebugSessionStateDto| DebugSessionDto {
            id: "s1".into(),
            project_id: "project".into(),
            label: "fake dlv launch".into(),
            adapter: "dlv".into(),
            request: DebugLaunchKindDto::Launch,
            state: session_state,
            stop_reason: None,
            thread_id: Some(1),
            frame_id: Some(7),
            source_path: Some("src/main.rs".into()),
            line: Some(3),
            failure: None,
            owner: true,
        };
        let mut state = DebugPanelState::default();
        state.sync_scope("project".into(), Some("workspace".into()));
        let (id, generation) = state
            .begin_request(DebugOperationDto::SessionStatus {
                debug_session_id: "s1".into(),
            })
            .unwrap();
        state.apply_loaded(
            id,
            generation,
            Some(DebugResultDto::Session {
                session: session(DebugSessionStateDto::Stopped),
            }),
            None,
        );
        let (stop_id, stop_generation) = state
            .begin_request(DebugOperationDto::SessionStop {
                debug_session_id: "s1".into(),
            })
            .unwrap();
        let (threads_id, threads_generation) = state
            .begin_request(DebugOperationDto::ThreadsGet {
                debug_session_id: "s1".into(),
            })
            .unwrap();
        state.apply_loaded(
            stop_id,
            stop_generation,
            Some(DebugResultDto::Session {
                session: session(DebugSessionStateDto::Terminated),
            }),
            None,
        );
        assert_eq!(state.notice(), Some("debug session terminated"));
        assert_eq!(state.active_session_id(), None);
        assert_eq!(
            state.apply_loaded(
                threads_id,
                threads_generation,
                Some(DebugResultDto::Error {
                    code: "debug_session_not_found".into(),
                    message: "debug session is not available".into(),
                }),
                None,
            ),
            None
        );
        assert_eq!(state.notice(), Some("debug session terminated"));
        assert_eq!(state.active_session_id(), None);
    }
}
