use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream as StdUnixStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use codegg_node_protocol::{
    self as wire, AttachParams, AttachResult, DetachParams, DetachResult, ErrorClass, HealthResult,
    InitializeParams, InitializeResult, IsolationFacts, IsolationProfile, NodeError, Request,
    Response, ShutdownResult,
};
use nix::fcntl::{Flock, FlockArg};
use nix::sys::socket::{getsockopt, sockopt};
use nix::unistd::Uid;
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::Instant as TokioInstant;

const MAX_CONNECTIONS: usize = 32;
const MAX_ATTACHMENTS: usize = 128;
const CLIENT_READ_POLL: Duration = Duration::from_secs(1);
const SHUTDOWN_DRAIN: Duration = Duration::from_secs(3);
const STARTUP_POLL: Duration = Duration::from_millis(50);

#[derive(Clone)]
struct RuntimeInfo {
    backend: String,
    helper: PathBuf,
}

#[derive(Default)]
struct NodeState {
    attached: Mutex<HashMap<String, AttachResult>>,
    stopping: AtomicBool,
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
    let state = Arc::new(NodeState::default());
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
                thread::spawn(move || {
                    let _active = active;
                    serve_connection(stream, &state, &counts, &runtime, &socket_path, &scratch);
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
        let idle_since = *counts
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if counts.active.load(Ordering::Acquire) == 0 && idle_since.elapsed() >= idle_timeout {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }

    let drain_started = Instant::now();
    while counts.active.load(Ordering::Acquire) != 0 && drain_started.elapsed() < SHUTDOWN_DRAIN {
        thread::sleep(Duration::from_millis(20));
    }
    drop(listener);
    drop(cleanup);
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

fn serve_connection(
    stream: StdUnixStream,
    state: &Arc<NodeState>,
    counts: &Arc<ConnectionCounts>,
    runtime: &RuntimeInfo,
    socket_path: &Path,
    scratch: &Path,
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
    let writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    let mut writer = writer;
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
                if wire::write_frame(&mut writer, &response).is_err() {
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
                if wire::write_frame(&mut writer, &response).is_err() {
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
            if wire::write_frame(&mut writer, &response).is_err() {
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
        );
        if wire::write_frame(&mut writer, &response).is_err() {
            if shutdown {
                state.stopping.store(true, Ordering::Release);
            }
            return;
        }
        if shutdown {
            state.stopping.store(true, Ordering::Release);
            let _ = writer.shutdown(std::net::Shutdown::Both);
            return;
        }
    }
}

fn dispatch(
    request: Request,
    initialized: &mut bool,
    state: &NodeState,
    runtime: &RuntimeInfo,
    socket_path: &Path,
    scratch: &Path,
) -> (Response, bool) {
    let id = request.id;
    let result = match request.method.as_str() {
        "initialize" => match params::<InitializeParams>(request.params) {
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
        "attach" => if !*initialized {
            Err(NodeError::new(
                ErrorClass::ProtocolMismatch,
                "initialize must succeed before attach",
            ))
        } else {
            params::<AttachParams>(request.params)
                .and_then(|params| attach(params, state, runtime, scratch))
        }
        .and_then(encode_result),
        "detach" => {
            if !*initialized {
                Err(NodeError::new(
                    ErrorClass::ProtocolMismatch,
                    "initialize must succeed before detach",
                ))
            } else {
                params::<DetachParams>(request.params)
                    .map(|params| {
                        let detached = state
                            .attached
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .remove(&params.root)
                            .is_some();
                        DetachResult { detached }
                    })
                    .and_then(encode_result)
            }
        }
        "health" => {
            if !*initialized {
                Err(NodeError::new(
                    ErrorClass::ProtocolMismatch,
                    "initialize must succeed before health",
                ))
            } else {
                validate_empty_params(request.params)
                    .map(|()| HealthResult {
                        healthy: !state.stopping.load(Ordering::Acquire),
                        attached_workspaces: state
                            .attached
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .len(),
                    })
                    .and_then(encode_result)
            }
        }
        "shutdown" => {
            if !*initialized {
                Err(NodeError::new(
                    ErrorClass::ProtocolMismatch,
                    "initialize must succeed before shutdown",
                ))
            } else {
                match validate_empty_params(request.params) {
                    Ok(()) => {
                        return (
                            success(
                                id,
                                ShutdownResult {
                                    shutting_down: true,
                                },
                            ),
                            true,
                        )
                    }
                    Err(error) => Err(error),
                }
            }
        }
        method => Err(NodeError::new(
            ErrorClass::UnknownMethod,
            format!("unknown method: {method}"),
        )),
    };
    let response = match result {
        Ok(value) => Response::result(id.clone(), value).unwrap_or_else(|error| {
            Response::error(id, NodeError::new(ErrorClass::Internal, error.to_string()))
        }),
        Err(error) => Response::error(id, error),
    };
    (response, false)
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
    let tool_count = build_registry(&root, &working_directory, scratch, requested_isolation);
    if tool_count == 0 {
        return Err(NodeError::new(
            ErrorClass::Internal,
            "canonical tool factory constructed an empty registry",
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
            "R003a does not dispatch tools; per-process policy application is not exercised here"
                .to_owned(),
        ],
    };
    let result = AttachResult {
        canonical_root: root.to_string_lossy().into_owned(),
        working_directory: working_directory.to_string_lossy().into_owned(),
        tool_count,
        requested_isolation,
        obtained_isolation,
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
    attached.insert(result.canonical_root.clone(), result.clone());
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
) -> usize {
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
    registry.tool_names().count()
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

fn start_node(socket: &Path) -> Result<(), NodeError> {
    let executable = std::env::current_exe().map_err(|error| {
        NodeError::new(
            ErrorClass::Internal,
            format!("resolve installed codegg executable: {error}"),
        )
    })?;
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
    if let Some(home) = dirs::home_dir() {
        command.env("HOME", home);
    }
    command.spawn().map(|_| ()).map_err(|error| {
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
    use tempfile::tempdir;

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

    #[test]
    fn lifecycle_dispatch_rejects_unknown_method_and_invalid_empty_params() {
        let state = NodeState::default();
        let runtime = RuntimeInfo {
            backend: "test-backend".to_owned(),
            helper: PathBuf::from("/test/helper"),
        };
        let directory = tempdir().expect("scratch");
        let mut initialized = true;
        let request = |method: &str, params: serde_json::Value| Request {
            jsonrpc: "2.0".to_owned(),
            id: serde_json::Value::from(1),
            method: method.to_owned(),
            params,
        };
        let (unknown, stopped) = dispatch(
            request("invoke", serde_json::Value::Null),
            &mut initialized,
            &state,
            &runtime,
            Path::new("/tmp/node.sock"),
            directory.path(),
        );
        assert!(!stopped);
        assert_eq!(unknown.error.unwrap().class, ErrorClass::UnknownMethod);
        let (invalid, stopped) = dispatch(
            request("health", serde_json::json!({"unexpected": true})),
            &mut initialized,
            &state,
            &runtime,
            Path::new("/tmp/node.sock"),
            directory.path(),
        );
        assert!(!stopped);
        assert_eq!(invalid.error.unwrap().class, ErrorClass::InvalidParams);
    }

    #[test]
    fn registry_attach_uses_node_scratch_and_reports_nonzero_count() {
        let workspace = tempdir().expect("workspace");
        let scratch = tempdir().expect("node scratch");
        let state = NodeState::default();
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
        assert!(result.obtained_isolation.limits[0].contains("does not dispatch tools"));
        assert!(
            !workspace.path().join(".codegg/runs").exists(),
            "run store must not be rooted in the workspace"
        );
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
}
