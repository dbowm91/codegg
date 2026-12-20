use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream as StdUnixStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use codegg_node_protocol::{
    self as wire, AttachParams, AttachResult, CancelResult, DetachParams, DetachResult,
    DirectoryCreateParams, DirectoryCreateResult, DirectoryEntry, DirectoryListParams,
    DirectoryListResult, ErrorClass, FetchOutputParams, FetchOutputResult, HealthResult,
    InitializeParams, InitializeResult, InvocationRefParams, InvocationState, InvokeParams,
    InvokeResult, IsolationFacts, IsolationProfile, NodeError, Request, Response, ShutdownResult,
};
use nix::fcntl::{Flock, FlockArg};
use nix::sys::socket::{getsockopt, sockopt};
use nix::unistd::Uid;
use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::Instant as TokioInstant;
use tokio_util::sync::CancellationToken;

const MAX_CONNECTIONS: usize = 32;
const MAX_ATTACHMENTS: usize = 128;
const CLIENT_READ_POLL: Duration = Duration::from_secs(1);
const SHUTDOWN_DRAIN: Duration = Duration::from_secs(3);
const STARTUP_POLL: Duration = Duration::from_millis(50);
const INVOCATION_TTL: Duration = Duration::from_secs(600);
const MAX_RETAINED_INVOCATIONS: usize = 512;
const CANCEL_ACK_WAIT: Duration = Duration::from_secs(3);
const CANCEL_CLEANUP_GRACE: Duration = Duration::from_secs(10);
const MAX_ERROR_MESSAGE_BYTES: usize = 16 * 1024;

#[derive(Clone)]
struct RuntimeInfo {
    backend: String,
    helper: PathBuf,
}

struct Attachment {
    registry: Arc<crate::tool::ToolRegistry>,
    working_directory: PathBuf,
    isolation: IsolationProfile,
}

struct NodeState {
    attached: Mutex<HashMap<String, Attachment>>,
    invocations: Arc<InvocationRegistry>,
    stopping: AtomicBool,
}

impl NodeState {
    fn new(output_dir: PathBuf) -> Self {
        Self {
            attached: Mutex::new(HashMap::new()),
            invocations: Arc::new(InvocationRegistry::new(output_dir, INVOCATION_TTL)),
            stopping: AtomicBool::new(false),
        }
    }
}

struct ConnectionWriter {
    stream: Mutex<StdUnixStream>,
}

impl ConnectionWriter {
    fn new(stream: StdUnixStream) -> Self {
        Self {
            stream: Mutex::new(stream),
        }
    }

    fn send(&self, response: &Response) -> bool {
        let mut stream = self
            .stream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        wire::write_frame(&mut *stream, response).is_ok()
    }

    fn close(&self) {
        let stream = self
            .stream
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }
}

struct InvocationRegistry {
    entries: Mutex<HashMap<(String, String), Arc<InvocationEntry>>>,
    output_dir: PathBuf,
    ttl: Duration,
    last_activity: Mutex<Instant>,
}

struct InvocationEntry {
    invocation_id: String,
    arguments_digest: String,
    cancel: CancellationToken,
    inner: Mutex<InvocationInner>,
    changed: Condvar,
}

struct InvocationInner {
    state: InvocationState,
    result: Option<InvokeResult>,
    artifact: Option<PathBuf>,
    completed_at: Option<Instant>,
}

impl InvocationRegistry {
    fn new(output_dir: PathBuf, ttl: Duration) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            output_dir,
            ttl,
            last_activity: Mutex::new(Instant::now()),
        }
    }

    fn touch(&self) {
        *self
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
    }

    fn last_activity(&self) -> Instant {
        *self
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn prune_locked(&self, entries: &mut HashMap<(String, String), Arc<InvocationEntry>>) {
        let ttl = self.ttl;
        entries.retain(|_, entry| {
            let mut inner = entry
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.state == InvocationState::Running {
                return true;
            }
            let expired = inner
                .completed_at
                .is_some_and(|completed| completed.elapsed() >= ttl);
            if expired {
                if let Some(path) = inner.artifact.take() {
                    let _ = fs::remove_file(path);
                }
                return false;
            }
            true
        });
    }

    fn get_or_insert(
        &self,
        root: &str,
        invocation_id: &str,
        arguments_digest: String,
    ) -> Result<(Arc<InvocationEntry>, bool), NodeError> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.prune_locked(&mut entries);
        let key = (root.to_owned(), invocation_id.to_owned());
        if let Some(existing) = entries.get(&key).cloned() {
            if existing.arguments_digest == arguments_digest {
                return Ok((existing, false));
            }
            return Err(NodeError::new(
                ErrorClass::InvocationConflict,
                "invocation id was already used with different arguments",
            ));
        }
        if entries.len() >= MAX_RETAINED_INVOCATIONS {
            return Err(NodeError::new(
                ErrorClass::Busy,
                "node invocation registry limit reached",
            ));
        }
        let entry = Arc::new(InvocationEntry::new(invocation_id, arguments_digest));
        entries.insert(key, Arc::clone(&entry));
        self.touch();
        Ok((entry, true))
    }

    fn lookup(&self, root: &str, invocation_id: &str) -> Option<Arc<InvocationEntry>> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.prune_locked(&mut entries);
        entries
            .get(&(root.to_owned(), invocation_id.to_owned()))
            .cloned()
    }

    fn active_count(&self) -> usize {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries
            .values()
            .filter(|entry| {
                entry
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .state
                    == InvocationState::Running
            })
            .count()
    }

    fn cancel_all(&self) {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for entry in entries.values() {
            if entry
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .state
                == InvocationState::Running
            {
                entry.cancel.cancel();
            }
        }
    }

    fn wait_until_idle(&self, limit: Duration) {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if self.active_count() == 0 {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl InvocationEntry {
    fn new(invocation_id: &str, arguments_digest: String) -> Self {
        Self {
            invocation_id: invocation_id.to_owned(),
            arguments_digest,
            cancel: CancellationToken::new(),
            inner: Mutex::new(InvocationInner {
                state: InvocationState::Running,
                result: None,
                artifact: None,
                completed_at: None,
            }),
            changed: Condvar::new(),
        }
    }

    fn complete(&self, result: InvokeResult, artifact: Option<PathBuf>) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if inner.state == InvocationState::Running {
            inner.state = result.state;
            inner.result = Some(result);
            inner.artifact = artifact;
            inner.completed_at = Some(Instant::now());
        }
        self.changed.notify_all();
    }

    fn snapshot(&self) -> InvokeResult {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner
            .result
            .clone()
            .unwrap_or_else(|| InvokeResult::running(&self.invocation_id))
    }

    fn state(&self) -> InvocationState {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .state
    }

    fn artifact(&self) -> (InvocationState, Option<PathBuf>) {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (inner.state, inner.artifact.clone())
    }

    fn wait_while_running(&self) -> InvokeResult {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while inner.state == InvocationState::Running {
            inner = self
                .changed
                .wait(inner)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        inner
            .result
            .clone()
            .unwrap_or_else(|| InvokeResult::running(&self.invocation_id))
    }

    fn wait_terminal(&self, limit: Duration) -> Option<InvokeResult> {
        let deadline = Instant::now() + limit;
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while inner.state == InvocationState::Running {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (guard, _) = self
                .changed
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner = guard;
        }
        inner.result.clone()
    }
}

struct ConnectionCounts {
    active: AtomicUsize,
    last_activity: Mutex<Instant>,
}

struct ActiveConnection(Arc<ConnectionCounts>);
impl Drop for ActiveConnection {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
        *self
            .0
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
    }
}

struct SocketCleanup {
    path: PathBuf,
    device: u64,
    inode: u64,
}
impl Drop for SocketCleanup {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.path) {
            if metadata.file_type().is_socket()
                && metadata.dev() == self.device
                && metadata.ino() == self.inode
            {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

pub(super) fn run(socket: Option<PathBuf>, idle_timeout: Duration) -> Result<(), NodeError> {
    let runtime = preflight()?;
    let (socket_path, node_dir) = prepare_paths(socket)?;
    let scratch = private_child_dir(&node_dir, "scratch")?;
    let output_dir = prepare_outputs_dir(&node_dir)?;
    let (execution_handle, owned_runtime) = match tokio::runtime::Handle::try_current() {
        Ok(handle) => (handle, None),
        Err(_) => {
            let owned = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("codegg-node-worker")
                .enable_all()
                .build()
                .map_err(|error| {
                    NodeError::new(
                        ErrorClass::Internal,
                        format!("start node execution runtime: {error}"),
                    )
                })?;
            let handle = owned.handle().clone();
            (handle, Some(owned))
        }
    };
    let _lock = acquire_lock(&node_dir)?;
    recover_stale_socket(&socket_path)?;
    let listener = UnixListener::bind(&socket_path).map_err(|error| {
        NodeError::new(
            ErrorClass::Busy,
            format!(
                "could not bind node socket {}: {error}",
                socket_path.display()
            ),
        )
    })?;
    fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600)).map_err(|error| {
        NodeError::new(
            ErrorClass::Internal,
            format!("could not set private socket mode: {error}"),
        )
    })?;
    listener.set_nonblocking(true).map_err(|error| {
        NodeError::new(
            ErrorClass::Internal,
            format!("could not configure socket: {error}"),
        )
    })?;
    let socket_metadata = fs::symlink_metadata(&socket_path).map_err(|error| {
        NodeError::new(
            ErrorClass::Internal,
            format!("could not inspect node socket: {error}"),
        )
    })?;
    let cleanup = SocketCleanup {
        path: socket_path.clone(),
        device: socket_metadata.dev(),
        inode: socket_metadata.ino(),
    };
    let state = Arc::new(NodeState::new(output_dir));
    let counts = Arc::new(ConnectionCounts {
        active: AtomicUsize::new(0),
        last_activity: Mutex::new(Instant::now()),
    });

    loop {
        if state.stopping.load(Ordering::Acquire) {
            break;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if counts.active.load(Ordering::Acquire) >= MAX_CONNECTIONS {
                    let mut stream = stream;
                    let _ = wire::write_frame(
                        &mut stream,
                        &Response::error(
                            serde_json::Value::Null,
                            NodeError::new(ErrorClass::Busy, "node connection limit reached"),
                        ),
                    );
                    continue;
                }
                counts.active.fetch_add(1, Ordering::AcqRel);
                *counts
                    .last_activity
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
                let active = ActiveConnection(Arc::clone(&counts));
                let state = Arc::clone(&state);
                let counts = Arc::clone(&counts);
                let runtime = runtime.clone();
                let socket_path = socket_path.clone();
                let scratch = scratch.clone();
                let execution_handle = execution_handle.clone();
                thread::spawn(move || {
                    let _active = active;
                    serve_connection(
                        stream,
                        &state,
                        &counts,
                        &runtime,
                        &socket_path,
                        &scratch,
                        &execution_handle,
                    );
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(NodeError::new(
                    ErrorClass::Internal,
                    format!("node socket accept failed: {error}"),
                ));
            }
        }
        let connection_activity = *counts
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let idle_since = connection_activity.max(state.invocations.last_activity());
        if counts.active.load(Ordering::Acquire) == 0
            && state.invocations.active_count() == 0
            && idle_since.elapsed() >= idle_timeout
        {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }

    let drain_started = Instant::now();
    while counts.active.load(Ordering::Acquire) != 0 && drain_started.elapsed() < SHUTDOWN_DRAIN {
        thread::sleep(Duration::from_millis(20));
    }
    state.invocations.cancel_all();
    state.invocations.wait_until_idle(CANCEL_CLEANUP_GRACE);
    drop(listener);
    drop(cleanup);
    if let Some(owned) = owned_runtime {
        owned.shutdown_timeout(Duration::from_secs(1));
    }
    Ok(())
}

fn preflight() -> Result<RuntimeInfo, NodeError> {
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(NodeError::new(
            ErrorClass::UnsupportedPlatform,
            "node peer-credential checks are qualified only on Linux and macOS",
        ));
    }
    let (backend, probes) = select_available_backend(
        codegg_sandbox::backend::BACKENDS
            .iter()
            .map(|backend| (backend.id.as_str(), (backend.probe)())),
    )?;
    let installation = crate::install::installation_dir().map_err(|error| {
        NodeError::new(
            ErrorClass::IsolationNotObtained,
            format!("sandbox helper installation could not be resolved after {backend} preflight: {error}"),
        )
    })?;
    let helper = crate::install::validate_installation_sibling(
        &installation,
        &crate::install::sandbox_helper_name(),
    )
    .map_err(|error| {
        NodeError::new(
            ErrorClass::IsolationNotObtained,
            format!("sandbox backend {backend} is available but its required helper is unavailable: {error}; checked {}", probes.join("; ")),
        )
    })?;
    Ok(RuntimeInfo {
        backend: backend.to_owned(),
        helper,
    })
}

fn select_available_backend(
    checks: impl IntoIterator<Item = (&'static str, Result<(), String>)>,
) -> Result<(&'static str, Vec<String>), NodeError> {
    let mut probes = Vec::new();
    let mut selected = None;
    for (backend, result) in checks {
        match result {
            Ok(()) => {
                probes.push(format!("{backend}: available"));
                if selected.is_none() {
                    selected = Some(backend);
                }
            }
            Err(reason) => probes.push(format!("{backend}: {reason}")),
        }
    }
    let backend = selected.ok_or_else(|| {
        NodeError::new(
            ErrorClass::IsolationNotObtained,
            format!(
                "no filesystem sandbox backend is available; checked {}",
                probes.join("; ")
            ),
        )
    })?;
    Ok((backend, probes))
}

fn prepare_paths(socket: Option<PathBuf>) -> Result<(PathBuf, PathBuf), NodeError> {
    let default_path = wire_default_socket()?;
    let path = socket.unwrap_or_else(|| default_path.clone());
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "socket path must be absolute and must not contain parent traversal",
        ));
    }
    let file_name = path
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| NodeError::new(ErrorClass::PathEscape, "socket path must name a file"))?;
    let requested_parent = path.parent().ok_or_else(|| {
        NodeError::new(
            ErrorClass::PathEscape,
            "socket path has no parent directory",
        )
    })?;
    if path == default_path {
        let home = dirs::home_dir().ok_or_else(|| {
            NodeError::new(
                ErrorClass::WorkspaceUnavailable,
                "user home directory is unavailable",
            )
        })?;
        let home = home.canonicalize().map_err(|error| {
            NodeError::new(
                ErrorClass::WorkspaceUnavailable,
                format!("home directory: {error}"),
            )
        })?;
        let data_dir = secure_private_directory(&home.join(".codegg"), "CodeGG node data")?;
        if !data_dir.starts_with(&home) {
            return Err(NodeError::new(
                ErrorClass::PathEscape,
                "default node data directory escapes the user home",
            ));
        }
        let node_dir = secure_private_directory(&data_dir.join("node"), "node")?;
        if node_dir.parent() != Some(data_dir.as_path()) {
            return Err(NodeError::new(
                ErrorClass::PathEscape,
                "default node directory escaped CodeGG node data",
            ));
        }
        Ok((node_dir.join(file_name), node_dir))
    } else {
        let canonical_parent = requested_parent.canonicalize().map_err(|error| {
            NodeError::new(
                ErrorClass::PathEscape,
                format!("socket parent is unavailable: {error}"),
            )
        })?;
        validate_private_directory(&canonical_parent)?;
        Ok((canonical_parent.join(file_name), canonical_parent))
    }
}

fn secure_private_directory(path: &Path, label: &str) -> Result<PathBuf, NodeError> {
    let mut ready = false;
    for _ in 0..4 {
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    return Err(NodeError::new(
                        ErrorClass::PathEscape,
                        format!("{label} path must be a real directory"),
                    ));
                }
                if metadata.uid() != Uid::current().as_raw() {
                    return Err(NodeError::new(
                        ErrorClass::PathEscape,
                        format!("{label} directory is not owned by the current uid"),
                    ));
                }
                ready = true;
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut builder = fs::DirBuilder::new();
                builder.mode(0o700);
                match builder.create(path) {
                    Ok(()) => {}
                    Err(create_error) if create_error.kind() == io::ErrorKind::AlreadyExists => {
                        continue
                    }
                    Err(create_error) => {
                        return Err(NodeError::new(
                            ErrorClass::WorkspaceUnavailable,
                            format!("create private {label} directory: {create_error}"),
                        ))
                    }
                }
            }
            Err(error) => {
                return Err(NodeError::new(
                    ErrorClass::WorkspaceUnavailable,
                    format!("inspect {label} directory: {error}"),
                ))
            }
        }
    }
    if !ready {
        return Err(NodeError::new(
            ErrorClass::Busy,
            format!("could not safely create {label} directory"),
        ));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|error| {
        NodeError::new(
            ErrorClass::Internal,
            format!("secure {label} directory: {error}"),
        )
    })?;
    validate_private_directory(path)?;
    path.canonicalize().map_err(|error| {
        NodeError::new(
            ErrorClass::PathEscape,
            format!("resolve {label} directory: {error}"),
        )
    })
}

fn wire_default_socket() -> Result<PathBuf, NodeError> {
    crate::node::default_socket_path()
}

fn validate_private_directory(path: &Path) -> Result<(), NodeError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        NodeError::new(
            ErrorClass::PathEscape,
            format!("inspect socket directory {}: {error}", path.display()),
        )
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "socket parent must be a real directory",
        ));
    }
    if metadata.uid() != Uid::current().as_raw() {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "socket parent is not owned by the current uid",
        ));
    }
    if metadata.permissions().mode() & 0o777 != 0o700 {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "socket parent must have owner-only permissions (0700)",
        ));
    }
    Ok(())
}

fn private_child_dir(parent: &Path, name: &str) -> Result<PathBuf, NodeError> {
    let child = parent.join(name);
    match fs::symlink_metadata(&child) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(NodeError::new(
                ErrorClass::PathEscape,
                format!("node {name} path must be a real directory"),
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(&child).map_err(|create_error| {
                NodeError::new(
                    ErrorClass::WorkspaceUnavailable,
                    format!("create node {name} directory: {create_error}"),
                )
            })?;
        }
        Err(error) => {
            return Err(NodeError::new(
                ErrorClass::WorkspaceUnavailable,
                format!("inspect node {name} directory: {error}"),
            ))
        }
    }
    fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).map_err(|error| {
        NodeError::new(
            ErrorClass::Internal,
            format!("secure node {name} directory: {error}"),
        )
    })?;
    validate_private_directory(&child)?;
    let canonical = child.canonicalize().map_err(|error| {
        NodeError::new(
            ErrorClass::PathEscape,
            format!("resolve node {name} directory: {error}"),
        )
    })?;
    if canonical.parent() != Some(parent) {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            format!("node {name} directory escaped its parent"),
        ));
    }
    Ok(canonical)
}

fn acquire_lock(node_dir: &Path) -> Result<Flock<File>, NodeError> {
    let path = node_dir.join("node.lock");
    if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "node lock path must not be a symlink",
        ));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&path)
        .map_err(|error| {
            NodeError::new(
                ErrorClass::WorkspaceUnavailable,
                format!("open node lock: {error}"),
            )
        })?;
    Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|(_, error)| {
        NodeError::new(
            ErrorClass::Busy,
            format!("another node process holds {}: {error}", path.display()),
        )
    })
}

fn recover_stale_socket(path: &Path) -> Result<(), NodeError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(NodeError::new(
                ErrorClass::Internal,
                format!("inspect node socket: {error}"),
            ))
        }
    };
    if metadata.file_type().is_symlink() {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "refusing symlinked node socket path",
        ));
    }
    if !metadata.file_type().is_socket() {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "existing node socket path is not a socket",
        ));
    }
    match StdUnixStream::connect(path) {
        Ok(_) => Err(NodeError::new(
            ErrorClass::Busy,
            "a node process is already serving this socket",
        )),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            fs::remove_file(path).map_err(|remove_error| {
                NodeError::new(
                    ErrorClass::Busy,
                    format!("could not remove stale node socket: {remove_error}"),
                )
            })
        }
        Err(error) => Err(NodeError::new(
            ErrorClass::Busy,
            format!("could not prove node socket is stale: {error}"),
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn serve_connection(
    stream: StdUnixStream,
    state: &Arc<NodeState>,
    counts: &Arc<ConnectionCounts>,
    runtime: &RuntimeInfo,
    socket_path: &Path,
    scratch: &Path,
    execution_handle: &tokio::runtime::Handle,
) {
    match peer_uid(&stream) {
        Ok(uid) => {
            if let Err(error) = verify_peer_uid(uid, Uid::current().as_raw()) {
                let mut stream = stream;
                let _ = wire::write_frame(
                    &mut stream,
                    &Response::error(serde_json::Value::Null, error),
                );
                return;
            }
        }
        Err(error) => {
            tracing::warn!(error = %error, "refusing node connection without verifiable peer uid");
            return;
        }
    }
    if stream.set_read_timeout(Some(CLIENT_READ_POLL)).is_err()
        || stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .is_err()
    {
        return;
    }
    let writer_stream = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    let writer = Arc::new(ConnectionWriter::new(writer_stream));
    let mut initialized = false;
    loop {
        if state.stopping.load(Ordering::Acquire) {
            return;
        }
        let raw = match wire::read_frame(&mut reader) {
            Ok(Some(raw)) => raw,
            Ok(None) => return,
            Err(wire::FrameError::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(wire::FrameError::PartialAtEof) => return,
            Err(error @ (wire::FrameError::TooLarge | wire::FrameError::InvalidJson)) => {
                let response = Response::error(
                    serde_json::Value::Null,
                    NodeError::new(ErrorClass::InvalidParams, error.to_string()),
                );
                if !writer.send(&response) {
                    return;
                }
                continue;
            }
            Err(wire::FrameError::Io(_)) => return,
        };
        *counts
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
        let request = match serde_json::from_slice::<Request>(&raw) {
            Ok(request) => request,
            Err(error) => {
                let response = Response::error(
                    serde_json::Value::Null,
                    NodeError::new(
                        ErrorClass::InvalidParams,
                        format!("invalid request: {error}"),
                    ),
                );
                if !writer.send(&response) {
                    return;
                }
                continue;
            }
        };
        if request.jsonrpc != "2.0" {
            let response = Response::error(
                request.id,
                NodeError::new(ErrorClass::ProtocolMismatch, "JSON-RPC version must be 2.0"),
            );
            if !writer.send(&response) {
                return;
            }
            continue;
        }
        let (response, shutdown) = dispatch(
            request,
            &mut initialized,
            state,
            runtime,
            socket_path,
            scratch,
            execution_handle,
            &writer,
        );
        if let Some(response) = response {
            if !writer.send(&response) {
                if shutdown {
                    state.stopping.store(true, Ordering::Release);
                }
                return;
            }
        }
        if shutdown {
            state.stopping.store(true, Ordering::Release);
            writer.close();
            return;
        }
    }
}

fn require_initialized(initialized: bool, method: &str) -> Result<(), NodeError> {
    if initialized {
        Ok(())
    } else {
        Err(NodeError::new(
            ErrorClass::ProtocolMismatch,
            format!("initialize must succeed before {method}"),
        ))
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    request: Request,
    initialized: &mut bool,
    state: &NodeState,
    runtime: &RuntimeInfo,
    socket_path: &Path,
    scratch: &Path,
    execution_handle: &tokio::runtime::Handle,
    writer: &Arc<ConnectionWriter>,
) -> (Option<Response>, bool) {
    let id = request.id;
    let finish = |result: Result<serde_json::Value, NodeError>| -> (Option<Response>, bool) {
        let response = match result {
            Ok(value) => Response::result(id.clone(), value).unwrap_or_else(|error| {
                Response::error(
                    id.clone(),
                    NodeError::new(ErrorClass::Internal, error.to_string()),
                )
            }),
            Err(error) => Response::error(id.clone(), error),
        };
        (Some(response), false)
    };
    match request.method.as_str() {
        "initialize" => finish(
            match params::<InitializeParams>(request.params) {
                Ok(params) => {
                    if params.api_version != wire::API_VERSION {
                        Err(NodeError::new(
                            ErrorClass::ProtocolMismatch,
                            format!(
                                "peer API version {} does not match node API version {}",
                                params.api_version,
                                wire::API_VERSION
                            ),
                        ))
                    } else if let Err(error) = wire::validate_capabilities(&params.capabilities) {
                        Err(error)
                    } else {
                        *initialized = true;
                        Ok(InitializeResult {
                            api_version: wire::API_VERSION,
                            codegg_version: env!("CARGO_PKG_VERSION").to_owned(),
                            build_id: option_env!("CODEGG_BUILD_ID")
                                .unwrap_or("development")
                                .to_owned(),
                            target: target_triple().to_owned(),
                            uid: Uid::current().as_raw(),
                            socket_path: socket_path.to_string_lossy().into_owned(),
                            capabilities: wire::CAPABILITIES
                                .iter()
                                .map(|value| (*value).to_owned())
                                .collect(),
                            declared_isolation: vec![
                                "read_only".to_owned(),
                                "workspace_write".to_owned(),
                            ],
                        })
                    }
                }
                Err(error) => Err(error),
            }
            .and_then(encode_result),
        ),
        "attach" => finish(
            require_initialized(*initialized, "attach")
                .and_then(|()| params::<AttachParams>(request.params))
                .and_then(|params| attach(params, state, runtime, scratch))
                .and_then(encode_result),
        ),
        "detach" => finish(
            require_initialized(*initialized, "detach")
                .and_then(|()| params::<DetachParams>(request.params))
                .map(|params| {
                    let detached = state
                        .attached
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .remove(&params.root)
                        .is_some();
                    DetachResult { detached }
                })
                .and_then(encode_result),
        ),
        "health" => finish(
            require_initialized(*initialized, "health")
                .and_then(|()| validate_empty_params(request.params))
                .map(|()| HealthResult {
                    healthy: !state.stopping.load(Ordering::Acquire),
                    attached_workspaces: state
                        .attached
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .len(),
                })
                .and_then(encode_result),
        ),
        "shutdown" => match require_initialized(*initialized, "shutdown")
            .and_then(|()| validate_empty_params(request.params))
        {
            Ok(()) => (
                Some(success(
                    id,
                    ShutdownResult {
                        shutting_down: true,
                    },
                )),
                true,
            ),
            Err(error) => finish(Err(error)),
        },
        "invoke" => match require_initialized(*initialized, "invoke")
            .and_then(|()| params::<InvokeParams>(request.params))
            .and_then(|params| {
                start_invocation(params, state, execution_handle, writer, id.clone())
            }) {
            Ok(()) => (None, false),
            Err(error) => finish(Err(error)),
        },
        "cancel" => {
            let outcome = require_initialized(*initialized, "cancel")
                .and_then(|()| params::<InvocationRefParams>(request.params))
                .and_then(|params| start_cancel(params, state, writer, id.clone()));
            match outcome {
                Ok(Some(result)) => finish(encode_result(result)),
                Ok(None) => (None, false),
                Err(error) => finish(Err(error)),
            }
        }
        "invoke_status" => finish(
            require_initialized(*initialized, "invoke_status")
                .and_then(|()| params::<InvocationRefParams>(request.params))
                .and_then(|params| {
                    wire::validate_invocation_id(&params.invocation_id)?;
                    let Some(entry) = state
                        .invocations
                        .lookup(&params.root, &params.invocation_id)
                    else {
                        return Err(NodeError::new(
                            ErrorClass::InvocationNotFound,
                            "invocation was not found on the node",
                        ));
                    };
                    encode_result(entry.snapshot())
                }),
        ),
        "fetch_output" => finish(
            require_initialized(*initialized, "fetch_output")
                .and_then(|()| params::<FetchOutputParams>(request.params))
                .and_then(|params| {
                    wire::validate_invocation_id(&params.invocation_id)?;
                    let Some(entry) = state
                        .invocations
                        .lookup(&params.root, &params.invocation_id)
                    else {
                        return Err(NodeError::new(
                            ErrorClass::InvocationNotFound,
                            "invocation was not found on the node",
                        ));
                    };
                    encode_result(fetch_output_chunk(&entry, params.offset)?)
                }),
        ),
        "directory.list" => finish(
            require_initialized(*initialized, "directory.list")
                .and_then(|()| params::<DirectoryListParams>(request.params))
                .and_then(directory_list)
                .and_then(encode_result),
        ),
        "directory.create" => finish(
            require_initialized(*initialized, "directory.create")
                .and_then(|()| params::<DirectoryCreateParams>(request.params))
                .and_then(directory_create)
                .and_then(encode_result),
        ),
        method => finish(Err(NodeError::new(
            ErrorClass::UnknownMethod,
            format!("unknown method: {method}"),
        ))),
    }
}

fn attach(
    params: AttachParams,
    state: &NodeState,
    runtime: &RuntimeInfo,
    scratch: &Path,
) -> Result<AttachResult, NodeError> {
    if state.stopping.load(Ordering::Acquire) {
        return Err(NodeError::new(
            ErrorClass::Cancelled,
            "node is shutting down",
        ));
    }
    let (root, working_directory) =
        canonical_attach_paths(&params.root, params.working_directory.as_deref())?;
    let requested_isolation = params
        .requested_isolation
        .unwrap_or(IsolationProfile::WorkspaceWrite);
    let (registry, tool_count) =
        build_registry(&root, &working_directory, scratch, requested_isolation);
    let tools = crate::tool::remote::registry_remote_tool_descriptors(&registry);
    if tool_count == 0 || tools.len() != tool_count {
        return Err(NodeError::new(
            ErrorClass::Internal,
            "canonical tool factory constructed an empty or inconsistent registry",
        ));
    }
    let obtained_isolation = IsolationFacts {
        backend: runtime.backend.clone(),
        abi: None,
        guarantees: vec![
            format!("{} backend availability probe passed", runtime.backend),
            format!(
                "installation-owned sandbox helper validated at {}",
                runtime.helper.display()
            ),
        ],
        limits: vec![
            "invocations execute against the attached ToolRegistry in the node process; per-command sandboxing is delegated to the configured tool layer and its helper"
                .to_owned(),
        ],
    };
    let result = AttachResult {
        canonical_root: root.to_string_lossy().into_owned(),
        working_directory: working_directory.to_string_lossy().into_owned(),
        tool_count,
        requested_isolation,
        obtained_isolation,
        tools,
    };
    let mut attached = state
        .attached
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.stopping.load(Ordering::Acquire) {
        return Err(NodeError::new(
            ErrorClass::Cancelled,
            "node began shutting down during attach",
        ));
    }
    if !attached.contains_key(&result.canonical_root) && attached.len() >= MAX_ATTACHMENTS {
        return Err(NodeError::new(
            ErrorClass::Busy,
            "node attachment limit reached",
        ));
    }
    attached.insert(
        result.canonical_root.clone(),
        Attachment {
            registry,
            working_directory,
            isolation: requested_isolation,
        },
    );
    Ok(result)
}

fn canonical_attach_paths(
    root: &str,
    working_directory: Option<&str>,
) -> Result<(PathBuf, PathBuf), NodeError> {
    if root.is_empty() || root.chars().any(char::is_control) {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "workspace root is empty or contains control characters",
        ));
    }
    let supplied_root = Path::new(root);
    if !supplied_root.is_absolute() {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "workspace root must be absolute",
        ));
    }
    let canonical_root = supplied_root.canonicalize().map_err(|error| {
        NodeError::new(
            ErrorClass::WorkspaceUnavailable,
            format!("workspace root is unavailable: {error}"),
        )
    })?;
    if !canonical_root.is_dir() {
        return Err(NodeError::new(
            ErrorClass::WorkspaceUnavailable,
            "workspace root is not a directory",
        ));
    }
    let working_directory = match working_directory {
        None => canonical_root.clone(),
        Some(raw) if raw.is_empty() || raw.chars().any(char::is_control) => {
            return Err(NodeError::new(
                ErrorClass::PathEscape,
                "working directory is empty or contains control characters",
            ));
        }
        Some(raw) => {
            let requested = Path::new(raw);
            let joined = if requested.is_absolute() {
                requested.to_path_buf()
            } else {
                canonical_root.join(requested)
            };
            let canonical = joined.canonicalize().map_err(|error| {
                NodeError::new(
                    ErrorClass::WorkspaceUnavailable,
                    format!("working directory is unavailable: {error}"),
                )
            })?;
            if !canonical.is_dir() || !canonical.starts_with(&canonical_root) {
                return Err(NodeError::new(
                    ErrorClass::PathEscape,
                    "working directory must be a directory inside the canonical workspace root",
                ));
            }
            canonical
        }
    };
    Ok((canonical_root, working_directory))
}

fn build_registry(
    root: &Path,
    working_directory: &Path,
    scratch: &Path,
    profile: IsolationProfile,
) -> (Arc<crate::tool::ToolRegistry>, usize) {
    let now = Utc::now();
    let record = codegg_core::workspace::WorkspaceRecord {
        id: codegg_core::workspace::WorkspaceId::new(),
        canonical_root: root.to_path_buf(),
        target: codegg_core::workspace::WorkspaceTarget::Local,
        display_name: root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        created_at: now,
        last_opened_at: now,
        archived_at: None,
    };
    let execution = codegg_core::workspace::ExecutionContext::new(
        Arc::new(record),
        None,
        tokio_util::sync::CancellationToken::new(),
    );
    let config = crate::config::schema::Config::load_or_default();
    let session_context = crate::tool::factory::SessionToolContext {
        working_directory: Some(working_directory.to_path_buf()),
        sandbox_profile: Some(match profile {
            IsolationProfile::ReadOnly => codegg_core::approval::SandboxProfile::ReadOnly,
            IsolationProfile::WorkspaceWrite => {
                codegg_core::approval::SandboxProfile::WorkspaceWrite
            }
        }),
        ..Default::default()
    };
    let (registry, _artifact_store) =
        crate::tool::factory::build_session_tool_registry_with_run_store_root(
            &config,
            None,
            "",
            None,
            crate::model_profile::types::TaskStatePolicy::default(),
            None,
            execution,
            session_context,
            Some(scratch.to_path_buf()),
        );
    let tool_count = registry.tool_names().count();
    (Arc::new(registry), tool_count)
}

struct InvocationTarget {
    registry: Arc<crate::tool::ToolRegistry>,
    working_directory: PathBuf,
    isolation: IsolationProfile,
    output_dir: PathBuf,
}

struct InvocationRequest {
    invocation_id: String,
    tool: String,
    arguments: serde_json::Value,
    timeout: Duration,
    max_inline_bytes: usize,
}

fn start_invocation(
    params: InvokeParams,
    state: &NodeState,
    execution_handle: &tokio::runtime::Handle,
    writer: &Arc<ConnectionWriter>,
    request_id: serde_json::Value,
) -> Result<(), NodeError> {
    wire::validate_invocation_id(&params.invocation_id)?;
    wire::validate_tool_name(&params.tool)?;
    if state.stopping.load(Ordering::Acquire) {
        return Err(NodeError::new(
            ErrorClass::Cancelled,
            "node is shutting down",
        ));
    }
    let target = {
        let attached = state
            .attached
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(attachment) = attached.get(&params.root) else {
            return Err(NodeError::new(
                ErrorClass::AttachmentNotFound,
                "workspace is not attached",
            ));
        };
        if attachment.registry.get(&params.tool).is_none() {
            return Err(NodeError::new(
                ErrorClass::ToolNotFound,
                format!("tool is not available on the node: {}", params.tool),
            ));
        }
        InvocationTarget {
            registry: Arc::clone(&attachment.registry),
            working_directory: attachment.working_directory.clone(),
            isolation: attachment.isolation,
            output_dir: state.invocations.output_dir.clone(),
        }
    };
    let timeout_ms = params.timeout_ms.unwrap_or(wire::DEFAULT_INVOKE_TIMEOUT_MS);
    if timeout_ms == 0 {
        return Err(NodeError::new(
            ErrorClass::InvalidParams,
            "timeoutMs must be positive",
        ));
    }
    let timeout = Duration::from_millis(timeout_ms.min(wire::MAX_INVOKE_TIMEOUT_MS));
    let max_inline_bytes = params
        .max_inline_bytes
        .unwrap_or(wire::DEFAULT_MAX_INLINE_OUTPUT_BYTES)
        .min(wire::MAX_INLINE_OUTPUT_BYTES);
    let digest = arguments_digest(&params.arguments);
    let (entry, is_new) =
        state
            .invocations
            .get_or_insert(&params.root, &params.invocation_id, digest)?;
    if is_new {
        let request = InvocationRequest {
            invocation_id: params.invocation_id.clone(),
            tool: params.tool,
            arguments: params.arguments,
            timeout,
            max_inline_bytes,
        };
        spawn_invocation(
            Arc::clone(&state.invocations),
            Arc::clone(&entry),
            request,
            target,
            execution_handle.clone(),
        );
    }
    let writer = Arc::clone(writer);
    let waiter_entry = Arc::clone(&entry);
    thread::Builder::new()
        .name("codegg-node-invoke-wait".to_owned())
        .spawn(move || {
            let result = waiter_entry.wait_while_running();
            let _ = writer.send(&success(request_id, result));
        })
        .map_err(|error| {
            NodeError::new(
                ErrorClass::Internal,
                format!("start invocation waiter: {error}"),
            )
        })?;
    Ok(())
}

fn start_cancel(
    params: InvocationRefParams,
    state: &NodeState,
    writer: &Arc<ConnectionWriter>,
    request_id: serde_json::Value,
) -> Result<Option<CancelResult>, NodeError> {
    wire::validate_invocation_id(&params.invocation_id)?;
    let Some(entry) = state
        .invocations
        .lookup(&params.root, &params.invocation_id)
    else {
        return Ok(Some(CancelResult {
            acknowledged: false,
            state: None,
        }));
    };
    match entry.state() {
        InvocationState::Completed => Ok(Some(CancelResult {
            acknowledged: false,
            state: Some(InvocationState::Completed),
        })),
        InvocationState::Cancelled => Ok(Some(CancelResult {
            acknowledged: true,
            state: Some(InvocationState::Cancelled),
        })),
        InvocationState::Running => {
            entry.cancel.cancel();
            let writer = Arc::clone(writer);
            let waiter_entry = Arc::clone(&entry);
            thread::Builder::new()
                .name("codegg-node-cancel-wait".to_owned())
                .spawn(move || {
                    let result = match waiter_entry.wait_terminal(CANCEL_ACK_WAIT) {
                        Some(outcome) => CancelResult {
                            acknowledged: outcome.state == InvocationState::Cancelled,
                            state: Some(outcome.state),
                        },
                        None => CancelResult {
                            acknowledged: false,
                            state: Some(InvocationState::Running),
                        },
                    };
                    let _ = writer.send(&success(request_id, result));
                })
                .map_err(|error| {
                    NodeError::new(
                        ErrorClass::Internal,
                        format!("start cancel waiter: {error}"),
                    )
                })?;
            Ok(None)
        }
    }
}

fn spawn_invocation(
    invocations: Arc<InvocationRegistry>,
    entry: Arc<InvocationEntry>,
    request: InvocationRequest,
    target: InvocationTarget,
    execution_handle: tokio::runtime::Handle,
) {
    execution_handle.spawn(async move {
        let (result, artifact) = execute_invocation(&target, &request, entry.cancel.clone()).await;
        entry.complete(result, artifact);
        invocations.touch();
    });
}

async fn execute_invocation(
    target: &InvocationTarget,
    request: &InvocationRequest,
    token: CancellationToken,
) -> (InvokeResult, Option<PathBuf>) {
    let mut ctx = crate::tool::backend::ToolExecutionContext::with_backend(
        crate::tool::backend::ToolBackendKind::Native,
    );
    ctx.cwd = target.working_directory.clone();
    ctx.cancellation = Some(token.clone());
    ctx.timeout_ms = Some(request.timeout.as_millis().min(u128::from(u64::MAX)) as u64);
    ctx.invocation_key = Some(request.invocation_id.clone());
    ctx.sandbox_profile = Some(
        match target.isolation {
            IsolationProfile::ReadOnly => "read_only",
            IsolationProfile::WorkspaceWrite => "workspace_write",
        }
        .to_owned(),
    );
    let tool_name = request.tool.clone();
    let registry = Arc::clone(&target.registry);
    let arguments = request.arguments.clone();
    let work = async move {
        let Some(tool) = registry.get(&tool_name) else {
            return Err(NodeError::new(
                ErrorClass::ToolNotFound,
                format!("tool is not available on the node: {tool_name}"),
            ));
        };
        execute_tool_call(tool, arguments, ctx).await
    };
    tokio::pin!(work);
    let deadline = tokio::time::Instant::now() + request.timeout;
    let mut cancelled = false;
    let mut timed_out = false;
    let outcome = loop {
        tokio::select! {
            biased;
            result = &mut work => break result,
            _ = token.cancelled(), if !cancelled && !timed_out => {
                cancelled = true;
                match tokio::time::timeout(CANCEL_CLEANUP_GRACE, &mut work).await {
                    Ok(result) => break result,
                    Err(_) => {
                        break Err(NodeError::new(
                            ErrorClass::Cancelled,
                            "invocation cancelled",
                        ))
                    }
                }
            }
            _ = tokio::time::sleep_until(deadline), if !timed_out && !cancelled => {
                timed_out = true;
                token.cancel();
                match tokio::time::timeout(CANCEL_CLEANUP_GRACE, &mut work).await {
                    Ok(result) => break result,
                    Err(_) => {
                        break Err(NodeError::new(
                            ErrorClass::Timeout,
                            "invocation timed out",
                        ))
                    }
                }
            }
        }
    };
    if timed_out {
        return (
            InvokeResult::failed(
                &request.invocation_id,
                NodeError::new(
                    ErrorClass::Timeout,
                    format!("invocation exceeded {} ms", request.timeout.as_millis()),
                ),
            ),
            None,
        );
    }
    if cancelled {
        return (
            InvokeResult::cancelled(&request.invocation_id, "invocation cancelled"),
            None,
        );
    }
    match outcome {
        Ok(output) => match store_output(
            &target.output_dir,
            &request.invocation_id,
            &output,
            request.max_inline_bytes,
        ) {
            Ok(StoredOutput::Inline(output)) => (
                InvokeResult::completed(&request.invocation_id, output, false, None),
                None,
            ),
            Ok(StoredOutput::Artifact { total_bytes, path }) => (
                InvokeResult::completed_artifact(&request.invocation_id, total_bytes),
                Some(path),
            ),
            Err(error) => (InvokeResult::failed(&request.invocation_id, error), None),
        },
        Err(error) if error.class == ErrorClass::Cancelled => (
            InvokeResult::cancelled(&request.invocation_id, "invocation cancelled"),
            None,
        ),
        Err(error) => (InvokeResult::failed(&request.invocation_id, error), None),
    }
}

async fn execute_tool_call(
    tool: &dyn crate::tool::Tool,
    arguments: serde_json::Value,
    ctx: crate::tool::backend::ToolExecutionContext,
) -> Result<String, NodeError> {
    match tool.execute_structured(arguments, Some(ctx)).await {
        Ok(result) => Ok(result.output),
        Err(error) => Err(NodeError::new(
            ErrorClass::ToolFailed,
            bounded_message(&error.to_string()),
        )),
    }
}

fn bounded_message(message: &str) -> String {
    if message.len() <= MAX_ERROR_MESSAGE_BYTES {
        return message.to_owned();
    }
    let mut end = MAX_ERROR_MESSAGE_BYTES;
    while end > 0 && !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...[truncated]", &message[..end])
}

fn arguments_digest(arguments: &serde_json::Value) -> String {
    fn canonicalize(value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(map) => {
                let mut entries: Vec<(String, serde_json::Value)> = map
                    .iter()
                    .map(|(key, value)| (key.clone(), canonicalize(value)))
                    .collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                let mut out = serde_json::Map::new();
                for (key, value) in entries {
                    out.insert(key, value);
                }
                serde_json::Value::Object(out)
            }
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(canonicalize).collect())
            }
            other => other.clone(),
        }
    }
    let canonical = canonicalize(arguments);
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    format!("{:x}", Sha256::digest(&bytes))
}

enum StoredOutput {
    Inline(String),
    Artifact { total_bytes: usize, path: PathBuf },
}

fn store_output(
    output_dir: &Path,
    invocation_id: &str,
    output: &str,
    max_inline_bytes: usize,
) -> Result<StoredOutput, NodeError> {
    let encoded_len = serde_json::to_vec(output)
        .map_err(|error| NodeError::new(ErrorClass::Internal, error.to_string()))?
        .len();
    if encoded_len <= max_inline_bytes {
        return Ok(StoredOutput::Inline(output.to_owned()));
    }
    if output.len() > wire::MAX_ARTIFACT_OUTPUT_BYTES {
        return Err(NodeError::new(
            ErrorClass::ArtifactTooLarge,
            format!(
                "tool output exceeds the {} byte artifact limit and was not retained",
                wire::MAX_ARTIFACT_OUTPUT_BYTES
            ),
        ));
    }
    let path = output_dir.join(format!("{invocation_id}.out"));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&path)
        .map_err(|error| {
            NodeError::new(
                ErrorClass::Internal,
                format!("store output artifact: {error}"),
            )
        })?;
    file.write_all(output.as_bytes())
        .and_then(|()| file.flush())
        .map_err(|error| {
            NodeError::new(
                ErrorClass::Internal,
                format!("write output artifact: {error}"),
            )
        })?;
    Ok(StoredOutput::Artifact {
        total_bytes: output.len(),
        path,
    })
}

fn fetch_output_chunk(
    entry: &InvocationEntry,
    offset: usize,
) -> Result<FetchOutputResult, NodeError> {
    let (state, artifact) = entry.artifact();
    if state == InvocationState::Running {
        return Err(NodeError::new(
            ErrorClass::OutputNotFound,
            "invocation output is not available while it is running",
        ));
    }
    let Some(path) = artifact else {
        return Err(NodeError::new(
            ErrorClass::OutputNotFound,
            "invocation has no stored output artifact",
        ));
    };
    let mut file = File::open(&path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => NodeError::new(
            ErrorClass::OutputNotFound,
            "output artifact is no longer available",
        ),
        _ => NodeError::new(ErrorClass::Internal, "output artifact is unreadable"),
    })?;
    let total_bytes = file
        .metadata()
        .map_err(|_| NodeError::new(ErrorClass::Internal, "output artifact is unreadable"))?
        .len() as usize;
    if offset > total_bytes {
        return Err(NodeError::new(
            ErrorClass::InvalidParams,
            "output offset is beyond the end of the output",
        ));
    }
    if offset == total_bytes {
        return Ok(FetchOutputResult {
            invocation_id: entry.invocation_id.clone(),
            offset,
            total_bytes,
            data: String::new(),
            next_offset: None,
            eof: true,
        });
    }
    let read_len = (total_bytes - offset).min(wire::MAX_OUTPUT_CHUNK_BYTES + 4);
    file.seek(SeekFrom::Start(offset as u64))
        .map_err(|_| NodeError::new(ErrorClass::Internal, "output artifact is unreadable"))?;
    let mut buffer = vec![0_u8; read_len];
    file.read_exact(&mut buffer)
        .map_err(|_| NodeError::new(ErrorClass::Internal, "output artifact is unreadable"))?;
    let valid_prefix = match std::str::from_utf8(&buffer) {
        Ok(_) => buffer.len(),
        Err(error) if error.valid_up_to() == 0 && error.error_len().is_some() => {
            return Err(NodeError::new(
                ErrorClass::InvalidParams,
                "output offset is not a UTF-8 character boundary",
            ));
        }
        Err(error) => error.valid_up_to(),
    };
    let limit = valid_prefix.min(wire::MAX_OUTPUT_CHUNK_BYTES);
    let mut end = limit;
    while end > 0 && std::str::from_utf8(&buffer[..end]).is_err() {
        end -= 1;
    }
    if end == 0 {
        return Err(NodeError::new(
            ErrorClass::InvalidParams,
            "output offset is not a UTF-8 character boundary",
        ));
    }
    let data = std::str::from_utf8(&buffer[..end])
        .map_err(|_| NodeError::new(ErrorClass::Internal, "output artifact is not UTF-8"))?
        .to_owned();
    let next = offset + end;
    Ok(FetchOutputResult {
        invocation_id: entry.invocation_id.clone(),
        offset,
        total_bytes,
        data,
        next_offset: if next < total_bytes { Some(next) } else { None },
        eof: next >= total_bytes,
    })
}

fn node_home_dir() -> Result<PathBuf, NodeError> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .ok_or_else(|| {
            NodeError::new(
                ErrorClass::WorkspaceUnavailable,
                "user home directory is unavailable",
            )
        })
}

fn path_escape(message: &str) -> NodeError {
    NodeError::new(ErrorClass::PathEscape, message)
}

fn map_directory_error(error: &io::Error) -> NodeError {
    match error.kind() {
        io::ErrorKind::NotFound => NodeError::new(ErrorClass::NotFound, "directory not found"),
        io::ErrorKind::PermissionDenied => {
            NodeError::new(ErrorClass::PermissionDenied, "directory is not accessible")
        }
        io::ErrorKind::AlreadyExists => {
            NodeError::new(ErrorClass::AlreadyExists, "directory already exists")
        }
        _ => NodeError::new(ErrorClass::WorkspaceUnavailable, "directory is unavailable"),
    }
}

fn resolve_directory_input(path: Option<&str>, home: &Path) -> Result<PathBuf, NodeError> {
    let raw = match path {
        None => home.to_path_buf(),
        Some(value) => {
            if value.is_empty() {
                return Err(path_escape("directory path must not be empty"));
            }
            if value.len() > wire::MAX_DIRECTORY_PATH_BYTES {
                return Err(path_escape("directory path is too long"));
            }
            if value.chars().any(char::is_control) {
                return Err(path_escape("directory path contains an invalid character"));
            }
            if value == "~" {
                home.to_path_buf()
            } else if let Some(rest) = value.strip_prefix("~/") {
                home.join(rest)
            } else {
                let candidate = PathBuf::from(value);
                if !candidate.is_absolute() {
                    return Err(path_escape("directory path must be absolute"));
                }
                candidate
            }
        }
    };
    let canonical = raw
        .canonicalize()
        .map_err(|error| map_directory_error(&error))?;
    let metadata = fs::metadata(&canonical).map_err(|error| map_directory_error(&error))?;
    if !metadata.is_dir() {
        return Err(NodeError::new(
            ErrorClass::NotADirectory,
            "requested path is not a directory",
        ));
    }
    Ok(canonical)
}

fn directory_list(params: DirectoryListParams) -> Result<DirectoryListResult, NodeError> {
    let home = node_home_dir()?;
    let target = resolve_directory_input(params.path.as_deref(), &home)?;
    let read_dir = fs::read_dir(&target).map_err(|error| map_directory_error(&error))?;
    let mut entries: Vec<DirectoryEntry> = Vec::new();
    let mut truncated = false;
    for entry in read_dir {
        if entries.len() >= wire::MAX_DIRECTORY_ENTRIES {
            truncated = true;
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let is_dir = fs::metadata(&path)
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false);
        entries.push(DirectoryEntry {
            name,
            path: path.to_string_lossy().into_owned(),
            is_dir,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(DirectoryListResult {
        path: target.to_string_lossy().into_owned(),
        parent: target
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned()),
        entries,
        truncated,
    })
}

fn directory_create(params: DirectoryCreateParams) -> Result<DirectoryCreateResult, NodeError> {
    let name = params.name;
    if name.is_empty()
        || name.len() > wire::MAX_DIRECTORY_NAME_BYTES
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.chars().any(char::is_control)
    {
        return Err(path_escape(
            "directory name must be one valid path component",
        ));
    }
    let home = node_home_dir()?;
    let parent = resolve_directory_input(Some(&params.parent), &home)?;
    let target = parent.join(&name);
    fs::create_dir(&target).map_err(|error| map_directory_error(&error))?;
    Ok(DirectoryCreateResult {
        entry: DirectoryEntry {
            name,
            path: target.to_string_lossy().into_owned(),
            is_dir: true,
        },
    })
}

fn prepare_outputs_dir(node_dir: &Path) -> Result<PathBuf, NodeError> {
    let outputs = private_child_dir(node_dir, "outputs")?;
    let read_dir = fs::read_dir(&outputs).map_err(|error| {
        NodeError::new(
            ErrorClass::WorkspaceUnavailable,
            format!("inspect node outputs directory: {error}"),
        )
    })?;
    for entry in read_dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_file() {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(outputs)
}

fn params<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, NodeError> {
    serde_json::from_value(value)
        .map_err(|error| NodeError::new(ErrorClass::InvalidParams, error.to_string()))
}

fn validate_empty_params(value: serde_json::Value) -> Result<(), NodeError> {
    match value {
        serde_json::Value::Null => Ok(()),
        serde_json::Value::Object(params) if params.is_empty() => Ok(()),
        _ => Err(NodeError::new(
            ErrorClass::InvalidParams,
            "method takes no parameters",
        )),
    }
}

fn encode_result<T: Serialize>(result: T) -> Result<serde_json::Value, NodeError> {
    serde_json::to_value(result)
        .map_err(|error| NodeError::new(ErrorClass::Internal, error.to_string()))
}

fn success<T: Serialize>(id: serde_json::Value, result: T) -> Response {
    Response::result(id.clone(), result).unwrap_or_else(|error| {
        Response::error(id, NodeError::new(ErrorClass::Internal, error.to_string()))
    })
}

fn target_triple() -> &'static str {
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(target_arch = "x86_64", target_os = "macos"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(target_arch = "aarch64", target_os = "linux"))]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(not(any(
        all(target_arch = "aarch64", target_os = "macos"),
        all(target_arch = "x86_64", target_os = "macos"),
        all(target_arch = "x86_64", target_os = "linux"),
        all(target_arch = "aarch64", target_os = "linux")
    )))]
    {
        "unsupported-unix-target"
    }
}

fn verify_peer_uid(peer_uid: u32, node_uid: u32) -> Result<(), NodeError> {
    if peer_uid == node_uid {
        Ok(())
    } else {
        Err(NodeError::new(
            ErrorClass::PeerRejected,
            format!("peer uid {peer_uid} does not match node uid {node_uid}"),
        ))
    }
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &StdUnixStream) -> Result<u32, NodeError> {
    getsockopt(stream, sockopt::PeerCredentials)
        .map(|credentials| credentials.uid())
        .map_err(|error| {
            NodeError::new(
                ErrorClass::PeerRejected,
                format!("SO_PEERCRED unavailable: {error}"),
            )
        })
}

#[cfg(target_os = "macos")]
fn peer_uid(stream: &StdUnixStream) -> Result<u32, NodeError> {
    getsockopt(stream, sockopt::LocalPeerCred)
        .map(|credentials| credentials.uid())
        .map_err(|error| {
            NodeError::new(
                ErrorClass::PeerRejected,
                format!("LOCAL_PEERCRED unavailable: {error}"),
            )
        })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peer_uid(_stream: &StdUnixStream) -> Result<u32, NodeError> {
    Err(NodeError::new(
        ErrorClass::UnsupportedPlatform,
        "peer-credential checks are unavailable on this Unix platform",
    ))
}

pub(super) async fn proxy(
    socket: Option<PathBuf>,
    no_start: bool,
    startup_timeout: Duration,
) -> Result<(), NodeError> {
    let socket = socket.unwrap_or(wire_default_socket()?);
    if !socket.is_absolute() {
        return Err(NodeError::new(
            ErrorClass::PathEscape,
            "socket path must be absolute",
        ));
    }
    let stream = match UnixStream::connect(&socket).await {
        Ok(stream) => stream,
        Err(error) if no_start => {
            return Err(NodeError::new(
                ErrorClass::RemoteLost,
                format!("node socket is unavailable and --no-start was set: {error}"),
            ));
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            start_node(&socket)?;
            connect_until_ready(&socket, startup_timeout).await?
        }
        Err(error) => {
            return Err(NodeError::new(
                ErrorClass::RemoteLost,
                format!("connect to node socket: {error}"),
            ))
        }
    };
    let (mut socket_reader, mut socket_writer) = stream.into_split();
    let (stdin_sender, mut stdin_receiver) = mpsc::channel(1);
    // Keep Tokio's uncancellable blocking stdin read off-runtime so socket closure can exit.
    let _stdin_reader = thread::Builder::new()
        .name("codegg-node-stdin".to_owned())
        .spawn(move || {
            let mut stdin = io::stdin().lock();
            let mut buffer = [0_u8; 8192];
            loop {
                match stdin.read(&mut buffer) {
                    Ok(0) => {
                        let _ = stdin_sender.blocking_send(Ok(Vec::new()));
                        break;
                    }
                    Ok(read) => {
                        if stdin_sender
                            .blocking_send(Ok(buffer[..read].to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => {
                        let _ = stdin_sender.blocking_send(Err(error));
                        break;
                    }
                }
            }
        })
        .map_err(|error| {
            NodeError::new(
                ErrorClass::Internal,
                format!("start cancellable proxy stdin reader: {error}"),
            )
        })?;
    let mut stdout = tokio::io::stdout();
    tokio::select! {
        result = copy_stdin_to_socket(&mut stdin_receiver, &mut socket_writer) => {
            result.map_err(|error| NodeError::new(ErrorClass::RemoteLost, format!("stdio to node socket failed: {error}")))?;
        }
        result = tokio::io::copy(&mut socket_reader, &mut stdout) => {
            result.map_err(|error| NodeError::new(ErrorClass::RemoteLost, format!("node socket to stdio failed: {error}")))?;
        }
    }
    Ok(())
}

async fn copy_stdin_to_socket<W>(
    stdin: &mut mpsc::Receiver<io::Result<Vec<u8>>>,
    socket: &mut W,
) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
{
    while let Some(chunk) = stdin.recv().await {
        let chunk = chunk?;
        if chunk.is_empty() {
            return Ok(());
        }
        socket.write_all(&chunk).await?;
    }
    Ok(())
}

const DEFAULT_NODE_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

fn node_process_environment(
    path: Option<std::ffi::OsString>,
    home: Option<PathBuf>,
) -> Vec<(&'static str, std::ffi::OsString)> {
    let mut environment = Vec::new();
    if let Some(home) = home {
        environment.push(("HOME", home.into_os_string()));
    }
    let path = path
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| std::ffi::OsString::from(DEFAULT_NODE_PATH));
    environment.push(("PATH", path));
    environment
}

fn node_autostart_command(executable: &Path, socket: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(executable);
    command
        .arg("node")
        .arg("--run")
        .arg("--socket")
        .arg(socket)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit());
    for (name, value) in node_process_environment(std::env::var_os("PATH"), dirs::home_dir()) {
        command.env(name, value);
    }
    command
}

fn start_node(socket: &Path) -> Result<(), NodeError> {
    let executable = std::env::current_exe().map_err(|error| {
        NodeError::new(
            ErrorClass::Internal,
            format!("resolve installed codegg executable: {error}"),
        )
    })?;
    node_autostart_command(&executable, socket)
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            NodeError::new(
                ErrorClass::Internal,
                format!("auto-start node process failed: {error}"),
            )
        })
}

async fn connect_until_ready(socket: &Path, timeout: Duration) -> Result<UnixStream, NodeError> {
    let deadline = TokioInstant::now() + timeout;
    loop {
        match UnixStream::connect(socket).await {
            Ok(stream) => return Ok(stream),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            Err(error) => {
                return Err(NodeError::new(
                    ErrorClass::RemoteLost,
                    format!("node auto-start connect failed: {error}"),
                ))
            }
        }
        if TokioInstant::now() >= deadline {
            return Err(NodeError::new(
                ErrorClass::RemoteLost,
                format!(
                    "node did not become ready within {} ms",
                    timeout.as_millis()
                ),
            ));
        }
        tokio::time::sleep(STARTUP_POLL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    use serde_json::json;
    use tempfile::tempdir;

    struct TestClient {
        reader: BufReader<StdUnixStream>,
        writer: StdUnixStream,
        next_id: u64,
    }

    impl TestClient {
        fn new(stream: StdUnixStream) -> Self {
            stream
                .set_read_timeout(Some(Duration::from_secs(30)))
                .expect("client read timeout");
            let writer = stream.try_clone().expect("clone client stream");
            Self {
                reader: BufReader::new(stream),
                writer,
                next_id: 1,
            }
        }

        fn send_request(&mut self, method: &str, params: serde_json::Value) -> u64 {
            let id = self.next_id;
            self.next_id += 1;
            let request = Request {
                jsonrpc: "2.0".to_owned(),
                id: serde_json::Value::from(id),
                method: method.to_owned(),
                params,
            };
            wire::write_frame(&mut self.writer, &request).expect("write request frame");
            id
        }

        fn read_response(&mut self) -> Response {
            let frame = wire::read_frame(&mut self.reader)
                .expect("read response frame")
                .expect("response frame present");
            serde_json::from_slice(&frame).expect("decode response")
        }

        fn call(&mut self, method: &str, params: serde_json::Value) -> Response {
            let id = self.send_request(method, params);
            loop {
                let response = self.read_response();
                if response.id == serde_json::Value::from(id) {
                    return response;
                }
            }
        }

        fn call_result<T: DeserializeOwned>(
            &mut self,
            method: &str,
            params: serde_json::Value,
        ) -> Result<T, NodeError> {
            let response = self.call(method, params);
            match (response.result, response.error) {
                (Some(result), None) => Ok(serde_json::from_value(result).expect("decode result")),
                (None, Some(error)) => Err(error),
                other => panic!("invalid response: {other:?}"),
            }
        }

        fn collect_responses(&mut self, ids: &[u64]) -> Vec<Response> {
            let mut collected = Vec::new();
            while collected.len() < ids.len() {
                let response = self.read_response();
                if response.id.as_u64().is_some_and(|id| ids.contains(&id)) {
                    collected.push(response);
                }
            }
            collected
        }
    }

    struct TestNode {
        state: Arc<NodeState>,
        handle: tokio::runtime::Handle,
        runtime_info: RuntimeInfo,
        socket_path: PathBuf,
        scratch: PathBuf,
        _runtime: tokio::runtime::Runtime,
        _scratch_dir: tempfile::TempDir,
    }

    impl TestNode {
        fn new() -> Self {
            let scratch_dir = tempdir().expect("node scratch");
            let outputs = scratch_dir.path().join("outputs");
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder.create(&outputs).expect("outputs dir");
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("node test runtime");
            let scratch = scratch_dir.path().join("scratch");
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder.create(&scratch).expect("scratch dir");
            let state = Arc::new(NodeState::new(outputs));
            Self {
                state,
                handle: runtime.handle().clone(),
                runtime_info: RuntimeInfo {
                    backend: "tested-backend".to_owned(),
                    helper: PathBuf::from("/fixture/helper"),
                },
                socket_path: PathBuf::from("/tmp/codegg-node-test.sock"),
                scratch,
                _runtime: runtime,
                _scratch_dir: scratch_dir,
            }
        }

        fn connect(&self) -> TestClient {
            let (server, client) = StdUnixStream::pair().expect("socket pair");
            let state = Arc::clone(&self.state);
            let counts = Arc::new(ConnectionCounts {
                active: AtomicUsize::new(0),
                last_activity: Mutex::new(Instant::now()),
            });
            counts.active.fetch_add(1, Ordering::AcqRel);
            let runtime_info = self.runtime_info.clone();
            let socket_path = self.socket_path.clone();
            let scratch = self.scratch.clone();
            let handle = self.handle.clone();
            thread::spawn(move || {
                serve_connection(
                    server,
                    &state,
                    &counts,
                    &runtime_info,
                    &socket_path,
                    &scratch,
                    &handle,
                );
                counts.active.fetch_sub(1, Ordering::AcqRel);
            });
            let mut client = TestClient::new(client);
            let response = client.call(
                "initialize",
                json!({
                    "apiVersion": wire::API_VERSION,
                    "buildId": "test-build",
                    "capabilities": wire::CAPABILITIES,
                }),
            );
            assert!(
                response.error.is_none(),
                "initialize failed: {:?}",
                response.error
            );
            client
        }

        fn attach(&self, client: &mut TestClient, root: &Path) -> AttachResult {
            client
                .call_result(
                    "attach",
                    json!({
                        "root": root.to_string_lossy(),
                        "requestedIsolation": "workspace_write",
                    }),
                )
                .expect("attach")
        }
    }

    fn invoke_params(
        root: &str,
        invocation_id: &str,
        tool: &str,
        arguments: serde_json::Value,
    ) -> serde_json::Value {
        json!({
            "root": root,
            "invocationId": invocation_id,
            "tool": tool,
            "arguments": arguments,
        })
    }

    fn invoke(
        client: &mut TestClient,
        root: &str,
        invocation_id: &str,
        tool: &str,
        arguments: serde_json::Value,
    ) -> InvokeResult {
        client
            .call_result(
                "invoke",
                invoke_params(root, invocation_id, tool, arguments),
            )
            .expect("invoke response")
    }

    fn wait_for_pid(pid_file: &Path) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(pid_file) {
                if let Ok(pid) = text.trim().parse::<i32>() {
                    return pid;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("child pid file was not written at {}", pid_file.display());
    }

    fn wait_for_process_exit(pid: i32) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match kill(Pid::from_raw(pid), None::<nix::sys::signal::Signal>) {
                Err(nix::errno::Errno::ESRCH) => return,
                _ => {
                    if Instant::now() >= deadline {
                        panic!("process {pid} survived invocation cancellation");
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }

    fn wait_for_file_content(path: &Path, expected: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if fs::read_to_string(path)
                .map(|text| text == expected)
                .unwrap_or(false)
            {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("file {} did not reach expected content", path.display());
    }

    #[test]
    fn rejects_relative_socket_path() {
        let error = prepare_paths(Some(PathBuf::from("relative/node.sock"))).unwrap_err();
        assert_eq!(error.class, ErrorClass::PathEscape);
    }

    #[test]
    fn rejects_world_writable_socket_parent() {
        let directory = tempdir().expect("fixture directory");
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o777))
            .expect("chmod fixture");
        let path = directory.path().join("node.sock");
        let error = prepare_paths(Some(path)).unwrap_err();
        assert_eq!(error.class, ErrorClass::PathEscape);
    }

    #[test]
    fn private_directory_has_owner_only_mode_and_rejects_symlink() {
        use std::os::unix::fs::symlink;

        let parent = tempdir().expect("parent");
        let directory = secure_private_directory(&parent.path().join("private"), "test")
            .expect("private directory");
        assert_eq!(
            fs::metadata(&directory)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let target = tempdir().expect("symlink target");
        let link = parent.path().join("link");
        symlink(target.path(), &link).expect("symlink");
        let error = secure_private_directory(&link, "test").unwrap_err();
        assert_eq!(error.class, ErrorClass::PathEscape);
    }

    #[test]
    fn lock_and_socket_recovery_refuse_live_owner_and_remove_proven_stale_socket() {
        let directory = tempdir().expect("private node directory");
        let first = acquire_lock(directory.path()).expect("first lock");
        let error = acquire_lock(directory.path()).unwrap_err();
        assert_eq!(error.class, ErrorClass::Busy);
        drop(first);

        let path = directory.path().join("node.sock");
        let listener = UnixListener::bind(&path).expect("fixture socket");
        assert_eq!(
            recover_stale_socket(&path).unwrap_err().class,
            ErrorClass::Busy
        );
        drop(listener);
        recover_stale_socket(&path).expect("stale socket recovery");
        assert!(!path.exists());
    }

    #[test]
    fn peer_uid_gate_accepts_only_the_node_uid() {
        let current = Uid::current().as_raw();
        verify_peer_uid(current, current).expect("same uid accepted");
        let other = current.wrapping_add(1);
        let error = verify_peer_uid(other, current).unwrap_err();
        assert_eq!(error.class, ErrorClass::PeerRejected);
    }

    #[test]
    fn unavailable_sandbox_backends_refuse_with_each_probe_reason() {
        let error = select_available_backend([
            ("backend-a", Err("not installed".to_owned())),
            ("backend-b", Err("kernel support unavailable".to_owned())),
        ])
        .unwrap_err();
        assert_eq!(error.class, ErrorClass::IsolationNotObtained);
        assert!(error.message.contains("backend-a: not installed"));
        assert!(error
            .message
            .contains("backend-b: kernel support unavailable"));
    }

    fn test_writer() -> Arc<ConnectionWriter> {
        let (writer, _peer) = StdUnixStream::pair().expect("socket pair");
        Arc::new(ConnectionWriter::new(writer))
    }

    #[test]
    fn lifecycle_dispatch_rejects_unknown_method_and_invalid_empty_params() {
        let scratch = tempdir().expect("scratch");
        let state = NodeState::new(scratch.path().join("outputs"));
        let runtime = RuntimeInfo {
            backend: "test-backend".to_owned(),
            helper: PathBuf::from("/test/helper"),
        };
        let directory = tempdir().expect("scratch");
        let tokio_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        let writer = test_writer();
        let mut initialized = true;
        let request = |method: &str, params: serde_json::Value| Request {
            jsonrpc: "2.0".to_owned(),
            id: serde_json::Value::from(1),
            method: method.to_owned(),
            params,
        };
        let (unknown, stopped) = dispatch(
            request("teleport", serde_json::Value::Null),
            &mut initialized,
            &state,
            &runtime,
            Path::new("/tmp/node.sock"),
            directory.path(),
            tokio_runtime.handle(),
            &writer,
        );
        assert!(!stopped);
        assert_eq!(
            unknown.expect("response").error.unwrap().class,
            ErrorClass::UnknownMethod
        );
        let (invalid, stopped) = dispatch(
            request("health", serde_json::json!({"unexpected": true})),
            &mut initialized,
            &state,
            &runtime,
            Path::new("/tmp/node.sock"),
            directory.path(),
            tokio_runtime.handle(),
            &writer,
        );
        assert!(!stopped);
        assert_eq!(
            invalid.expect("response").error.unwrap().class,
            ErrorClass::InvalidParams
        );
    }

    #[test]
    fn registry_attach_uses_node_scratch_and_reports_nonzero_count() {
        let workspace = tempdir().expect("workspace");
        let scratch = tempdir().expect("node scratch");
        let state = NodeState::new(scratch.path().join("outputs"));
        let runtime = RuntimeInfo {
            backend: "tested-backend".to_owned(),
            helper: PathBuf::from("/fixture/helper"),
        };
        let result = attach(
            AttachParams {
                root: workspace.path().to_string_lossy().into_owned(),
                working_directory: None,
                requested_isolation: Some(IsolationProfile::ReadOnly),
            },
            &state,
            &runtime,
            scratch.path(),
        )
        .expect("registry attach");
        assert!(result.tool_count > 0);
        assert_eq!(
            result.canonical_root,
            workspace
                .path()
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        );
        assert_eq!(result.requested_isolation, IsolationProfile::ReadOnly);
        assert!(result.obtained_isolation.limits[0].contains("ToolRegistry"));
        assert!(
            !workspace.path().join(".codegg/runs").exists(),
            "run store must not be rooted in the workspace"
        );
    }

    #[test]
    fn attach_reports_sorted_tool_descriptors_with_remote_classes() {
        let workspace = tempdir().expect("workspace");
        let scratch = tempdir().expect("node scratch");
        let state = NodeState::new(scratch.path().join("outputs"));
        let runtime = RuntimeInfo {
            backend: "tested-backend".to_owned(),
            helper: PathBuf::from("/fixture/helper"),
        };
        let result = attach(
            AttachParams {
                root: workspace.path().to_string_lossy().into_owned(),
                working_directory: None,
                requested_isolation: Some(IsolationProfile::ReadOnly),
            },
            &state,
            &runtime,
            scratch.path(),
        )
        .expect("registry attach");
        assert_eq!(result.tools.len(), result.tool_count);
        let names: Vec<&str> = result.tools.iter().map(|tool| tool.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
        let read = result
            .tools
            .iter()
            .find(|tool| tool.name == "read")
            .expect("read descriptor");
        assert_eq!(read.remote_class, "forwarded");
        assert_eq!(read.category, "read_only");
        assert_eq!(read.parameters["required"], json!(["path"]));
        assert_eq!(
            read.contract
                .as_ref()
                .and_then(|contract| contract["name"].as_str()),
            Some("read")
        );
        let write = result
            .tools
            .iter()
            .find(|tool| tool.name == "write")
            .expect("write descriptor");
        assert_eq!(write.remote_class, "forwarded");
        let bash = result
            .tools
            .iter()
            .find(|tool| tool.name == "bash")
            .expect("bash descriptor");
        assert_eq!(bash.remote_class, "forwarded_process");
        assert_eq!(bash.category, "shell_exec");
    }

    struct UnreachableNodeConnection;

    #[async_trait::async_trait]
    impl crate::remote::RemoteNodeConnection for UnreachableNodeConnection {
        async fn request(
            &self,
            _method: &str,
            _params: serde_json::Value,
            _timeout: Duration,
        ) -> Result<serde_json::Value, crate::remote::NodeClientError> {
            Err(crate::remote::NodeClientError::Closed(
                crate::remote::RemoteFailureCode::TransportFailure,
            ))
        }

        async fn wait_closed(&self) -> crate::remote::RemoteFailureCode {
            crate::remote::RemoteFailureCode::TransportFailure
        }

        async fn shutdown(&self) {}
    }

    #[test]
    fn coordinator_template_registry_converts_against_real_node_attach_metadata() {
        let workspace = tempdir().expect("workspace");
        let node_scratch = tempdir().expect("node scratch");
        let coordinator_scratch = tempdir().expect("coordinator scratch");
        let state = NodeState::new(node_scratch.path().join("outputs"));
        let runtime = RuntimeInfo {
            backend: "tested-backend".to_owned(),
            helper: PathBuf::from("/fixture/helper"),
        };
        let attached = attach(
            AttachParams {
                root: workspace.path().to_string_lossy().into_owned(),
                working_directory: None,
                requested_isolation: Some(IsolationProfile::WorkspaceWrite),
            },
            &state,
            &runtime,
            node_scratch.path(),
        )
        .expect("node attach");
        let template_root = coordinator_scratch.path().join("remote-coordinator");
        std::fs::create_dir_all(&template_root).expect("template root");
        let template_execution = crate::core::remote_execution::coordinator_template_execution(
            &codegg_core::workspace::WorkspaceId::new(),
            "remote-template-session",
            template_root,
            tokio_util::sync::CancellationToken::new(),
        );
        let config = crate::config::schema::Config::default();
        let (registry, _artifact_store) =
            crate::tool::factory::build_session_tool_registry_with_run_store_root(
                &config,
                None,
                "remote-template-session",
                None,
                crate::model_profile::types::TaskStatePolicy::default(),
                Some("test/model".to_string()),
                template_execution,
                crate::tool::factory::SessionToolContext {
                    working_directory: None,
                    sandbox_profile: Some(codegg_core::approval::SandboxProfile::WorkspaceWrite),
                    ..Default::default()
                },
                Some(coordinator_scratch.path().join("runs")),
            );
        let connection: Arc<dyn crate::remote::RemoteNodeConnection> =
            Arc::new(UnreachableNodeConnection);
        let attachment = crate::tool::remote::RemoteAttachment::from_attach_result(
            "rh_template",
            connection,
            attached,
        )
        .expect("attachment");
        let remote = registry
            .into_remote_registry(&attachment)
            .expect("coordinator template registry must match node metadata");
        assert!(remote.is_remote());
        for name in [
            "read",
            "write",
            "edit",
            "replace",
            "apply_patch",
            "diff",
            "glob",
            "grep",
            "list",
            "bash",
        ] {
            let tool = remote.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(
                tool.remote_class().is_forwarded(),
                "{name} must be proxied from the node, got {}",
                tool.remote_class()
            );
            assert!(
                tool.has_functional_backend(),
                "{name} proxy must advertise a functional backend"
            );
        }
    }

    #[test]
    fn attach_paths_canonicalize_and_refuse_escape() {
        let workspace = tempdir().expect("workspace");
        let nested = workspace.path().join("nested");
        fs::create_dir(&nested).expect("nested directory");
        let (root, cwd) =
            canonical_attach_paths(workspace.path().to_str().unwrap(), Some("nested")).unwrap();
        assert_eq!(root, workspace.path().canonicalize().unwrap());
        assert_eq!(cwd, nested.canonicalize().unwrap());
        let outside = tempdir().expect("outside");
        let error = canonical_attach_paths(
            workspace.path().to_str().unwrap(),
            Some(outside.path().to_str().unwrap()),
        )
        .unwrap_err();
        assert_eq!(error.class, ErrorClass::PathEscape);
    }

    #[test]
    fn attach_missing_root_has_workspace_error() {
        let error = canonical_attach_paths("/no/such/codegg-node-workspace", None).unwrap_err();
        assert_eq!(error.class, ErrorClass::WorkspaceUnavailable);
    }

    #[test]
    fn default_socket_has_an_explicit_sensitive_policy_entry() {
        let socket = crate::node::default_socket_path().expect("default node socket");
        let directory = socket.parent().expect("node socket parent");
        assert!(
            codegg_sandbox::policy::sensitive_deny_paths().contains(&directory.to_path_buf()),
            "node directory {} must remain an explicit sandbox deny root",
            directory.display()
        );
    }

    #[test]
    fn invoke_read_and_bash_execute_through_real_registry() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        fs::write(workspace.path().join("hello.txt"), "hello from node\n").expect("fixture file");
        let mut client = node.connect();
        let attached = node.attach(&mut client, workspace.path());
        let root = attached.canonical_root;

        let read = invoke(
            &mut client,
            &root,
            "inv-1",
            "read",
            json!({"path": "hello.txt"}),
        );
        assert_eq!(read.state, InvocationState::Completed);
        assert!(!read.is_error);
        assert!(read
            .output
            .as_deref()
            .unwrap_or_default()
            .contains("hello from node"));
        assert!(read.output_artifact.is_none());
        assert!(read.error.is_none());

        let bash = invoke(
            &mut client,
            &root,
            "inv-2",
            "bash",
            json!({
                "command": "printf '%s' node-created > created.txt",
                "workdir": root,
            }),
        );
        assert_eq!(bash.state, InvocationState::Completed);
        assert!(!bash.is_error, "bash invocation failed: {:?}", bash.error);
        assert_eq!(
            fs::read_to_string(workspace.path().join("created.txt")).expect("created file"),
            "node-created"
        );
    }

    #[test]
    fn duplicate_invoke_replays_result_and_conflicting_arguments_are_refused() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        let marker = workspace.path().join("marker.txt");
        let mut client = node.connect();
        let attached = node.attach(&mut client, workspace.path());
        let root = attached.canonical_root;
        let arguments = json!({
            "command": format!("printf x >> '{}'", marker.display()),
            "workdir": root,
        });

        let first = invoke(&mut client, &root, "duplicate-1", "bash", arguments.clone());
        assert_eq!(first.state, InvocationState::Completed);
        assert!(!first.is_error, "bash invocation failed: {:?}", first.error);
        let replay = invoke(&mut client, &root, "duplicate-1", "bash", arguments);
        assert_eq!(replay, first);
        assert_eq!(fs::read_to_string(&marker).expect("marker"), "x");

        let conflict = client
            .call_result::<InvokeResult>(
                "invoke",
                invoke_params(
                    &root,
                    "duplicate-1",
                    "bash",
                    json!({
                        "command": format!("printf y >> '{}'", marker.display()),
                        "workdir": root,
                    }),
                ),
            )
            .expect_err("conflicting invocation must fail");
        assert_eq!(conflict.class, ErrorClass::InvocationConflict);
        assert_eq!(fs::read_to_string(&marker).expect("marker"), "x");
    }

    #[test]
    fn invoke_refuses_missing_attachment_tool_and_maps_tool_failure() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        let mut client = node.connect();
        let attached = node.attach(&mut client, workspace.path());
        let root = attached.canonical_root;

        let missing_attachment = client
            .call_result::<InvokeResult>(
                "invoke",
                invoke_params("/unattached/root", "inv-a", "read", json!({"path": "x"})),
            )
            .expect_err("missing attachment");
        assert_eq!(missing_attachment.class, ErrorClass::AttachmentNotFound);

        let missing_tool = client
            .call_result::<InvokeResult>(
                "invoke",
                invoke_params(&root, "inv-b", "not_a_tool", json!({})),
            )
            .expect_err("missing tool");
        assert_eq!(missing_tool.class, ErrorClass::ToolNotFound);

        let invalid_id = client
            .call_result::<InvokeResult>(
                "invoke",
                invoke_params(&root, "bad id", "read", json!({"path": "x"})),
            )
            .expect_err("invalid invocation id");
        assert_eq!(invalid_id.class, ErrorClass::InvalidParams);

        let failed = invoke(
            &mut client,
            &root,
            "inv-c",
            "read",
            json!({"path": "missing.txt"}),
        );
        assert_eq!(failed.state, InvocationState::Completed);
        assert!(failed.is_error);
        assert!(failed.output.is_none());
        assert_eq!(
            failed.error.as_ref().map(|error| error.class),
            Some(ErrorClass::ToolFailed)
        );

        let unknown_status = client
            .call_result::<InvokeResult>(
                "invoke_status",
                json!({"root": root, "invocationId": "never-ran"}),
            )
            .expect_err("unknown invocation status");
        assert_eq!(unknown_status.class, ErrorClass::InvocationNotFound);
    }

    #[test]
    fn cancel_kills_forking_process_group_and_reports_acknowledged() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        let pid_file = workspace.path().join("child.pid");
        let mut client = node.connect();
        let attached = node.attach(&mut client, workspace.path());
        let root = attached.canonical_root;

        let unknown_cancel: CancelResult = client
            .call_result("cancel", json!({"root": root, "invocationId": "never-ran"}))
            .expect("cancel unknown");
        assert!(!unknown_cancel.acknowledged);
        assert_eq!(unknown_cancel.state, None);

        let command = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
        let invoke_id = client.send_request(
            "invoke",
            invoke_params(
                &root,
                "cancel-1",
                "bash",
                json!({"command": command, "workdir": root}),
            ),
        );
        let child_pid = wait_for_pid(&pid_file);
        let status: InvokeResult = client
            .call_result(
                "invoke_status",
                json!({"root": root, "invocationId": "cancel-1"}),
            )
            .expect("invocation status");
        assert_eq!(status.state, InvocationState::Running);
        assert!(status.output.is_none());

        let cancel_id =
            client.send_request("cancel", json!({"root": root, "invocationId": "cancel-1"}));
        let responses = client.collect_responses(&[invoke_id, cancel_id]);
        let cancel_response = responses
            .iter()
            .find(|response| response.id == serde_json::Value::from(cancel_id))
            .expect("cancel response");
        assert!(
            cancel_response.error.is_none(),
            "cancel failed: {:?}",
            cancel_response.error
        );
        let cancel: CancelResult =
            serde_json::from_value(cancel_response.result.clone().expect("cancel result"))
                .expect("decode cancel result");
        assert!(cancel.acknowledged);
        assert_eq!(cancel.state, Some(InvocationState::Cancelled));

        let invoke_response = responses
            .iter()
            .find(|response| response.id == serde_json::Value::from(invoke_id))
            .expect("invoke response");
        let result: InvokeResult =
            serde_json::from_value(invoke_response.result.clone().expect("invoke result"))
                .expect("decode invoke result");
        assert_eq!(result.state, InvocationState::Cancelled);
        assert!(result.is_error);
        assert_eq!(
            result.error.as_ref().map(|error| error.class),
            Some(ErrorClass::Cancelled)
        );

        wait_for_process_exit(child_pid);

        let repeat: CancelResult = client
            .call_result("cancel", json!({"root": root, "invocationId": "cancel-1"}))
            .expect("cancel terminal invocation");
        assert!(repeat.acknowledged);
        assert_eq!(repeat.state, Some(InvocationState::Cancelled));
    }

    #[test]
    fn oversized_inline_output_spills_to_private_artifact_and_fetches_in_chunks() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        let mut client = node.connect();
        let attached = node.attach(&mut client, workspace.path());
        let root = attached.canonical_root;

        let mut params = invoke_params(
            &root,
            "artifact-1",
            "bash",
            json!({"command": "yes aaaaaaaa | head -c 40000", "workdir": root}),
        );
        params["maxInlineBytes"] = json!(1024);
        let result: InvokeResult = client.call_result("invoke", params).expect("invoke");
        assert_eq!(result.state, InvocationState::Completed);
        assert!(
            !result.is_error,
            "bash invocation failed: {:?}",
            result.error
        );
        assert!(result.output.is_none());
        let artifact = result.output_artifact.as_ref().expect("artifact reference");
        assert!(artifact.total_bytes > 1024);

        let artifact_path = node.state.invocations.output_dir.join("artifact-1.out");
        let metadata = fs::metadata(&artifact_path).expect("artifact file");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);

        let fetched: FetchOutputResult = client
            .call_result(
                "fetch_output",
                json!({"root": root, "invocationId": "artifact-1", "offset": 0}),
            )
            .expect("fetch output");
        assert_eq!(fetched.invocation_id, "artifact-1");
        assert_eq!(fetched.total_bytes, artifact.total_bytes);
        assert_eq!(fetched.offset, 0);
        assert_eq!(fetched.data.len(), artifact.total_bytes);
        assert!(fetched.eof);
        assert_eq!(fetched.next_offset, None);
        assert!(fetched.data.starts_with('a'));

        let at_end: FetchOutputResult = client
            .call_result(
                "fetch_output",
                json!({
                    "root": root,
                    "invocationId": "artifact-1",
                    "offset": artifact.total_bytes,
                }),
            )
            .expect("fetch at end");
        assert!(at_end.eof);
        assert!(at_end.data.is_empty());
        assert_eq!(at_end.next_offset, None);

        let beyond = client
            .call_result::<FetchOutputResult>(
                "fetch_output",
                json!({
                    "root": root,
                    "invocationId": "artifact-1",
                    "offset": artifact.total_bytes + 1,
                }),
            )
            .expect_err("offset beyond end");
        assert_eq!(beyond.class, ErrorClass::InvalidParams);

        let inline = invoke(
            &mut client,
            &root,
            "inline-1",
            "bash",
            json!({"command": "printf hi", "workdir": root}),
        );
        assert!(inline.output.is_some());
        let no_artifact = client
            .call_result::<FetchOutputResult>(
                "fetch_output",
                json!({"root": root, "invocationId": "inline-1", "offset": 0}),
            )
            .expect_err("inline output has no artifact");
        assert_eq!(no_artifact.class, ErrorClass::OutputNotFound);
    }

    #[test]
    fn disconnect_mid_invocation_resumes_same_invocation_once() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        let marker = workspace.path().join("marker.txt");
        let mut first_client = node.connect();
        let attached = node.attach(&mut first_client, workspace.path());
        let root = attached.canonical_root.clone();
        let arguments = json!({
            "command": format!(
                "printf ran >> '{}'; sleep 0.8; printf finished",
                marker.display()
            ),
            "workdir": root,
        });

        let _pending = first_client.send_request(
            "invoke",
            invoke_params(&root, "resume-1", "bash", arguments.clone()),
        );
        wait_for_file_content(&marker, "ran");
        drop(first_client);

        let mut second_client = node.connect();
        node.attach(&mut second_client, workspace.path());
        let result = invoke(&mut second_client, &root, "resume-1", "bash", arguments);
        assert_eq!(result.state, InvocationState::Completed);
        assert!(
            !result.is_error,
            "resumed invocation failed: {:?}",
            result.error
        );
        assert!(result
            .output
            .as_deref()
            .unwrap_or_default()
            .contains("finished"));
        assert_eq!(fs::read_to_string(&marker).expect("marker"), "ran");
    }

    #[test]
    fn directory_rpc_lists_creates_and_reports_typed_errors() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        fs::create_dir(workspace.path().join("zeta")).expect("zeta");
        fs::create_dir(workspace.path().join("Alpha")).expect("Alpha");
        fs::write(workspace.path().join("file.txt"), "x").expect("file");
        let canonical = workspace
            .path()
            .canonicalize()
            .expect("canonical workspace");
        let canonical_str = canonical.to_string_lossy().into_owned();
        let mut client = node.connect();

        let listing: DirectoryListResult = client
            .call_result("directory.list", json!({"path": canonical_str}))
            .expect("directory list");
        assert_eq!(listing.path, canonical_str);
        assert_eq!(
            listing.parent,
            canonical
                .parent()
                .map(|parent| parent.to_string_lossy().into_owned())
        );
        assert!(!listing.truncated);
        let names: Vec<&str> = listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["Alpha", "zeta", "file.txt"]);
        assert!(listing.entries[0].is_dir);
        assert!(listing.entries[1].is_dir);
        assert!(!listing.entries[2].is_dir);
        assert_eq!(
            listing.entries[0].path,
            canonical.join("Alpha").to_string_lossy().into_owned()
        );

        let created: DirectoryCreateResult = client
            .call_result(
                "directory.create",
                json!({"parent": canonical_str, "name": "created"}),
            )
            .expect("directory create");
        assert_eq!(created.entry.name, "created");
        assert!(created.entry.is_dir);
        assert_eq!(
            created.entry.path,
            canonical.join("created").to_string_lossy().into_owned()
        );
        assert!(canonical.join("created").is_dir());

        let duplicate = client
            .call_result::<DirectoryCreateResult>(
                "directory.create",
                json!({"parent": canonical_str, "name": "created"}),
            )
            .expect_err("duplicate create");
        assert_eq!(duplicate.class, ErrorClass::AlreadyExists);

        for bad in ["", ".", "..", "bad/name", "bad\\name"] {
            let error = client
                .call_result::<DirectoryCreateResult>(
                    "directory.create",
                    json!({"parent": canonical_str, "name": bad}),
                )
                .expect_err("invalid directory name");
            assert_eq!(error.class, ErrorClass::PathEscape, "name {bad:?}");
        }

        let missing = client
            .call_result::<DirectoryListResult>(
                "directory.list",
                json!({"path": canonical.join("missing").to_string_lossy().into_owned()}),
            )
            .expect_err("missing directory");
        assert_eq!(missing.class, ErrorClass::NotFound);

        let not_dir = client
            .call_result::<DirectoryListResult>(
                "directory.list",
                json!({"path": canonical.join("file.txt").to_string_lossy().into_owned()}),
            )
            .expect_err("file path");
        assert_eq!(not_dir.class, ErrorClass::NotADirectory);

        let relative = client
            .call_result::<DirectoryListResult>("directory.list", json!({"path": "relative/dir"}))
            .expect_err("relative directory");
        assert_eq!(relative.class, ErrorClass::PathEscape);

        let empty = client
            .call_result::<DirectoryListResult>("directory.list", json!({"path": ""}))
            .expect_err("empty directory path");
        assert_eq!(empty.class, ErrorClass::PathEscape);
    }

    #[test]
    fn directory_list_without_path_starts_at_node_home() {
        let node = TestNode::new();
        let mut client = node.connect();
        let expected = node_home_dir()
            .expect("node home")
            .canonicalize()
            .expect("canonical home")
            .to_string_lossy()
            .into_owned();

        let implicit: DirectoryListResult = client
            .call_result("directory.list", json!({}))
            .expect("home listing");
        assert_eq!(implicit.path, expected);
        let tilde: DirectoryListResult = client
            .call_result("directory.list", json!({"path": "~"}))
            .expect("tilde listing");
        assert_eq!(tilde.path, expected);
    }

    #[test]
    fn directory_listing_caps_entries_and_sets_truncated() {
        let node = TestNode::new();
        let workspace = tempdir().expect("workspace");
        for index in 0..(wire::MAX_DIRECTORY_ENTRIES + 5) {
            fs::write(workspace.path().join(format!("entry-{index:04}.txt")), "")
                .expect("fixture entry");
        }
        let canonical = workspace
            .path()
            .canonicalize()
            .expect("canonical workspace")
            .to_string_lossy()
            .into_owned();
        let mut client = node.connect();
        let listing: DirectoryListResult = client
            .call_result("directory.list", json!({"path": canonical}))
            .expect("capped listing");
        assert_eq!(listing.entries.len(), wire::MAX_DIRECTORY_ENTRIES);
        assert!(listing.truncated);
    }

    #[test]
    fn invocation_registry_dedupes_conflicts_and_prunes_expired_artifacts() {
        let outputs = tempdir().expect("outputs");
        let registry =
            InvocationRegistry::new(outputs.path().to_path_buf(), Duration::from_millis(5));
        let (first, is_new) = registry
            .get_or_insert("root", "inv-1", "digest-a".to_owned())
            .expect("insert");
        assert!(is_new);
        let (replayed, is_new) = registry
            .get_or_insert("root", "inv-1", "digest-a".to_owned())
            .expect("replay");
        assert!(!is_new);
        assert!(Arc::ptr_eq(&first, &replayed));
        let conflict = match registry.get_or_insert("root", "inv-1", "digest-b".to_owned()) {
            Err(error) => error,
            Ok(_) => panic!("conflicting arguments must be refused"),
        };
        assert_eq!(conflict.class, ErrorClass::InvocationConflict);
        assert_eq!(registry.active_count(), 1);
        assert!(registry.lookup("root", "inv-1").is_some());
        assert!(registry.lookup("root", "inv-2").is_none());

        let artifact_path = outputs.path().join("inv-1.out");
        fs::write(&artifact_path, "artifact").expect("artifact fixture");
        first.complete(
            InvokeResult::completed_artifact("inv-1", 8),
            Some(artifact_path.clone()),
        );
        assert_eq!(registry.active_count(), 0);
        assert!(registry.lookup("root", "inv-1").is_some());

        let (second, _) = registry
            .get_or_insert("root", "inv-2", "digest-c".to_owned())
            .expect("second insert");
        registry.cancel_all();
        assert!(second.cancel.is_cancelled());
        assert_eq!(registry.active_count(), 1);

        thread::sleep(Duration::from_millis(25));
        assert!(registry.lookup("root", "inv-1").is_none());
        assert!(
            !artifact_path.exists(),
            "expired invocation must remove its output artifact"
        );
    }

    #[test]
    fn output_storage_honors_inline_artifact_and_size_bounds() {
        let outputs = tempdir().expect("outputs");
        let inline =
            match store_output(outputs.path(), "inline-1", "abc", 5).expect("inline output") {
                StoredOutput::Inline(output) => output,
                StoredOutput::Artifact { .. } => {
                    panic!("output at the inline boundary must stay inline")
                }
            };
        assert_eq!(inline, "abc");

        let content = "x".repeat(2048);
        let (total_bytes, path) = match store_output(outputs.path(), "artifact-1", &content, 1024)
            .expect("artifact output")
        {
            StoredOutput::Artifact { total_bytes, path } => (total_bytes, path),
            StoredOutput::Inline(_) => panic!("oversized output must spill to an artifact"),
        };
        assert_eq!(total_bytes, 2048);
        assert_eq!(path, outputs.path().join("artifact-1.out"));
        assert_eq!(
            fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::read_to_string(&path).expect("artifact content"),
            content
        );

        let too_large = match store_output(
            outputs.path(),
            "too-large-1",
            &"x".repeat(wire::MAX_ARTIFACT_OUTPUT_BYTES + 1),
            1,
        ) {
            Err(error) => error,
            Ok(_) => panic!("oversized artifact must fail"),
        };
        assert_eq!(too_large.class, ErrorClass::ArtifactTooLarge);
        assert!(!outputs.path().join("too-large-1.out").exists());
    }

    #[test]
    fn fetch_output_chunks_respect_utf8_boundaries() {
        let outputs = tempdir().expect("outputs");
        let tail = "é-tail";
        let big = format!("{}{}", "a".repeat(wire::MAX_OUTPUT_CHUNK_BYTES - 1), tail);
        let (total_bytes, path) =
            match store_output(outputs.path(), "chunked-1", &big, 16).expect("store artifact") {
                StoredOutput::Artifact { total_bytes, path } => (total_bytes, path),
                StoredOutput::Inline(_) => panic!("large output must be stored as an artifact"),
            };
        assert_eq!(total_bytes, big.len());

        let entry = InvocationEntry::new("chunked-1", "digest".to_owned());
        let running = fetch_output_chunk(&entry, 0).expect_err("running invocation has no output");
        assert_eq!(running.class, ErrorClass::OutputNotFound);
        entry.complete(
            InvokeResult::completed_artifact("chunked-1", total_bytes),
            Some(path),
        );

        let first = fetch_output_chunk(&entry, 0).expect("first chunk");
        assert_eq!(first.data.len(), wire::MAX_OUTPUT_CHUNK_BYTES - 1);
        assert!(first.data.bytes().all(|byte| byte == b'a'));
        assert_eq!(first.next_offset, Some(wire::MAX_OUTPUT_CHUNK_BYTES - 1));
        assert!(!first.eof);

        let second = fetch_output_chunk(&entry, first.next_offset.expect("next offset"))
            .expect("second chunk");
        assert_eq!(second.data, tail);
        assert_eq!(second.next_offset, None);
        assert!(second.eof);
        assert_eq!(second.offset, wire::MAX_OUTPUT_CHUNK_BYTES - 1);
        assert_eq!(second.total_bytes, total_bytes);

        let split_char =
            fetch_output_chunk(&entry, wire::MAX_OUTPUT_CHUNK_BYTES).expect_err("split char");
        assert_eq!(split_char.class, ErrorClass::InvalidParams);

        let at_end = fetch_output_chunk(&entry, total_bytes).expect("end of output");
        assert!(at_end.eof);
        assert!(at_end.data.is_empty());
        assert_eq!(at_end.next_offset, None);

        let beyond = fetch_output_chunk(&entry, total_bytes + 1).expect_err("beyond end");
        assert_eq!(beyond.class, ErrorClass::InvalidParams);
    }

    #[test]
    fn autostarted_node_receives_only_home_and_a_nonempty_path() {
        let inherited = std::ffi::OsString::from("/opt/remote/bin:/usr/bin");
        let environment =
            node_process_environment(Some(inherited.clone()), Some(PathBuf::from("/home/tester")));
        assert_eq!(
            environment,
            vec![
                ("HOME", std::ffi::OsString::from("/home/tester")),
                ("PATH", inherited),
            ]
        );

        let fallback = node_process_environment(Some(std::ffi::OsString::new()), None);
        assert_eq!(
            fallback,
            vec![("PATH", std::ffi::OsString::from(DEFAULT_NODE_PATH))]
        );

        let command = node_autostart_command(
            Path::new("/opt/codegg/bin/codegg"),
            Path::new("/tmp/node.sock"),
        );
        let environment: Vec<_> = command.get_envs().collect();
        assert!(environment
            .iter()
            .any(|(name, value)| *name == "PATH" && value.is_some()));
        assert!(environment
            .iter()
            .all(|(name, _)| *name == "PATH" || *name == "HOME"));
    }
}
