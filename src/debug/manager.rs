use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex, Notify, OwnedSemaphorePermit, Semaphore};

use crate::protocol::debug::{
    DebugBreakpointDto, DebugConfigurationDto, DebugConsoleLineDto, DebugControlActionDto,
    DebugEvaluateContextDto, DebugLaunchKindDto, DebugOperationDto, DebugResultDto, DebugScopeDto,
    DebugSessionDto, DebugSessionStateDto, DebugStackFrameDto, DebugThreadDto, DebugVariableDto,
    MAX_DEBUG_BREAKPOINTS_PER_SOURCE, MAX_DEBUG_CONSOLE_LINES, MAX_DEBUG_CONSOLE_LINE_BYTES,
    MAX_DEBUG_EVALUATE_BYTES, MAX_DEBUG_FRAMES, MAX_DEBUG_SCOPES, MAX_DEBUG_SESSIONS,
    MAX_DEBUG_THREADS, MAX_DEBUG_VARIABLES,
};

use super::adapter::{
    adapter_availability, debug_adapter_definitions, resolve_adapter, spawn_adapter,
    DebugAdapterDef,
};
use super::config::{load_project_configurations, validate_configuration, validate_relative_path};
use super::dap::{bounded_message, DapClient};
use super::DebugError;

const DAP_INITIAL_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(test)]
const DAP_REQUEST_TIMEOUT: Duration = Duration::from_millis(500);
#[cfg(not(test))]
const DAP_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(test)]
const DAP_STOP_TIMEOUT: Duration = Duration::from_millis(500);
#[cfg(not(test))]
const DAP_STOP_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DEBUG_BREAKPOINT_KEYS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct BreakpointKey {
    project_id: String,
    workspace_id: String,
    source_path: String,
}

struct ConsoleBuffer {
    lines: VecDeque<DebugConsoleLineDto>,
    next_seq: u64,
    dropped: bool,
}

impl Default for ConsoleBuffer {
    fn default() -> Self {
        Self {
            lines: VecDeque::new(),
            next_seq: 1,
            dropped: false,
        }
    }
}

struct SessionEntry {
    data: Mutex<DebugSessionDto>,
    project_id: String,
    workspace_id: String,
    root: PathBuf,
    owner_client_id: String,
    process_id: Option<u32>,
    dap: Arc<DapClient>,
    kill_tx: mpsc::Sender<()>,
    exited: AtomicBool,
    exit_notify: Notify,
    permit: Mutex<Option<OwnedSemaphorePermit>>,
    console: Mutex<ConsoleBuffer>,
}

pub struct DebugSessionManager {
    sessions: Arc<Mutex<HashMap<String, Arc<SessionEntry>>>>,
    breakpoints: Mutex<HashMap<BreakpointKey, Vec<DebugBreakpointDto>>>,
    breakpoint_apply_locks: Mutex<HashMap<BreakpointKey, Weak<Mutex<()>>>>,
    slots: Arc<Semaphore>,
    #[cfg(test)]
    test_adapter: Option<DebugAdapterDef>,
}

impl Default for DebugSessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DebugSessionManager {
    pub fn new() -> Self {
        Self::with_capacity(MAX_DEBUG_SESSIONS)
    }

    fn with_capacity(capacity: usize) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            breakpoints: Mutex::new(HashMap::new()),
            breakpoint_apply_locks: Mutex::new(HashMap::new()),
            slots: Arc::new(Semaphore::new(capacity)),
            #[cfg(test)]
            test_adapter: None,
        }
    }

    #[cfg(test)]
    fn with_test_adapter(mut self, adapter: DebugAdapterDef) -> Self {
        self.test_adapter = Some(adapter);
        self
    }

    pub(crate) async fn handle_operation(
        &self,
        project_id: &str,
        workspace_id: &str,
        workspace_root: &Path,
        operation: DebugOperationDto,
        client_id: &str,
    ) -> DebugResultDto {
        match operation {
            DebugOperationDto::AdapterList => DebugResultDto::Adapters {
                adapters: debug_adapter_definitions()
                    .iter()
                    .map(adapter_availability)
                    .collect(),
            },
            DebugOperationDto::ConfigurationList => {
                let config = load_project_configurations(workspace_root);
                DebugResultDto::Configurations {
                    configurations: config.configurations,
                    problems: config.problems,
                }
            }
            DebugOperationDto::SessionList => DebugResultDto::Sessions {
                sessions: self
                    .list_sessions(project_id, workspace_id, client_id)
                    .await,
            },
            DebugOperationDto::SessionStatus { debug_session_id } => {
                match self
                    .find_session(project_id, workspace_id, &debug_session_id)
                    .await
                {
                    Ok(entry) => DebugResultDto::Session {
                        session: snapshot(&entry, client_id).await,
                    },
                    Err(error) => error_result(error),
                }
            }
            DebugOperationDto::SessionLaunch { configuration } => {
                self.launch(
                    project_id,
                    workspace_id,
                    workspace_root,
                    configuration,
                    DebugLaunchKindDto::Launch,
                    client_id,
                )
                .await
            }
            DebugOperationDto::SessionAttach { configuration } => {
                self.launch(
                    project_id,
                    workspace_id,
                    workspace_root,
                    configuration,
                    DebugLaunchKindDto::Attach,
                    client_id,
                )
                .await
            }
            DebugOperationDto::SessionStop { debug_session_id } => {
                self.stop(project_id, workspace_id, &debug_session_id, client_id)
                    .await
            }
            DebugOperationDto::SetBreakpoints {
                debug_session_id,
                source_path,
                lines,
            } => {
                self.set_breakpoints(
                    project_id,
                    workspace_id,
                    workspace_root,
                    debug_session_id.as_deref(),
                    &source_path,
                    lines,
                    client_id,
                )
                .await
            }
            DebugOperationDto::BreakpointsGet => DebugResultDto::Breakpoints {
                breakpoints: self.get_breakpoints(project_id, workspace_id).await,
            },
            DebugOperationDto::Control {
                debug_session_id,
                action,
            } => {
                self.control(
                    project_id,
                    workspace_id,
                    &debug_session_id,
                    action,
                    client_id,
                )
                .await
            }
            DebugOperationDto::ThreadsGet { debug_session_id } => {
                self.threads(project_id, workspace_id, &debug_session_id, client_id)
                    .await
            }
            DebugOperationDto::StackGet {
                debug_session_id,
                thread_id,
            } => {
                self.stack(
                    project_id,
                    workspace_id,
                    &debug_session_id,
                    thread_id,
                    client_id,
                )
                .await
            }
            DebugOperationDto::ScopesGet {
                debug_session_id,
                frame_id,
            } => {
                self.scopes(
                    project_id,
                    workspace_id,
                    &debug_session_id,
                    frame_id,
                    client_id,
                )
                .await
            }
            DebugOperationDto::VariablesGet {
                debug_session_id,
                variables_reference,
            } => {
                self.variables(
                    project_id,
                    workspace_id,
                    &debug_session_id,
                    variables_reference,
                    client_id,
                )
                .await
            }
            DebugOperationDto::Evaluate {
                debug_session_id,
                expression,
                frame_id,
                context,
            } => {
                self.evaluate(
                    project_id,
                    workspace_id,
                    &debug_session_id,
                    &expression,
                    frame_id,
                    context,
                    client_id,
                )
                .await
            }
            DebugOperationDto::ConsoleInput {
                debug_session_id,
                command,
            } => {
                self.evaluate(
                    project_id,
                    workspace_id,
                    &debug_session_id,
                    &command,
                    None,
                    DebugEvaluateContextDto::Console,
                    client_id,
                )
                .await
            }
            DebugOperationDto::ConsoleGet { debug_session_id } => {
                self.console(project_id, workspace_id, &debug_session_id)
                    .await
            }
        }
    }

    async fn launch(
        &self,
        project_id: &str,
        workspace_id: &str,
        workspace_root: &Path,
        configuration: DebugConfigurationDto,
        expected_kind: DebugLaunchKindDto,
        client_id: &str,
    ) -> DebugResultDto {
        #[cfg(test)]
        let test_adapter = self
            .test_adapter
            .filter(|adapter| adapter.id == configuration.adapter);
        #[cfg(test)]
        let def = test_adapter
            .as_ref()
            .or_else(|| resolve_adapter(&configuration.adapter));
        #[cfg(not(test))]
        let def = resolve_adapter(&configuration.adapter);
        let Some(def) = def else {
            return error_result(DebugError::new(
                "debug_adapter_unknown",
                "adapter is not in the compiled registry",
            ));
        };
        match self
            .launch_with_definition(
                project_id,
                workspace_id,
                workspace_root,
                configuration,
                expected_kind,
                client_id,
                def,
            )
            .await
        {
            Ok(session) => DebugResultDto::Session { session },
            Err(error) => error_result(error),
        }
    }

    async fn launch_with_definition(
        &self,
        project_id: &str,
        workspace_id: &str,
        workspace_root: &Path,
        configuration: DebugConfigurationDto,
        expected_kind: DebugLaunchKindDto,
        client_id: &str,
        def: &DebugAdapterDef,
    ) -> Result<DebugSessionDto, DebugError> {
        validate_configuration(&configuration)
            .map_err(|message| DebugError::new("debug_configuration_invalid", message))?;
        if configuration.request != expected_kind {
            return Err(DebugError::new(
                "debug_configuration_mismatch",
                "launch kind does not match the operation",
            ));
        }
        let permit = self.slots.clone().try_acquire_owned().map_err(|_| {
            DebugError::new(
                "debug_session_capacity_exhausted",
                "debug session capacity is exhausted",
            )
        })?;
        let root = std::fs::canonicalize(workspace_root).map_err(|_| {
            DebugError::new("debug_workspace_unavailable", "workspace is unavailable")
        })?;
        if !root.is_dir() {
            return Err(DebugError::new(
                "debug_workspace_unavailable",
                "workspace is unavailable",
            ));
        }
        let (program, cwd) = resolve_launch_paths(&root, &configuration)?;
        if expected_kind == DebugLaunchKindDto::Attach && configuration.port.is_none() {
            return Err(DebugError::new(
                "debug_configuration_invalid",
                "attach configuration needs a port",
            ));
        }
        let child = spawn_adapter(def, &root)?;
        let process_id = child.child.id();
        let session_id = uuid::Uuid::new_v4().to_string();
        let (dap, events) = DapClient::new(child.stdin, child.stdout);
        let (kill_tx, kill_rx) = mpsc::channel(1);
        let entry = Arc::new(SessionEntry {
            data: Mutex::new(DebugSessionDto {
                id: session_id.clone(),
                project_id: project_id.to_owned(),
                label: configuration.label.clone(),
                adapter: def.id.to_owned(),
                request: expected_kind,
                state: DebugSessionStateDto::Starting,
                stop_reason: None,
                thread_id: None,
                frame_id: None,
                source_path: None,
                line: None,
                failure: None,
                owner: true,
            }),
            project_id: project_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            root: root.clone(),
            owner_client_id: client_id.to_owned(),
            process_id,
            dap: dap.clone(),
            kill_tx,
            exited: AtomicBool::new(false),
            exit_notify: Notify::new(),
            permit: Mutex::new(Some(permit)),
            console: Mutex::new(ConsoleBuffer::default()),
        });
        self.sessions
            .lock()
            .await
            .insert(session_id.clone(), entry.clone());
        tokio::spawn(process_monitor(
            entry.clone(),
            child.child,
            kill_rx,
            self.sessions.clone(),
        ));
        tokio::spawn(event_monitor(entry.clone(), events));

        let init = json!({
            "clientID": "codegg", "clientName": "CodeGG", "adapterID": def.id,
            "pathFormat": "path", "linesStartAt1": true, "columnsStartAt1": true,
            "supportsVariableType": true, "supportsVariablePaging": false
        });
        let capabilities = match self
            .call(&entry, "initialize", init, DAP_INITIAL_TIMEOUT)
            .await
        {
            Ok(capabilities) => capabilities,
            Err(error) => {
                self.fail_entry(&entry, &error).await;
                return Err(error);
            }
        };
        let arguments = match expected_kind {
            DebugLaunchKindDto::Launch => json!({
                "program": program, "args": configuration.args, "cwd": cwd,
                "env": configuration.env, "stopOnEntry": configuration.stop_on_entry
            }),
            DebugLaunchKindDto::Attach => json!({"port": configuration.port}),
        };
        let request_name = match expected_kind {
            DebugLaunchKindDto::Launch => "launch",
            DebugLaunchKindDto::Attach => "attach",
        };
        if let Err(error) = self
            .call(&entry, request_name, arguments, DAP_INITIAL_TIMEOUT)
            .await
        {
            self.fail_entry(&entry, &error).await;
            return Err(error);
        }
        let stored = self
            .breakpoints
            .lock()
            .await
            .iter()
            .filter(|(key, _)| key.project_id == project_id && key.workspace_id == workspace_id)
            .map(|(key, points)| (key.clone(), points.clone()))
            .collect::<Vec<_>>();
        for (key, points) in stored {
            let applied = match self.apply_breakpoints(&entry, &key, &points).await {
                Ok(applied) => applied,
                Err(error) => {
                    self.fail_entry(&entry, &error).await;
                    return Err(error);
                }
            };
            let has_owner_peer = self.sessions.lock().await.values().any(|peer| {
                !Arc::ptr_eq(peer, &entry)
                    && peer.project_id == project_id
                    && peer.workspace_id == workspace_id
                    && peer.owner_client_id == client_id
            });
            if !has_owner_peer {
                self.breakpoints.lock().await.insert(key, applied);
            }
        }
        if capabilities
            .get("supportsConfigurationDoneRequest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            if let Err(error) = self
                .call(&entry, "configurationDone", json!({}), DAP_REQUEST_TIMEOUT)
                .await
            {
                self.fail_entry(&entry, &error).await;
                return Err(error);
            }
        }
        {
            let mut data = entry.data.lock().await;
            if data.state == DebugSessionStateDto::Starting {
                data.state = DebugSessionStateDto::Running;
            }
        }
        Ok(snapshot(&entry, client_id).await)
    }

    async fn call(
        &self,
        entry: &Arc<SessionEntry>,
        command: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<Value, DebugError> {
        let result = entry.dap.request(command, arguments, timeout).await;
        if let Err(error) = &result {
            if error.code == "debug_dap_timeout" || error.code == "debug_adapter_exited" {
                self.fail_entry(entry, error).await;
            }
        }
        result
    }

    async fn fail_entry(&self, entry: &Arc<SessionEntry>, error: &DebugError) {
        {
            let mut data = entry.data.lock().await;
            if data.state != DebugSessionStateDto::Terminated {
                data.state = DebugSessionStateDto::Failed;
                data.failure = Some(bounded_message(&error.message, 512));
            }
        }
        let _ = entry.kill_tx.try_send(());
    }

    async fn find_session(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
    ) -> Result<Arc<SessionEntry>, DebugError> {
        let found = self.sessions.lock().await.get(id).cloned();
        match found {
            Some(entry) if entry.project_id == project_id && entry.workspace_id == workspace_id => {
                Ok(entry)
            }
            _ => Err(DebugError::new(
                "debug_session_not_found",
                "debug session is not available",
            )),
        }
    }

    async fn list_sessions(
        &self,
        project_id: &str,
        workspace_id: &str,
        client_id: &str,
    ) -> Vec<DebugSessionDto> {
        let entries = self
            .sessions
            .lock()
            .await
            .values()
            .filter(|entry| entry.project_id == project_id && entry.workspace_id == workspace_id)
            .cloned()
            .collect::<Vec<_>>();
        let mut sessions = Vec::with_capacity(entries.len());
        for entry in entries {
            sessions.push(snapshot(&entry, client_id).await);
        }
        sessions.sort_by(|left, right| left.id.cmp(&right.id));
        sessions
    }

    async fn stop(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
        client_id: &str,
    ) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        if entry.owner_client_id != client_id {
            return error_result(not_owner());
        }
        let state = entry.data.lock().await.state;
        if state != DebugSessionStateDto::Terminated && state != DebugSessionStateDto::Failed {
            let _ = entry
                .dap
                .request(
                    "disconnect",
                    json!({"terminateDebuggee": true}),
                    DAP_REQUEST_TIMEOUT,
                )
                .await;
            {
                let mut data = entry.data.lock().await;
                data.state = DebugSessionStateDto::Terminated;
                data.stop_reason = Some("stopped".into());
            }
            let _ = entry.kill_tx.try_send(());
        }
        if !wait_for_exit(&entry, DAP_STOP_TIMEOUT).await {
            let _ = entry.kill_tx.try_send(());
            let mut data = entry.data.lock().await;
            if data.state != DebugSessionStateDto::Failed {
                data.state = DebugSessionStateDto::Terminated;
                data.stop_reason = Some("stopped".into());
            }
        }
        DebugResultDto::Session {
            session: snapshot(&entry, client_id).await,
        }
    }

    async fn control(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
        action: DebugControlActionDto,
        client_id: &str,
    ) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        if entry.owner_client_id != client_id {
            return error_result(not_owner());
        }
        let thread_id = entry.data.lock().await.thread_id;
        let (command, arguments) = match action {
            DebugControlActionDto::Continue => (
                "continue",
                json!({"threadId": thread_id.unwrap_or(1), "singleThread": false}),
            ),
            DebugControlActionDto::Pause => ("pause", json!({"threadId": thread_id.unwrap_or(1)})),
            DebugControlActionDto::Next => (
                "next",
                json!({"threadId": thread_id.unwrap_or(1), "singleThread": false}),
            ),
            DebugControlActionDto::StepIn => (
                "stepIn",
                json!({"threadId": thread_id.unwrap_or(1), "singleThread": false}),
            ),
            DebugControlActionDto::StepOut => (
                "stepOut",
                json!({"threadId": thread_id.unwrap_or(1), "singleThread": false}),
            ),
        };
        match self
            .call(&entry, command, arguments, DAP_REQUEST_TIMEOUT)
            .await
        {
            Ok(_) => DebugResultDto::Session {
                session: snapshot(&entry, client_id).await,
            },
            Err(error) => error_result(error),
        }
    }

    async fn threads(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
        _client_id: &str,
    ) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        let body = match self
            .call(&entry, "threads", json!({}), DAP_REQUEST_TIMEOUT)
            .await
        {
            Ok(body) => body,
            Err(error) => return error_result(error),
        };
        let values = body
            .get("threads")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let truncated = values.len() > MAX_DEBUG_THREADS;
        let state = entry.data.lock().await.state;
        let threads = values
            .into_iter()
            .take(MAX_DEBUG_THREADS)
            .filter_map(|value| {
                Some(DebugThreadDto {
                    id: value.get("id")?.as_i64()?,
                    name: value
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("thread")
                        .to_owned(),
                    stopped: state == DebugSessionStateDto::Stopped,
                })
            })
            .collect();
        DebugResultDto::Threads { threads, truncated }
    }

    async fn stack(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
        thread_id: i64,
        client_id: &str,
    ) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        let body = match self
            .call(
                &entry,
                "stackTrace",
                json!({"threadId": thread_id, "startFrame": 0, "levels": MAX_DEBUG_FRAMES}),
                DAP_REQUEST_TIMEOUT,
            )
            .await
        {
            Ok(body) => body,
            Err(error) => return error_result(error),
        };
        let values = body
            .get("stackFrames")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let truncated = values.len() > MAX_DEBUG_FRAMES;
        let mut frames = Vec::new();
        for value in values.into_iter().take(MAX_DEBUG_FRAMES) {
            let Some(frame_id) = value.get("id").and_then(Value::as_i64) else {
                continue;
            };
            let source_abs = value
                .get("source")
                .and_then(|s| s.get("path"))
                .and_then(Value::as_str);
            let source_path =
                source_abs.and_then(|path| workspace_relative(&entry.root, Path::new(path)));
            let line = value.get("line").and_then(Value::as_u64).unwrap_or(0) as u32;
            let column = value.get("column").and_then(Value::as_u64).unwrap_or(0) as u32;
            frames.push(DebugStackFrameDto {
                id: frame_id,
                name: value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("frame")
                    .to_owned(),
                source_path: source_path.clone(),
                line,
                column,
            });
        }
        let _ = client_id;
        DebugResultDto::Frames { frames, truncated }
    }

    async fn scopes(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
        frame_id: i64,
        _client_id: &str,
    ) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        let body = match self
            .call(
                &entry,
                "scopes",
                json!({"frameId": frame_id}),
                DAP_REQUEST_TIMEOUT,
            )
            .await
        {
            Ok(body) => body,
            Err(error) => return error_result(error),
        };
        let values = body
            .get("scopes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let truncated = values.len() > MAX_DEBUG_SCOPES;
        let scopes = values
            .into_iter()
            .take(MAX_DEBUG_SCOPES)
            .filter_map(|scope| {
                Some(DebugScopeDto {
                    name: scope.get("name")?.as_str()?.to_owned(),
                    variables_reference: scope
                        .get("variablesReference")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    expensive: scope
                        .get("expensive")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                })
            })
            .collect();
        DebugResultDto::Scopes { scopes, truncated }
    }

    async fn variables(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
        reference: i64,
        _client_id: &str,
    ) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        let body = match self
            .call(
                &entry,
                "variables",
                json!({"variablesReference": reference, "start": 0, "count": MAX_DEBUG_VARIABLES}),
                DAP_REQUEST_TIMEOUT,
            )
            .await
        {
            Ok(body) => body,
            Err(error) => return error_result(error),
        };
        let values = body
            .get("variables")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let truncated = values.len() > MAX_DEBUG_VARIABLES;
        let variables = values
            .into_iter()
            .take(MAX_DEBUG_VARIABLES)
            .filter_map(|value| {
                Some(DebugVariableDto {
                    name: value.get("name")?.as_str()?.to_owned(),
                    value: bounded_message(
                        value.get("value").and_then(Value::as_str).unwrap_or(""),
                        MAX_DEBUG_CONSOLE_LINE_BYTES,
                    ),
                    type_name: value.get("type").and_then(Value::as_str).map(str::to_owned),
                    variables_reference: value
                        .get("variablesReference")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                })
            })
            .collect::<Vec<_>>();
        DebugResultDto::Variables {
            variables,
            truncated,
        }
    }

    async fn evaluate(
        &self,
        project_id: &str,
        workspace_id: &str,
        id: &str,
        expression: &str,
        frame_id: Option<i64>,
        context: DebugEvaluateContextDto,
        client_id: &str,
    ) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        if entry.owner_client_id != client_id {
            return error_result(not_owner());
        }
        if expression.len() > MAX_DEBUG_EVALUATE_BYTES {
            return error_result(DebugError::new(
                "debug_evaluate_too_large",
                "debug expression exceeds the limit",
            ));
        }
        let context = match context {
            DebugEvaluateContextDto::Watch => "watch",
            DebugEvaluateContextDto::Console => "repl",
            DebugEvaluateContextDto::Hover => "hover",
        };
        let body = match self
            .call(
                &entry,
                "evaluate",
                json!({"expression": expression, "frameId": frame_id, "context": context}),
                DAP_REQUEST_TIMEOUT,
            )
            .await
        {
            Ok(body) => body,
            Err(error) => return error_result(error),
        };
        let result = bounded_message(
            body.get("result").and_then(Value::as_str).unwrap_or(""),
            MAX_DEBUG_CONSOLE_LINE_BYTES,
        );
        let type_name = body.get("type").and_then(Value::as_str).map(str::to_owned);
        let variables_reference = body
            .get("variablesReference")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if context == "repl" {
            append_console(&entry, "repl", &result).await;
        }
        DebugResultDto::Value {
            result,
            type_name,
            variables_reference,
        }
    }

    async fn console(&self, project_id: &str, workspace_id: &str, id: &str) -> DebugResultDto {
        let entry = match self.find_session(project_id, workspace_id, id).await {
            Ok(entry) => entry,
            Err(error) => return error_result(error),
        };
        let console = entry.console.lock().await;
        DebugResultDto::Console {
            lines: console.lines.iter().cloned().collect(),
            truncated: console.dropped,
        }
    }

    async fn breakpoint_apply_lock(&self, key: &BreakpointKey) -> Arc<Mutex<()>> {
        let mut locks = self.breakpoint_apply_locks.lock().await;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(key).and_then(|lock| lock.upgrade()) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(key.clone(), Arc::downgrade(&lock));
        lock
    }

    /// Applies selected sessions before retaining the merged cache value; failures restore the prior entry.
    async fn set_breakpoints(
        &self,
        project_id: &str,
        workspace_id: &str,
        workspace_root: &Path,
        session_id: Option<&str>,
        source_path: &str,
        lines: Vec<u32>,
        client_id: &str,
    ) -> DebugResultDto {
        let relative = match validate_relative_path(source_path) {
            Ok(path) => path,
            Err(_) => {
                return error_result(DebugError::new(
                    "debug_path_invalid",
                    "source path must be workspace-relative",
                ))
            }
        };
        if lines.len() > MAX_DEBUG_BREAKPOINTS_PER_SOURCE || lines.iter().any(|line| *line == 0) {
            return error_result(DebugError::new(
                "debug_breakpoint_limit",
                "breakpoint count or line is invalid",
            ));
        }
        let root = match std::fs::canonicalize(workspace_root) {
            Ok(root) if root.is_dir() => root,
            _ => {
                return error_result(DebugError::new(
                    "debug_workspace_unavailable",
                    "workspace is unavailable",
                ))
            }
        };
        let source = match std::fs::canonicalize(root.join(relative)) {
            Ok(source) if source.starts_with(&root) && source.is_file() => source,
            _ => {
                return error_result(DebugError::new(
                    "debug_path_invalid",
                    "source path is unavailable or leaves the workspace",
                ))
            }
        };
        let source_path = match source
            .strip_prefix(&root)
            .ok()
            .and_then(|path| path.to_str())
        {
            Some(source_path) => source_path.to_owned(),
            None => {
                return error_result(DebugError::new(
                    "debug_path_invalid",
                    "source path is unavailable",
                ))
            }
        };
        let mut unique = lines;
        unique.sort_unstable();
        unique.dedup();

        let candidates = self
            .sessions
            .lock()
            .await
            .values()
            .filter(|entry| entry.project_id == project_id && entry.workspace_id == workspace_id)
            .cloned()
            .collect::<Vec<_>>();
        let mut entries = Vec::new();
        for entry in candidates {
            let data = entry.data.lock().await;
            let active = matches!(
                data.state,
                DebugSessionStateDto::Starting
                    | DebugSessionStateDto::Running
                    | DebugSessionStateDto::Stopped
            );
            let selected = session_id.is_none_or(|id| data.id == id);
            drop(data);
            if active && selected {
                entries.push(entry);
            }
        }
        if session_id.is_some() && entries.is_empty() {
            return error_result(DebugError::new(
                "debug_session_not_found",
                "debug session is not available",
            ));
        }
        if entries
            .iter()
            .any(|entry| entry.owner_client_id != client_id)
        {
            return error_result(not_owner());
        }

        let key = BreakpointKey {
            project_id: project_id.into(),
            workspace_id: workspace_id.into(),
            source_path: source_path.clone(),
        };
        let initial = unique
            .iter()
            .map(|line| DebugBreakpointDto {
                source_path: source_path.clone(),
                line: *line,
                verified: false,
                message: None,
            })
            .collect::<Vec<_>>();
        let apply_lock = self.breakpoint_apply_lock(&key).await;
        let _apply_guard = apply_lock.lock().await;
        let previous = {
            let mut breakpoints = self.breakpoints.lock().await;
            if !initial.is_empty()
                && !breakpoints.contains_key(&key)
                && breakpoints.len() >= MAX_DEBUG_BREAKPOINT_KEYS
            {
                return error_result(DebugError::new(
                    "debug_breakpoint_limit",
                    "breakpoint source count exceeds the limit",
                ));
            }
            let previous = breakpoints.get(&key).cloned();
            if !initial.is_empty() {
                breakpoints.insert(key.clone(), initial.clone());
            }
            previous
        };
        let mut result = None;
        for entry in entries {
            let applied = match self.apply_breakpoints(&entry, &key, &initial).await {
                Ok(applied) => applied,
                Err(error) => {
                    self.restore_breakpoints(&key, &initial, previous.as_deref())
                        .await;
                    return error_result(error);
                }
            };
            result = Some(match result {
                Some(previous) => merge_breakpoint_results(previous, applied),
                None => applied,
            });
        }
        let result = result.unwrap_or(initial);
        let mut breakpoints = self.breakpoints.lock().await;
        if result.is_empty() {
            breakpoints.remove(&key);
        } else {
            breakpoints.insert(key, result.clone());
        }
        DebugResultDto::Breakpoints {
            breakpoints: result,
        }
    }

    async fn restore_breakpoints(
        &self,
        key: &BreakpointKey,
        provisional: &[DebugBreakpointDto],
        previous: Option<&[DebugBreakpointDto]>,
    ) {
        let mut breakpoints = self.breakpoints.lock().await;
        let expected = if provisional.is_empty() {
            previous
        } else {
            Some(provisional)
        };
        if breakpoints.get(key).map(Vec::as_slice) != expected {
            return;
        }
        if let Some(previous) = previous {
            breakpoints.insert(key.clone(), previous.to_vec());
        } else {
            breakpoints.remove(key);
        }
    }

    async fn apply_breakpoints(
        &self,
        entry: &Arc<SessionEntry>,
        key: &BreakpointKey,
        points: &[DebugBreakpointDto],
    ) -> Result<Vec<DebugBreakpointDto>, DebugError> {
        let source = resolve_workspace_path(&entry.root, &key.source_path, true)?;
        let body = self.call(entry, "setBreakpoints", json!({
            "source": {"path": source.to_string_lossy()},
            "breakpoints": points.iter().map(|point| json!({"line": point.line})).collect::<Vec<_>>(),
            "sourceModified": false
        }), DAP_REQUEST_TIMEOUT).await?;
        let returned = body
            .get("breakpoints")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let applied = points
            .iter()
            .enumerate()
            .map(|(index, point)| {
                let response = returned.get(index);
                DebugBreakpointDto {
                    source_path: point.source_path.clone(),
                    line: point.line,
                    verified: response
                        .and_then(|value| value.get("verified"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    message: response
                        .and_then(|value| value.get("message"))
                        .and_then(Value::as_str)
                        .map(|text| bounded_message(text, 256)),
                }
            })
            .collect::<Vec<_>>();
        Ok(applied)
    }

    async fn get_breakpoints(
        &self,
        project_id: &str,
        workspace_id: &str,
    ) -> Vec<DebugBreakpointDto> {
        let mut points = self
            .breakpoints
            .lock()
            .await
            .iter()
            .filter(|(key, _)| key.project_id == project_id && key.workspace_id == workspace_id)
            .flat_map(|(_, points)| points.clone())
            .collect::<Vec<_>>();
        points.sort_by(|left, right| {
            left.source_path
                .cmp(&right.source_path)
                .then(left.line.cmp(&right.line))
        });
        points
    }
}

fn merge_breakpoint_results(
    mut previous: Vec<DebugBreakpointDto>,
    applied: Vec<DebugBreakpointDto>,
) -> Vec<DebugBreakpointDto> {
    for (previous, applied) in previous.iter_mut().zip(applied) {
        if previous.verified != applied.verified {
            previous.message = Some("debug sessions disagree on breakpoint verification".into());
        } else if previous.message.is_none() {
            previous.message = applied.message;
        }
        previous.verified &= applied.verified;
    }
    previous
}

fn resolve_launch_paths(
    root: &Path,
    configuration: &DebugConfigurationDto,
) -> Result<(Option<String>, String), DebugError> {
    let cwd = match configuration.cwd.as_deref() {
        Some(raw) => resolve_workspace_path(root, raw, false)?,
        None => root.to_path_buf(),
    };
    let program = match configuration.program.as_deref() {
        Some(raw) => Some(
            resolve_workspace_path(root, raw, true)?
                .to_string_lossy()
                .into_owned(),
        ),
        None => None,
    };
    Ok((program, cwd.to_string_lossy().into_owned()))
}

fn resolve_workspace_path(
    root: &Path,
    raw: &str,
    require_file: bool,
) -> Result<PathBuf, DebugError> {
    let relative = validate_relative_path(raw)
        .map_err(|_| DebugError::new("debug_path_invalid", "path must be workspace-relative"))?;
    let candidate = root.join(relative);
    let canonical = std::fs::canonicalize(&candidate)
        .map_err(|_| DebugError::new("debug_path_invalid", "workspace path is unavailable"))?;
    if !canonical.starts_with(root)
        || (require_file && !canonical.is_file())
        || (!require_file && !canonical.is_dir())
    {
        return Err(DebugError::new(
            "debug_path_invalid",
            "workspace path is unavailable",
        ));
    }
    Ok(canonical)
}

fn workspace_relative(root: &Path, path: &Path) -> Option<String> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let relative = canonical.strip_prefix(root).ok()?;
    relative.to_str().map(str::to_owned)
}

async fn snapshot(entry: &Arc<SessionEntry>, client_id: &str) -> DebugSessionDto {
    let mut data = entry.data.lock().await.clone();
    data.owner = entry.owner_client_id == client_id;
    data
}

async fn process_monitor(
    entry: Arc<SessionEntry>,
    mut child: Child,
    mut kill_rx: mpsc::Receiver<()>,
    sessions: Arc<Mutex<HashMap<String, Arc<SessionEntry>>>>,
) {
    let status = tokio::select! {
        result = child.wait() => Some(result),
        Some(()) = kill_rx.recv() => {
            let _ = child.start_kill();
            tokio::time::timeout(DAP_STOP_TIMEOUT, child.wait()).await.ok()
        },
    };
    match status {
        Some(Err(error)) => {
            let mut data = entry.data.lock().await;
            if data.state != DebugSessionStateDto::Terminated {
                data.state = DebugSessionStateDto::Failed;
                data.failure = Some(bounded_message(&error.to_string(), 512));
            }
        }
        Some(Ok(_)) => {
            let mut data = entry.data.lock().await;
            if data.state != DebugSessionStateDto::Terminated
                && data.state != DebugSessionStateDto::Failed
            {
                data.state = DebugSessionStateDto::Failed;
                data.failure = Some("debug adapter exited".into());
            }
        }
        None => {
            let mut data = entry.data.lock().await;
            if data.state != DebugSessionStateDto::Terminated {
                data.state = DebugSessionStateDto::Failed;
                data.failure = Some("debug adapter did not exit after stop".into());
            }
        }
    }
    entry.permit.lock().await.take();
    let id = entry.data.lock().await.id.clone();
    let mut sessions = sessions.lock().await;
    if sessions
        .get(&id)
        .is_some_and(|current| Arc::ptr_eq(current, &entry))
    {
        sessions.remove(&id);
    }
    drop(sessions);
    entry.exited.store(true, Ordering::Release);
    entry.exit_notify.notify_one();
}

async fn event_monitor(entry: Arc<SessionEntry>, mut events: mpsc::Receiver<Value>) {
    while let Some(packet) = events.recv().await {
        let name = packet.get("event").and_then(Value::as_str).unwrap_or("");
        let body = packet.get("body").cloned().unwrap_or(Value::Null);
        match name {
            "stopped" => {
                let mut data = entry.data.lock().await;
                data.state = DebugSessionStateDto::Stopped;
                data.stop_reason = body
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(|text| bounded_message(text, 256));
                data.thread_id = body.get("threadId").and_then(Value::as_i64);
                data.frame_id = None;
                data.source_path = None;
                data.line = None;
            }
            "continued" => {
                let mut data = entry.data.lock().await;
                data.state = DebugSessionStateDto::Running;
                data.frame_id = None;
                data.source_path = None;
                data.line = None;
            }
            "terminated" => {
                {
                    let mut data = entry.data.lock().await;
                    data.state = DebugSessionStateDto::Terminated;
                    data.stop_reason = Some("terminated".into());
                }
                let _ = entry.kill_tx.try_send(());
            }
            "output" => {
                let category = body
                    .get("category")
                    .and_then(Value::as_str)
                    .unwrap_or("console");
                let text = body.get("output").and_then(Value::as_str).unwrap_or("");
                append_console(&entry, category, text).await;
            }
            _ => {}
        }
    }
}

fn push_console(console: &mut ConsoleBuffer, category: &str, text: &str) {
    for line in text.lines().take(MAX_DEBUG_CONSOLE_LINES + 1) {
        if console.lines.len() == MAX_DEBUG_CONSOLE_LINES {
            console.lines.pop_front();
            console.dropped = true;
        }
        let seq = console.next_seq;
        console.next_seq = console.next_seq.saturating_add(1);
        console.lines.push_back(DebugConsoleLineDto {
            seq,
            category: bounded_message(category, 64),
            text: bounded_message(line, MAX_DEBUG_CONSOLE_LINE_BYTES),
        });
    }
}

async fn append_console(entry: &Arc<SessionEntry>, category: &str, text: &str) {
    let mut console = entry.console.lock().await;
    push_console(&mut console, category, text);
}

async fn wait_for_exit(entry: &Arc<SessionEntry>, timeout: Duration) -> bool {
    tokio::time::timeout(timeout, async {
        loop {
            let notified = entry.exit_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if entry.exited.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    })
    .await
    .is_ok()
}

fn not_owner() -> DebugError {
    DebugError::new(
        "debug_session_not_owner",
        "debug session is controlled by another client",
    )
}

fn error_result(error: DebugError) -> DebugResultDto {
    DebugResultDto::Error {
        code: error.code,
        message: error.message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::debug::{DebugOperationDto, DebugRequestDto};

    const FAKE_ADAPTER_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/core/tests/fake_dap_adapter.py"
    );

    fn fake_adapter() -> DebugAdapterDef {
        DebugAdapterDef {
            id: "lldb-dap",
            languages: &["rust"],
            command: "python3",
            args: &["-u", FAKE_ADAPTER_PATH],
        }
    }

    fn exit_adapter() -> DebugAdapterDef {
        DebugAdapterDef {
            id: "lldb-dap",
            languages: &["rust"],
            command: "python3",
            args: &["-u", FAKE_ADAPTER_PATH, "exit-on-launch"],
        }
    }

    fn configuration() -> DebugConfigurationDto {
        DebugConfigurationDto {
            label: "fake".into(),
            adapter: "lldb-dap".into(),
            request: DebugLaunchKindDto::Launch,
            program: Some("main.rs".into()),
            args: Vec::new(),
            cwd: None,
            env: Default::default(),
            stop_on_entry: false,
            port: None,
        }
    }

    #[tokio::test]
    async fn breakpoint_storage_and_console_bounds_are_enforced() {
        let manager = DebugSessionManager::new();
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::create_dir_all(temp.path().join("src")).expect("source directory");
        std::fs::write(temp.path().join("src/main.rs"), "fn main() {}\n").expect("source file");
        let result = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SetBreakpoints {
                    debug_session_id: None,
                    source_path: "src/main.rs".into(),
                    lines: vec![3, 2, 3],
                },
                "owner",
            )
            .await;
        let DebugResultDto::Breakpoints { breakpoints } = result else {
            panic!("breakpoints response expected");
        };
        assert_eq!(
            breakpoints.iter().map(|p| p.line).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(manager.get_breakpoints("p", "w").await.len(), 2);

        let mut console = ConsoleBuffer::default();
        push_console(
            &mut console,
            "console",
            &"x".repeat(MAX_DEBUG_CONSOLE_LINE_BYTES + 100),
        );
        for index in 0..MAX_DEBUG_CONSOLE_LINES + 2 {
            push_console(&mut console, "console", &format!("{index}"));
        }
        assert_eq!(console.lines.len(), MAX_DEBUG_CONSOLE_LINES);
        assert!(console.dropped);
        assert!(console
            .lines
            .iter()
            .all(|line| line.text.len() <= MAX_DEBUG_CONSOLE_LINE_BYTES));
    }

    #[tokio::test]
    async fn fake_adapter_runs_dap_lifecycle_and_refuses_other_controller() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(
            temp.path().join("main.rs"),
            "fn main() {}
",
        )
        .expect("program");
        let stored = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SetBreakpoints {
                    debug_session_id: None,
                    source_path: "main.rs".into(),
                    lines: vec![3],
                },
                "owner",
            )
            .await;
        assert!(matches!(stored, DebugResultDto::Breakpoints { .. }));
        let launch = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SessionLaunch {
                    configuration: configuration(),
                },
                "owner",
            )
            .await;
        let DebugResultDto::Session { session } = launch else {
            panic!("fake DAP launch failed: {launch:?}");
        };
        assert!(manager
            .get_breakpoints("p", "w")
            .await
            .iter()
            .any(|point| point.source_path == "main.rs" && point.verified));
        let other = manager
            .control(
                "p",
                "w",
                &session.id,
                DebugControlActionDto::Continue,
                "observer",
            )
            .await;
        assert!(
            matches!(other, DebugResultDto::Error { code, .. } if code == "debug_session_not_owner")
        );
        let entry = manager
            .find_session("p", "w", &session.id)
            .await
            .expect("session exists");
        for _ in 0..100 {
            if entry.data.lock().await.state == DebugSessionStateDto::Stopped {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(entry.data.lock().await.state, DebugSessionStateDto::Stopped);
        assert!(
            matches!(manager.threads("p", "w", &session.id, "observer").await, DebugResultDto::Threads { threads, .. } if threads.len() == 1)
        );
        assert!(
            matches!(manager.stack("p", "w", &session.id, 1, "observer").await, DebugResultDto::Frames { frames, .. } if frames.len() == 1 && frames[0].line == 3)
        );
        {
            let data = entry.data.lock().await;
            assert_eq!(data.thread_id, Some(1));
            assert_eq!(
                data.frame_id, None,
                "StackGet must not update shared session state"
            );
            assert_eq!(data.source_path, None);
            assert_eq!(data.line, None);
        }
        assert!(
            matches!(manager.scopes("p", "w", &session.id, 7, "observer").await, DebugResultDto::Scopes { scopes, truncated: false } if scopes.len() == 1)
        );
        assert!(
            matches!(manager.variables("p", "w", &session.id, 9, "observer").await, DebugResultDto::Variables { variables, truncated: false } if variables.len() == 1 && variables[0].value == "42")
        );
        assert!(
            matches!(manager.evaluate("p", "w", &session.id, "x", Some(7), DebugEvaluateContextDto::Watch, "owner").await, DebugResultDto::Value { result, .. } if result == "42")
        );
        let continued = manager
            .control(
                "p",
                "w",
                &session.id,
                DebugControlActionDto::Continue,
                "owner",
            )
            .await;
        assert!(matches!(continued, DebugResultDto::Session { .. }));
        for _ in 0..100 {
            if entry.data.lock().await.state == DebugSessionStateDto::Terminated {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            entry.data.lock().await.state,
            DebugSessionStateDto::Terminated
        );
        assert!(wait_for_exit(&entry, Duration::from_secs(2)).await);
        assert!(manager.sessions.lock().await.is_empty());
        assert_eq!(manager.slots.available_permits(), MAX_DEBUG_SESSIONS);
    }

    fn configuration_with_mode(mode: &str) -> DebugConfigurationDto {
        let mut configuration = configuration();
        configuration
            .env
            .insert("CODEGG_FAKE_DAP_MODE".into(), mode.into());
        configuration
    }

    async fn wait_until_sessions_empty(manager: &DebugSessionManager) {
        for _ in 0..200 {
            if manager.sessions.lock().await.is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("debug session monitor did not remove exited session");
    }

    fn breakpoint_request(session_id: Option<&str>, lines: Vec<u32>) -> DebugOperationDto {
        DebugOperationDto::SetBreakpoints {
            debug_session_id: session_id.map(str::to_owned),
            source_path: "main.rs".into(),
            lines,
        }
    }

    async fn launch_fake_session(manager: &DebugSessionManager, root: &Path, mode: &str) -> String {
        let result = manager
            .handle_operation(
                "p",
                "w",
                root,
                DebugOperationDto::SessionLaunch {
                    configuration: configuration_with_mode(mode),
                },
                "owner",
            )
            .await;
        let DebugResultDto::Session { session } = result else {
            panic!("fake adapter launch failed: {result:?}");
        };
        session.id
    }

    async fn stop_fake_session(manager: &DebugSessionManager, root: &Path, id: &str) {
        let entry = manager
            .find_session("p", "w", id)
            .await
            .expect("fake session is registered");
        let stopped = manager
            .handle_operation(
                "p",
                "w",
                root,
                DebugOperationDto::SessionStop {
                    debug_session_id: id.into(),
                },
                "owner",
            )
            .await;
        assert!(matches!(stopped, DebugResultDto::Session { .. }));
        assert!(wait_for_exit(&entry, Duration::from_secs(2)).await);
    }

    #[tokio::test]
    async fn handle_operation_enforces_capacity_and_releases_slot_after_stop() {
        let manager = DebugSessionManager::with_capacity(1).with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let launch = |configuration| DebugOperationDto::SessionLaunch { configuration };
        let DebugResultDto::Session { session: first } = manager
            .handle_operation("p", "w", temp.path(), launch(configuration()), "owner")
            .await
        else {
            panic!("first production-path launch failed");
        };
        assert!(matches!(
            manager
                .handle_operation("p", "w", temp.path(), launch(configuration()), "owner")
                .await,
            DebugResultDto::Error { code, .. } if code == "debug_session_capacity_exhausted"
        ));
        let first_entry = manager
            .find_session("p", "w", &first.id)
            .await
            .expect("first session remains registered");
        assert!(matches!(
            manager
                .handle_operation(
                    "p",
                    "w",
                    temp.path(),
                    DebugOperationDto::SessionStop {
                        debug_session_id: first.id.clone(),
                    },
                    "owner",
                )
                .await,
            DebugResultDto::Session { .. }
        ));
        assert!(wait_for_exit(&first_entry, Duration::from_secs(2)).await);
        assert_eq!(manager.slots.available_permits(), 1);
        assert!(matches!(
            manager
                .handle_operation("p", "w", temp.path(), launch(configuration()), "owner")
                .await,
            DebugResultDto::Session { .. }
        ));
        let sessions = manager
            .sessions
            .lock()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for entry in sessions {
            let id = entry.data.lock().await.id.clone();
            let _ = manager
                .handle_operation(
                    "p",
                    "w",
                    temp.path(),
                    DebugOperationDto::SessionStop {
                        debug_session_id: id,
                    },
                    "owner",
                )
                .await;
            assert!(wait_for_exit(&entry, Duration::from_secs(2)).await);
        }
    }

    #[tokio::test]
    async fn scope_and_variable_caps_report_truncation() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let DebugResultDto::Session { session } = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SessionLaunch {
                    configuration: configuration_with_mode("many-results"),
                },
                "owner",
            )
            .await
        else {
            panic!("fake adapter launch failed");
        };
        let scopes = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::ScopesGet {
                    debug_session_id: session.id.clone(),
                    frame_id: 7,
                },
                "owner",
            )
            .await;
        assert!(matches!(
            scopes,
            DebugResultDto::Scopes { scopes, truncated: true }
                if scopes.len() == MAX_DEBUG_SCOPES
        ));
        let variables = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::VariablesGet {
                    debug_session_id: session.id.clone(),
                    variables_reference: 9,
                },
                "owner",
            )
            .await;
        assert!(matches!(
            variables,
            DebugResultDto::Variables { variables, truncated: true }
                if variables.len() == MAX_DEBUG_VARIABLES
        ));
        let entry = manager
            .find_session("p", "w", &session.id)
            .await
            .expect("session exists");
        let _ = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SessionStop {
                    debug_session_id: session.id,
                },
                "owner",
            )
            .await;
        assert!(wait_for_exit(&entry, Duration::from_secs(2)).await);
    }

    #[tokio::test]
    async fn adapter_exit_timeout_and_oversized_response_remove_sessions() {
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");

        let exited = DebugSessionManager::new().with_test_adapter(exit_adapter());
        let launch_error = exited
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SessionLaunch {
                    configuration: configuration(),
                },
                "owner",
            )
            .await;
        assert!(matches!(
            launch_error,
            DebugResultDto::Error { code, .. } if code == "debug_adapter_exited"
        ));
        wait_until_sessions_empty(&exited).await;

        for (mode, expected_code) in [
            ("hang-threads", "debug_dap_timeout"),
            ("oversize-threads", "debug_dap_frame_too_large"),
        ] {
            let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
            let DebugResultDto::Session { session } = manager
                .handle_operation(
                    "p",
                    "w",
                    temp.path(),
                    DebugOperationDto::SessionLaunch {
                        configuration: configuration_with_mode(mode),
                    },
                    "owner",
                )
                .await
            else {
                panic!("fake adapter launch failed for {mode}");
            };
            let entry = manager
                .find_session("p", "w", &session.id)
                .await
                .expect("session registered");
            let threads = manager
                .handle_operation(
                    "p",
                    "w",
                    temp.path(),
                    DebugOperationDto::ThreadsGet {
                        debug_session_id: session.id,
                    },
                    "owner",
                )
                .await;
            assert!(matches!(
                threads,
                DebugResultDto::Error { code, .. } if code == expected_code
            ));
            assert!(wait_for_exit(&entry, Duration::from_secs(2)).await);
            wait_until_sessions_empty(&manager).await;
        }
    }

    #[tokio::test]
    async fn stop_bounds_hanging_disconnect_and_completes_reaping() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let DebugResultDto::Session { session } = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SessionLaunch {
                    configuration: configuration_with_mode("hang-disconnect"),
                },
                "owner",
            )
            .await
        else {
            panic!("fake adapter launch failed");
        };
        let entry = manager
            .find_session("p", "w", &session.id)
            .await
            .expect("session exists");
        let stopped = tokio::time::timeout(
            Duration::from_secs(2),
            manager.handle_operation(
                "p",
                "w",
                temp.path(),
                DebugOperationDto::SessionStop {
                    debug_session_id: session.id,
                },
                "owner",
            ),
        )
        .await
        .expect("stop is bounded");
        assert!(matches!(
            stopped,
            DebugResultDto::Session { session } if session.state == DebugSessionStateDto::Terminated
        ));
        assert!(wait_for_exit(&entry, Duration::from_secs(2)).await);
        assert!(manager.sessions.lock().await.is_empty());
    }

    #[tokio::test]
    async fn rejected_breakpoint_set_removes_new_key_and_normal_retry_publishes() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let rejecting = launch_fake_session(&manager, temp.path(), "reject-breakpoints").await;
        let rejected = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                breakpoint_request(Some(&rejecting), vec![3]),
                "owner",
            )
            .await;
        assert!(matches!(
            rejected,
            DebugResultDto::Error { code, .. } if code == "debug_dap_error"
        ));
        assert!(manager.get_breakpoints("p", "w").await.is_empty());
        assert!(!manager
            .breakpoints
            .lock()
            .await
            .contains_key(&BreakpointKey {
                project_id: "p".into(),
                workspace_id: "w".into(),
                source_path: "main.rs".into(),
            }));
        stop_fake_session(&manager, temp.path(), &rejecting).await;

        let normal = launch_fake_session(&manager, temp.path(), "normal").await;
        let retry = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                breakpoint_request(Some(&normal), vec![3]),
                "owner",
            )
            .await;
        assert!(matches!(
            retry,
            DebugResultDto::Breakpoints { breakpoints }
                if breakpoints.len() == 1 && breakpoints[0].line == 3 && breakpoints[0].verified
        ));
        stop_fake_session(&manager, temp.path(), &normal).await;
    }

    #[tokio::test]
    async fn rejected_breakpoint_set_with_two_sessions_restores_pre_request_cache() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let normal = launch_fake_session(&manager, temp.path(), "normal").await;
        let rejecting = launch_fake_session(&manager, temp.path(), "reject-breakpoints").await;

        let result = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                breakpoint_request(None, vec![7]),
                "owner",
            )
            .await;
        assert!(matches!(
            result,
            DebugResultDto::Error { code, .. } if code == "debug_dap_error"
        ));
        assert!(manager.get_breakpoints("p", "w").await.is_empty());
        assert!(!manager
            .breakpoints
            .lock()
            .await
            .contains_key(&BreakpointKey {
                project_id: "p".into(),
                workspace_id: "w".into(),
                source_path: "main.rs".into(),
            }));

        stop_fake_session(&manager, temp.path(), &normal).await;
        stop_fake_session(&manager, temp.path(), &rejecting).await;
    }

    #[tokio::test]
    async fn failed_clear_keeps_cache_and_successful_clear_removes_it() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let rejecting_clear =
            launch_fake_session(&manager, temp.path(), "reject-empty-breakpoints").await;
        let normal = launch_fake_session(&manager, temp.path(), "normal").await;
        assert!(matches!(
            manager
                .handle_operation(
                    "p",
                    "w",
                    temp.path(),
                    breakpoint_request(None, vec![5]),
                    "owner",
                )
                .await,
            DebugResultDto::Breakpoints { .. }
        ));
        let before = manager.get_breakpoints("p", "w").await;
        assert_eq!(before.len(), 1);

        let failed_clear = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                breakpoint_request(Some(&rejecting_clear), Vec::new()),
                "owner",
            )
            .await;
        assert!(matches!(
            failed_clear,
            DebugResultDto::Error { code, .. } if code == "debug_dap_error"
        ));
        assert_eq!(manager.get_breakpoints("p", "w").await, before);

        let cleared = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                breakpoint_request(Some(&normal), Vec::new()),
                "owner",
            )
            .await;
        assert!(matches!(
            cleared,
            DebugResultDto::Breakpoints { breakpoints } if breakpoints.is_empty()
        ));
        assert!(manager.get_breakpoints("p", "w").await.is_empty());
        stop_fake_session(&manager, temp.path(), &normal).await;
        stop_fake_session(&manager, temp.path(), &rejecting_clear).await;
    }

    #[tokio::test]
    async fn failed_set_restores_prior_cache_and_restart_replays_it() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        assert!(matches!(
            manager
                .handle_operation(
                    "p",
                    "w",
                    temp.path(),
                    breakpoint_request(None, vec![2]),
                    "owner",
                )
                .await,
            DebugResultDto::Breakpoints { .. }
        ));
        let rejecting =
            launch_fake_session(&manager, temp.path(), "reject-after-first-breakpoints").await;
        let before = manager.get_breakpoints("p", "w").await;
        assert_eq!(
            before.iter().map(|point| point.line).collect::<Vec<_>>(),
            vec![2]
        );
        let failed = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                breakpoint_request(Some(&rejecting), vec![4]),
                "owner",
            )
            .await;
        assert!(matches!(
            failed,
            DebugResultDto::Error { code, .. } if code == "debug_dap_error"
        ));
        assert_eq!(manager.get_breakpoints("p", "w").await, before);
        stop_fake_session(&manager, temp.path(), &rejecting).await;

        let relaunched = launch_fake_session(&manager, temp.path(), "normal").await;
        let replayed = manager.get_breakpoints("p", "w").await;
        assert_eq!(
            replayed.iter().map(|point| point.line).collect::<Vec<_>>(),
            vec![2]
        );
        assert!(replayed[0].verified);
        stop_fake_session(&manager, temp.path(), &relaunched).await;
    }

    #[tokio::test]
    async fn timed_out_set_does_not_clobber_a_queued_successful_set() {
        let manager = Arc::new(DebugSessionManager::new().with_test_adapter(fake_adapter()));
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let hanging = launch_fake_session(&manager, temp.path(), "hang-breakpoints").await;
        let normal = launch_fake_session(&manager, temp.path(), "normal").await;
        let request_manager = Arc::clone(&manager);
        let request_root = temp.path().to_path_buf();
        let request_session = hanging.clone();
        let pending = tokio::spawn(async move {
            request_manager
                .handle_operation(
                    "p",
                    "w",
                    &request_root,
                    breakpoint_request(Some(&request_session), vec![2]),
                    "owner",
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if manager
                    .get_breakpoints("p", "w")
                    .await
                    .iter()
                    .any(|point| point.line == 2 && !point.verified)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the first set reached adapter apply");
        let newer = manager
            .handle_operation(
                "p",
                "w",
                temp.path(),
                breakpoint_request(Some(&normal), vec![3]),
                "owner",
            )
            .await;
        assert!(matches!(
            newer,
            DebugResultDto::Breakpoints { breakpoints }
                if breakpoints.len() == 1 && breakpoints[0].line == 3 && breakpoints[0].verified
        ));
        let timed_out = pending.await.expect("first request task completed");
        assert!(matches!(
            timed_out,
            DebugResultDto::Error { code, .. } if code == "debug_dap_timeout"
        ));
        let final_cache = manager.get_breakpoints("p", "w").await;
        assert_eq!(
            final_cache
                .iter()
                .map(|point| point.line)
                .collect::<Vec<_>>(),
            vec![3]
        );
        assert!(final_cache[0].verified);
        stop_fake_session(&manager, temp.path(), &normal).await;
        wait_until_sessions_empty(&manager).await;
    }

    #[tokio::test]
    async fn breakpoint_key_cap_empty_cleanup_and_session_disagreement_are_enforced() {
        let manager = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let temp = tempfile::tempdir().expect("workspace");
        std::fs::write(temp.path().join("main.rs"), "fn main() {}\n").expect("program");
        let set_breakpoints = |lines| DebugOperationDto::SetBreakpoints {
            debug_session_id: None,
            source_path: "main.rs".into(),
            lines,
        };
        assert!(matches!(
            manager
                .handle_operation("p", "w", temp.path(), set_breakpoints(vec![2]), "owner")
                .await,
            DebugResultDto::Breakpoints { .. }
        ));
        assert!(matches!(
            manager
                .handle_operation("p", "w", temp.path(), set_breakpoints(Vec::new()), "owner")
                .await,
            DebugResultDto::Breakpoints { breakpoints } if breakpoints.is_empty()
        ));
        assert!(manager.get_breakpoints("p", "w").await.is_empty());
        {
            let mut stored = manager.breakpoints.lock().await;
            for index in 0..MAX_DEBUG_BREAKPOINT_KEYS {
                stored.insert(
                    BreakpointKey {
                        project_id: "p".into(),
                        workspace_id: "w".into(),
                        source_path: format!("filler-{index}.rs"),
                    },
                    vec![DebugBreakpointDto {
                        source_path: format!("filler-{index}.rs"),
                        line: 1,
                        verified: false,
                        message: None,
                    }],
                );
            }
        }
        assert!(matches!(
            manager
                .handle_operation("p", "w", temp.path(), set_breakpoints(vec![2]), "owner")
                .await,
            DebugResultDto::Error { code, .. } if code == "debug_breakpoint_limit"
        ));

        let disagree = DebugSessionManager::new().with_test_adapter(fake_adapter());
        let launch_mode = |mode| DebugOperationDto::SessionLaunch {
            configuration: configuration_with_mode(mode),
        };
        let DebugResultDto::Session {
            session: unverified,
        } = disagree
            .handle_operation("p", "w", temp.path(), launch_mode("unverified"), "owner")
            .await
        else {
            panic!("unverified fake session launch failed");
        };
        let DebugResultDto::Session { session: verified } = disagree
            .handle_operation("p", "w", temp.path(), launch_mode("normal"), "owner")
            .await
        else {
            panic!("verified fake session launch failed");
        };
        let result = disagree
            .handle_operation("p", "w", temp.path(), set_breakpoints(vec![3]), "owner")
            .await;
        assert!(matches!(
            result,
            DebugResultDto::Breakpoints { breakpoints }
                if breakpoints.len() == 1
                    && !breakpoints[0].verified
                    && breakpoints[0].message.as_deref()
                        == Some("debug sessions disagree on breakpoint verification")
        ));
        for id in [unverified.id, verified.id] {
            if let Ok(entry) = disagree.find_session("p", "w", &id).await {
                let _ = disagree
                    .handle_operation(
                        "p",
                        "w",
                        temp.path(),
                        DebugOperationDto::SessionStop {
                            debug_session_id: id,
                        },
                        "owner",
                    )
                    .await;
                assert!(wait_for_exit(&entry, Duration::from_secs(2)).await);
            }
        }
    }

    #[test]
    fn read_operation_marker_is_not_control() {
        let operation = DebugOperationDto::ThreadsGet {
            debug_session_id: "s".into(),
        };
        assert!(!operation.is_control());
        let request = DebugRequestDto {
            project_id: "p".into(),
            workspace_id: None,
            operation,
        };
        assert!(!request.operation.is_control());
    }
}
