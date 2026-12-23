//! Scheduler-admitted PTY sessions are ephemeral; admission precedes child creation.
//!

//!

//!

//!

//!

//!

//!

//!

//!

//!

//!

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use codegg_core::jobs::{JobKind, ResourceRequest};
use codegg_core::workspace::{ExecutionContext, WorkspaceId};
use dashmap::DashMap;
use thiserror::Error;
#[cfg(unix)]
use tokio::io::unix::AsyncFd;
use tokio::sync::{Mutex, Notify, RwLock};
use tokio_util::sync::CancellationToken;

#[cfg(unix)]
use std::os::fd::{AsRawFd, OwnedFd};

use crate::scheduler::admission::{AdmissionController, AdmissionDecision};
use crate::scheduler::permit::{PermitDimensions, ResourcePermitGuard};

pub const DEFAULT_SCROLLBACK_BYTES: usize = 256 * 1024;

pub const MIN_SCROLLBACK_BYTES: usize = 4 * 1024;

pub const MAX_SCROLLBACK_BYTES: usize = 4 * 1024 * 1024;

pub const MAX_INPUT_WRITE_BYTES: usize = 32 * 1024;

pub const MAX_PTY_DIMENSION: u16 = 1000;

pub const MAX_ENV_OVERRIDES: usize = 64;

pub const MAX_ENV_ENTRY_BYTES: usize = 32 * 1024;

/// Dynamic-loader injection variables denied even for arbitrary PTY child binaries.
pub const PTY_HARD_DENIED_ENV_VARS: &[&str] = &[
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
];

pub const TERMINATE_GRACE: Duration = Duration::from_secs(2);

pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

pub const MAX_READ_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
}

impl PtySize {
    pub fn new(cols: u16, rows: u16) -> Result<Self, InteractiveError> {
        if cols == 0 || rows == 0 {
            return Err(InteractiveError::InvalidSize {
                cols,
                rows,
                reason: "columns and rows must be non-zero",
            });
        }
        if cols > MAX_PTY_DIMENSION || rows > MAX_PTY_DIMENSION {
            return Err(InteractiveError::InvalidSize {
                cols,
                rows,
                reason: "columns and rows exceed the supported maximum",
            });
        }
        Ok(Self { cols, rows })
    }
}

impl Default for PtySize {
    fn default() -> Self {
        Self { cols: 80, rows: 24 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InteractiveHandle(String);

impl InteractiveHandle {
    fn fresh() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }

    /// Handle shape is checked here; an unknown valid token remains a distinct lookup error.
    ///
    pub fn parse(value: &str) -> Result<Self, InteractiveError> {
        if value.is_empty() || value.len() > 128 {
            return Err(InteractiveError::InvalidArgument(
                "interactive handle has an invalid length".to_string(),
            ));
        }
        if !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(InteractiveError::InvalidArgument(
                "interactive handle has invalid characters".to_string(),
            ));
        }
        Ok(Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for InteractiveHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Lifecycle state of an interactive session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Starting,
    Running,
    Terminating,
    Exited,
}

impl SessionState {
    pub fn as_str(&self) -> &'static str {
        match self {
            SessionState::Starting => "starting",
            SessionState::Running => "running",
            SessionState::Terminating => "terminating",
            SessionState::Exited => "exited",
        }
    }

    fn is_live(&self) -> bool {
        matches!(self, SessionState::Starting | SessionState::Running)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// Tail-only scrollback uses a global byte sequence so readers can detect truncated output.
///

#[derive(Debug)]
pub struct SequenceRing {
    cap: usize,
    retained: VecDeque<u8>,
    total_bytes: u64,
}

impl SequenceRing {
    pub fn new(cap: usize) -> Result<Self, InteractiveError> {
        if cap == 0 || cap > MAX_SCROLLBACK_BYTES {
            return Err(InteractiveError::InvalidScrollback { requested: cap });
        }
        Ok(Self {
            cap,
            retained: VecDeque::with_capacity(cap.min(8192)),
            total_bytes: 0,
        })
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }

    pub fn push(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes.len() as u64);
        if bytes.len() >= self.cap {
            self.retained.clear();
            self.retained
                .extend(bytes[bytes.len() - self.cap..].iter().copied());
            return;
        }
        self.retained.extend(bytes.iter().copied());
        let excess = self.retained.len().saturating_sub(self.cap);
        self.retained.drain(..excess);
    }

    pub fn next_seq(&self) -> u64 {
        self.total_bytes
    }

    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub fn retained_bytes(&self) -> usize {
        self.retained.len()
    }

    pub fn omitted_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.retained.len() as u64)
    }

    pub fn is_truncated(&self) -> bool {
        self.omitted_bytes() > 0
    }

    pub fn base_seq(&self) -> u64 {
        self.omitted_bytes()
    }

    /// A stale cursor returns retained bytes with `gap: true` for explicit resynchronization.
    ///
    pub fn read_from(&self, seq: u64, max_bytes: usize) -> RingRead {
        let max_bytes = max_bytes.min(MAX_READ_BYTES);
        let next = self.total_bytes;
        if seq >= next {
            return RingRead {
                bytes: Vec::new(),
                next_seq: next,
                gap: false,
            };
        }
        let base = self.base_seq();
        if seq < base {
            let bytes: Vec<u8> = self.retained.iter().copied().take(max_bytes).collect();
            return RingRead {
                bytes,
                next_seq: next,
                gap: true,
            };
        }
        let offset = (seq - base) as usize;
        let bytes: Vec<u8> = self
            .retained
            .iter()
            .skip(offset)
            .copied()
            .take(max_bytes)
            .collect();
        RingRead {
            bytes,
            next_seq: next,
            gap: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RingRead {
    pub bytes: Vec<u8>,
    pub next_seq: u64,
    pub gap: bool,
}

#[derive(Debug)]
pub struct SpawnSpec {
    /// Executed directly as argv; no shell command string is constructed.
    pub argv: Vec<OsString>,
    /// Relative to the workspace root; absolute paths are refused.
    pub cwd: Option<PathBuf>,
    /// Overrides cannot restore denied command-bearing or loader-injection variables.
    pub env_overrides: Vec<(OsString, OsString)>,
    pub size: PtySize,
    pub scrollback_bytes: Option<usize>,
    /// Daemon-resolved profile; wire requests cannot set it.
    pub(crate) constrained_profile: Option<codegg_core::approval::SandboxProfile>,
    pub(crate) network_intent: codegg_core::approval::NetworkIntent,
}

impl SpawnSpec {
    pub fn new(argv: Vec<OsString>) -> Self {
        Self {
            argv,
            cwd: None,
            env_overrides: Vec::new(),
            size: PtySize::default(),
            scrollback_bytes: None,
            constrained_profile: None,
            network_intent: codegg_core::approval::NetworkIntent::LegacyUnrestricted,
        }
    }

    pub fn with_cwd(mut self, cwd: PathBuf) -> Self {
        self.cwd = Some(cwd);
        self
    }

    pub fn with_size(mut self, size: PtySize) -> Self {
        self.size = size;
        self
    }

    pub fn with_env(mut self, name: OsString, value: OsString) -> Self {
        self.env_overrides.push((name, value));
        self
    }
}

#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    pub handle: InteractiveHandle,
    pub workspace_id: WorkspaceId,
    pub workspace_root: PathBuf,
    pub command: String,
    pub state: SessionState,
    pub size: PtySize,
    pub child_pid: Option<u32>,
    pub next_seq: u64,
    pub retained_bytes: usize,
    pub total_bytes: u64,
    pub truncated: bool,
    pub exit: Option<ExitInfo>,
    pub age: Duration,
}

#[derive(Debug, Clone)]
pub struct OutputRead {
    pub bytes: Vec<u8>,
    pub next_seq: u64,
    pub gap: bool,
}

#[derive(Debug, Error)]
pub enum InteractiveError {
    #[error("interactive argv must not be empty")]
    EmptyArgv,
    #[error("interactive argv entry contains an interior NUL: {0}")]
    InvalidArgument(String),
    #[error("interactive argv exceeds the per-entry limit: {0}")]
    ArgumentTooLarge(String),
    #[error("invalid PTY size {cols}x{rows}: {reason}")]
    InvalidSize {
        cols: u16,
        rows: u16,
        reason: &'static str,
    },
    #[error("invalid scrollback request ({requested} bytes)")]
    InvalidScrollback { requested: usize },
    #[error("environment overrides exceed the per-spawn bound")]
    TooManyEnvOverrides,
    #[error("environment entry exceeds the per-entry bound")]
    EnvEntryTooLarge,
    #[error("absolute cwd is not accepted for interactive spawn; use a workspace-relative path")]
    AbsoluteCwdRejected,
    #[error("workspace policy rejected interactive spawn: {0}")]
    WorkspacePolicy(String),
    #[error("scheduler admission refused interactive spawn: {0}")]
    AdmissionBlocked(String),
    #[error("scheduler admission cannot ever satisfy interactive spawn: {0}")]
    AdmissionImpossible(String),
    #[error("interactive PTY is not supported on this platform ({platform})")]
    PlatformUnsupported { platform: &'static str },
    #[error("interactive process spawn failed: {0}")]
    SpawnFailed(String),
    /// Shared-checkout policy refused the PTY before child creation.
    #[error("interactive process launch refused: {0}")]
    ProcessDenied(String),
    #[error("unknown interactive handle")]
    UnknownHandle,
    #[error("interactive process is no longer running")]
    NotRunning,
    #[error("interactive input write exceeds the per-write bound ({len} > {bound})")]
    InputTooLarge { len: usize, bound: usize },
    #[error("interactive output read exceeds the per-read bound")]
    ReadTooLarge,
    #[error("interactive input failed: {0}")]
    WriteFailed(String),
    #[error("interactive resize failed: {0}")]
    ResizeFailed(String),
    #[error("interactive service is shutting down")]
    ShuttingDown,
    #[error("interactive termination timed out after escalation")]
    TerminateTimeout,
    #[error("interactive PTY I/O error: {0}")]
    Io(String),
}

/// One `ManagedProcess` slot; workspace mutation remains governed by the execution context.
pub fn permit_dimensions_for_interactive() -> PermitDimensions {
    let request = ResourceRequest::for_kind(JobKind::ManagedProcess);
    PermitDimensions {
        cpu_weight: request.cpu_weight,
        memory_mb_hint: request.memory_mb_hint,
        process_slots: request.process_slots,
        io_weight: request.io_weight,
        network_slots: request.network_slots,
        exclusivity_keys: Vec::new(),
        keyed_quotas: Vec::new(),
        remote_node: None,
    }
}

pub fn platform_name() -> &'static str {
    std::env::consts::OS
}

pub fn is_supported() -> bool {
    cfg!(unix)
}

struct LiveSession {
    handle: InteractiveHandle,
    workspace_id: WorkspaceId,
    workspace_root: PathBuf,
    executable_summary: String,
    size: Mutex<PtySize>,
    state: RwLock<SessionState>,
    exit: RwLock<Option<ExitInfo>>,
    ring: Arc<Mutex<SequenceRing>>,
    #[cfg(unix)]
    pty: Arc<AsyncFd<std::os::fd::OwnedFd>>,
    child: Mutex<Option<tokio::process::Child>>,
    #[cfg(unix)]
    pty_slave_keeper: Mutex<Option<OwnedFd>>,
    reader_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    reader_cancel: CancellationToken,
    #[cfg(target_os = "linux")]
    sandbox_status_task: Mutex<Option<tokio::task::JoinHandle<Result<(), String>>>>,
    child_pid: Option<u32>,
    permit: Mutex<Option<ResourcePermitGuard>>,
    notify_exit: Notify,
    cancel: CancellationToken,
    created_at: Instant,
}

struct ServiceInner {
    sessions: DashMap<String, Arc<LiveSession>>,
    admission: Arc<AdmissionController>,
    shutdown: CancellationToken,
    shutting_down: AtomicBool,
}

/// PTY service bound to daemon admission and an immutable execution context.
pub struct InteractiveProcessService {
    inner: Arc<ServiceInner>,
    /// `None` means no durable checkout reservation authority is available.
    ///
    process_admission:
        parking_lot::RwLock<Option<Arc<codegg_core::process_admission::ProcessAdmissionService>>>,
}

impl InteractiveProcessService {
    pub fn new(admission: Arc<AdmissionController>) -> Self {
        Self {
            inner: Arc::new(ServiceInner {
                sessions: DashMap::new(),
                admission,
                shutdown: CancellationToken::new(),
                shutting_down: AtomicBool::new(false),
            }),
            process_admission: parking_lot::RwLock::new(None),
        }
    }

    pub fn set_process_admission(
        &self,
        service: Arc<codegg_core::process_admission::ProcessAdmissionService>,
    ) {
        *self.process_admission.write() = Some(service);
    }

    pub fn session_count(&self) -> usize {
        self.inner.sessions.len()
    }

    pub fn is_shutting_down(&self) -> bool {
        self.inner.shutting_down.load(Ordering::SeqCst)
    }

    /// Validate and admit before PTY/child creation; earlier failures leave no live handle or permit.
    ///
    pub async fn spawn(
        &self,
        ctx: &Arc<ExecutionContext>,
        spec: SpawnSpec,
    ) -> Result<InteractiveHandle, InteractiveError> {
        if self.is_shutting_down() || self.inner.shutdown.is_cancelled() {
            return Err(InteractiveError::ShuttingDown);
        }
        validate_argv(&spec.argv)?;
        validate_env_overrides(&spec.env_overrides)?;
        let scrollback = spec.scrollback_bytes.unwrap_or(DEFAULT_SCROLLBACK_BYTES);
        if !(MIN_SCROLLBACK_BYTES..=MAX_SCROLLBACK_BYTES).contains(&scrollback) {
            return Err(InteractiveError::InvalidScrollback {
                requested: scrollback,
            });
        }
        // Validate scrollback bounds before consuming admission capacity.
        let _ = SequenceRing::new(scrollback)?;
        if let Some(cwd) = spec.cwd.as_ref() {
            if cwd.is_absolute() {
                return Err(InteractiveError::AbsoluteCwdRejected);
            }
        }
        let cwd = ctx
            .resolve_relative_cwd(spec.cwd.as_deref())
            .await
            .map_err(|error| InteractiveError::WorkspacePolicy(error.to_string()))?
            .into_local_path()
            .map_err(|error| InteractiveError::WorkspacePolicy(error.to_string()))?;
        let sandbox_spec = build_m004_pty_spec(&spec, ctx, &cwd)?;
        if !is_supported() {
            return Err(InteractiveError::PlatformUnsupported {
                platform: platform_name(),
            });
        }

        let dimensions = permit_dimensions_for_interactive();
        let permit = match self.inner.admission.try_admit_arc(&dimensions) {
            AdmissionDecision::Admitted(guard) => guard,
            AdmissionDecision::TemporarilyBlocked(reason) => {
                return Err(InteractiveError::AdmissionBlocked(format!("{reason:?}")));
            }
            AdmissionDecision::Impossible(reason) => {
                return Err(InteractiveError::AdmissionImpossible(format!("{reason:?}")));
            }
        };

        #[cfg(not(unix))]
        {
            drop(permit);
            return Err(InteractiveError::PlatformUnsupported {
                platform: platform_name(),
            });
        }

        // c005-denial: interactive-pty
        // Shared-checkout refusal precedes child creation and uses the daemon-resolved workspace root.
        //
        //
        #[cfg(unix)]
        {
            let admission_service = self.process_admission.read().clone();
            if let Some(service) = admission_service.as_ref() {
                let admission = service
                    .admit_scope(
                        &ctx.workspace_root,
                        codegg_core::process_admission::ProcessKind::Pty,
                    )
                    .await;
                match admission {
                    Ok(admission) => {
                        if let Some(denial) = admission.denial() {
                            drop(permit);
                            return Err(InteractiveError::ProcessDenied(denial.to_string()));
                        }
                    }
                    Err(failure) => {
                        drop(permit);
                        return Err(InteractiveError::ProcessDenied(format!(
                            "the process admission authority could not be consulted: {failure}"
                        )));
                    }
                }
            }
        }

        #[cfg(unix)]
        {
            let handle = InteractiveHandle::fresh();
            let executable_summary = spec
                .argv
                .first()
                .map(|entry| entry.to_string_lossy().into_owned())
                .unwrap_or_default();
            let scrollback = spec
                .scrollback_bytes
                .unwrap_or(DEFAULT_SCROLLBACK_BYTES)
                .min(MAX_SCROLLBACK_BYTES);
            let ring = SequenceRing::new(scrollback).map_err(|_| {
                InteractiveError::SpawnFailed("scrollback validation raced spawn".to_string())
            })?;
            let (master_fd, slave_fd) = open_pty_pair(spec.size)
                .map_err(|error| InteractiveError::SpawnFailed(error.to_string()))?;
            let pty = Arc::new(
                AsyncFd::new(master_fd)
                    .map_err(|error| InteractiveError::SpawnFailed(error.to_string()))?,
            );
            let ring = Arc::new(Mutex::new(ring));
            let reader_cancel = CancellationToken::new();
            let child_started = Arc::new(AtomicBool::new(false));
            let reader_task = spawn_reader_task(
                pty.clone(),
                ring.clone(),
                reader_cancel.clone(),
                child_started.clone(),
            );
            // Register the master before spawn; initial Linux EIO persists until the child inherits the slave.
            tokio::task::yield_now().await;
            let spawned = match spawn_unix_child(
                &spec,
                &cwd,
                ctx,
                handle.as_str(),
                sandbox_spec,
                &self.inner.shutdown,
                slave_fd,
            )
            .await
            {
                Ok(spawned) => spawned,
                Err(error) => {
                    reader_cancel.cancel();
                    reader_task.abort();
                    drop(permit);
                    return Err(InteractiveError::SpawnFailed(error.to_string()));
                }
            };
            child_started.store(true, Ordering::Release);
            let session = Arc::new(LiveSession {
                handle: handle.clone(),
                workspace_id: ctx.workspace_id.clone(),
                workspace_root: ctx.workspace_root.clone(),
                executable_summary,
                size: Mutex::new(spec.size),
                state: RwLock::new(SessionState::Running),
                exit: RwLock::new(None),
                ring,
                pty,
                child: Mutex::new(Some(spawned.child)),
                pty_slave_keeper: Mutex::new(Some(spawned.slave_keeper)),
                reader_task: Mutex::new(Some(reader_task)),
                reader_cancel,
                #[cfg(target_os = "linux")]
                sandbox_status_task: Mutex::new(spawned.status_task),
                child_pid: spawned.pid,
                permit: Mutex::new(Some(permit)),
                notify_exit: Notify::new(),
                cancel: CancellationToken::new(),
                created_at: Instant::now(),
            });
            self.inner
                .sessions
                .insert(handle.as_str().to_string(), session.clone());
            spawn_waiter_task(session.clone());
            Ok(handle)
        }
    }

    async fn lookup(
        &self,
        handle: &InteractiveHandle,
    ) -> Result<Arc<LiveSession>, InteractiveError> {
        self.inner
            .sessions
            .get(handle.as_str())
            .map(|entry| entry.clone())
            .ok_or(InteractiveError::UnknownHandle)
    }

    pub async fn write_input(
        &self,
        handle: &InteractiveHandle,
        bytes: &[u8],
    ) -> Result<(), InteractiveError> {
        if bytes.len() > MAX_INPUT_WRITE_BYTES {
            return Err(InteractiveError::InputTooLarge {
                len: bytes.len(),
                bound: MAX_INPUT_WRITE_BYTES,
            });
        }
        let session = self.lookup(handle).await?;
        if !session.state.read().await.is_live() {
            return Err(InteractiveError::NotRunning);
        }
        #[cfg(unix)]
        {
            write_pty_bytes(&session.pty, bytes)
                .await
                .map_err(|error| InteractiveError::WriteFailed(error.to_string()))
        }
        #[cfg(not(unix))]
        {
            Err(InteractiveError::PlatformUnsupported {
                platform: platform_name(),
            })
        }
    }

    pub async fn resize(
        &self,
        handle: &InteractiveHandle,
        size: PtySize,
    ) -> Result<(), InteractiveError> {
        let session = self.lookup(handle).await?;
        if !session.state.read().await.is_live() {
            return Err(InteractiveError::NotRunning);
        }
        #[cfg(unix)]
        {
            apply_winsize(&session.pty, size, session.child_pid)
                .map_err(|error| InteractiveError::ResizeFailed(error.to_string()))?;
        }
        #[cfg(not(unix))]
        {
            let _ = size;
            return Err(InteractiveError::PlatformUnsupported {
                platform: platform_name(),
            });
        }
        *session.size.lock().await = size;
        Ok(())
    }

    pub async fn read_output(
        &self,
        handle: &InteractiveHandle,
        from_seq: u64,
        max_bytes: usize,
    ) -> Result<OutputRead, InteractiveError> {
        if max_bytes == 0 || max_bytes > MAX_READ_BYTES {
            return Err(InteractiveError::ReadTooLarge);
        }
        let session = self.lookup(handle).await?;
        let ring = session.ring.lock().await;
        let read = ring.read_from(from_seq, max_bytes);
        Ok(OutputRead {
            bytes: read.bytes,
            next_seq: read.next_seq,
            gap: read.gap,
        })
    }

    pub async fn snapshot(
        &self,
        handle: &InteractiveHandle,
    ) -> Result<SessionSnapshot, InteractiveError> {
        let session = self.lookup(handle).await?;
        let state = *session.state.read().await;
        let exit = *session.exit.read().await;
        let size = *session.size.lock().await;
        let ring = session.ring.lock().await;
        let child_pid = match state {
            SessionState::Exited => None,
            _ => session.child_pid,
        };
        Ok(SessionSnapshot {
            handle: session.handle.clone(),
            workspace_id: session.workspace_id.clone(),
            workspace_root: session.workspace_root.clone(),
            command: session.executable_summary.clone(),
            state,
            size,
            child_pid,
            next_seq: ring.next_seq(),
            retained_bytes: ring.retained_bytes(),
            total_bytes: ring.total_bytes(),
            truncated: ring.is_truncated(),
            exit,
            age: session.created_at.elapsed(),
        })
    }

    /// Returns sorted point-in-time metadata without output bytes or secrets.
    ///
    pub async fn snapshot_all(&self) -> Vec<SessionSnapshot> {
        let mut handles: Vec<String> = self
            .inner
            .sessions
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        handles.sort();
        let mut out = Vec::with_capacity(handles.len());
        for key in handles {
            let Some(entry) = self.inner.sessions.get(&key) else {
                continue;
            };
            let session = entry.clone();
            drop(entry);
            let state = *session.state.read().await;
            let exit = *session.exit.read().await;
            let size = *session.size.lock().await;
            let ring = session.ring.lock().await;
            let child_pid = match state {
                SessionState::Exited => None,
                _ => session.child_pid,
            };
            out.push(SessionSnapshot {
                handle: session.handle.clone(),
                workspace_id: session.workspace_id.clone(),
                workspace_root: session.workspace_root.clone(),
                command: session.executable_summary.clone(),
                state,
                size,
                child_pid,
                next_seq: ring.next_seq(),
                retained_bytes: ring.retained_bytes(),
                total_bytes: ring.total_bytes(),
                truncated: ring.is_truncated(),
                exit,
                age: session.created_at.elapsed(),
            });
        }
        out
    }

    /// Termination signals the process group; scrollback remains available until removal.
    ///
    pub async fn terminate(
        &self,
        handle: &InteractiveHandle,
    ) -> Result<Option<ExitInfo>, InteractiveError> {
        self.terminate_with_grace(handle, TERMINATE_GRACE).await
    }

    pub async fn terminate_with_grace(
        &self,
        handle: &InteractiveHandle,
        grace: Duration,
    ) -> Result<Option<ExitInfo>, InteractiveError> {
        #[cfg(not(unix))]
        {
            let _ = self.lookup(handle).await?;
            let _ = grace;
            return Err(InteractiveError::PlatformUnsupported {
                platform: platform_name(),
            });
        }
        #[cfg(unix)]
        {
            let session = self.lookup(handle).await?;
            {
                let state = session.state.read().await;
                if matches!(*state, SessionState::Exited) {
                    let exit = *session.exit.read().await;
                    return Ok(exit);
                }
                if !matches!(*state, SessionState::Terminating) {
                    drop(state);
                    *session.state.write().await = SessionState::Terminating;
                }
            }
            signal_process_group(session.child_pid, libc::SIGTERM);
            let exited = tokio::time::timeout(grace, session.notify_exit.notified()).await;
            if exited.is_err() {
                signal_process_group(session.child_pid, libc::SIGKILL);
            }
            // Escalation bounds reaper wait even if the child is wedged.
            let _ = tokio::time::timeout(SHUTDOWN_GRACE, session.notify_exit.notified()).await;
            finish_session(&session).await;
            let exit = *session.exit.read().await;
            Ok(exit)
        }
    }

    /// Live sessions are terminated before their scrollback is removed.
    ///
    pub async fn remove(&self, handle: &InteractiveHandle) -> Result<(), InteractiveError> {
        let session = self.lookup(handle).await?;
        if session.state.read().await.is_live() {
            let _ = self.terminate(handle).await;
        }
        session.cancel.cancel();
        self.inner.sessions.remove(handle.as_str());
        Ok(())
    }

    pub async fn shutdown(&self) {
        if self
            .inner
            .shutting_down
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        self.inner.shutdown.cancel();
        let handles: Vec<String> = self
            .inner
            .sessions
            .iter()
            .map(|entry| entry.key().clone())
            .collect();
        for key in handles {
            if let Some(entry) = self.inner.sessions.get(&key) {
                let session = entry.clone();
                drop(entry);
                session.cancel.cancel();
                #[cfg(unix)]
                signal_process_group(session.child_pid, libc::SIGTERM);
                let _ = tokio::time::timeout(TERMINATE_GRACE, session.notify_exit.notified()).await;
                #[cfg(unix)]
                if !matches!(*session.state.read().await, SessionState::Exited) {
                    signal_process_group(session.child_pid, libc::SIGKILL);
                }
                let _ = tokio::time::timeout(SHUTDOWN_GRACE, session.notify_exit.notified()).await;
                finish_session(&session).await;
            }
        }
    }
}

impl Drop for InteractiveProcessService {
    fn drop(&mut self) {
        self.inner.shutdown.cancel();
        // Drop cannot await the reaper; kill any still-tracked process group.
        #[cfg(unix)]
        for entry in self.inner.sessions.iter() {
            signal_process_group(entry.child_pid, libc::SIGKILL);
        }
    }
}

fn validate_argv(argv: &[OsString]) -> Result<(), InteractiveError> {
    let Some(first) = argv.first() else {
        return Err(InteractiveError::EmptyArgv);
    };
    if first.is_empty() {
        return Err(InteractiveError::EmptyArgv);
    }
    for (index, entry) in argv.iter().enumerate() {
        if entry.to_string_lossy().contains('\0') {
            return Err(InteractiveError::InvalidArgument(format!(
                "argument {index}"
            )));
        }
        if entry.len() > MAX_ENV_ENTRY_BYTES {
            return Err(InteractiveError::ArgumentTooLarge(format!(
                "argument {index}"
            )));
        }
    }
    Ok(())
}

fn validate_env_overrides(overrides: &[(OsString, OsString)]) -> Result<(), InteractiveError> {
    if overrides.len() > MAX_ENV_OVERRIDES {
        return Err(InteractiveError::TooManyEnvOverrides);
    }
    for (name, value) in overrides {
        if name.len() > MAX_ENV_ENTRY_BYTES || value.len() > MAX_ENV_ENTRY_BYTES {
            return Err(InteractiveError::EnvEntryTooLarge);
        }
        if name.to_string_lossy().contains('\0') || value.to_string_lossy().contains('\0') {
            return Err(InteractiveError::EnvEntryTooLarge);
        }
    }
    Ok(())
}

fn build_m004_pty_spec(
    spawn: &SpawnSpec,
    ctx: &ExecutionContext,
    cwd: &std::path::Path,
) -> Result<Option<crate::security::sandbox::SandboxLaunchSpec>, InteractiveError> {
    let Some(profile) = spawn.constrained_profile else {
        return Ok(None);
    };
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (profile, ctx, cwd);
        Err(InteractiveError::SpawnFailed(
            "constrained PTY M004 launch is available only on Linux".into(),
        ))
    }
    #[cfg(target_os = "linux")]
    {
        let roots = match profile {
            codegg_core::approval::SandboxProfile::ReadOnly => ctx.allowed_read_roots.as_ref(),
            codegg_core::approval::SandboxProfile::WorkspaceWrite => {
                ctx.allowed_write_roots.as_ref()
            }
            codegg_core::approval::SandboxProfile::FullHost => return Ok(None),
        };
        let program = spawn.argv.first().ok_or_else(|| {
            InteractiveError::InvalidArgument("interactive argv must not be empty".into())
        })?;
        let args = spawn.argv[1..]
            .iter()
            .map(|arg| {
                arg.to_str().map(str::to_string).ok_or_else(|| {
                    InteractiveError::InvalidArgument(
                        "constrained PTY arguments must be valid UTF-8".into(),
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let config =
            crate::security::sandbox::sandbox_config_for_profile_with_roots(profile, roots)
                .ok_or_else(|| {
                    InteractiveError::SpawnFailed(
                        "daemon-resolved profile did not produce a constrained sandbox".into(),
                    )
                })?;
        let config = match spawn.network_intent {
            codegg_core::approval::NetworkIntent::LegacyUnrestricted => {
                config.with_linux_process_isolation(true)
            }
            codegg_core::approval::NetworkIntent::OfflineRequired => {
                config.with_linux_offline_network(true)
            }
        };
        let launch_spec = config
            .launch_spec(program, &args, Some(cwd))
            .map_err(|error| InteractiveError::SpawnFailed(error.to_string()))?;
        use crate::security::sandbox::linux_launch::{
            LinuxLaunchAdapter, LinuxLaunchPlan, LinuxLaunchRequest, ProductionLinuxLaunchAdapter,
        };
        match ProductionLinuxLaunchAdapter
            .plan(&LinuxLaunchRequest::legacy_filesystem(&launch_spec))
            .map_err(InteractiveError::SpawnFailed)?
        {
            LinuxLaunchPlan::ProtectedProcessIsolation => Ok(Some(launch_spec)),
            LinuxLaunchPlan::EnhancedUnavailable { dimensions } => {
                Err(InteractiveError::SpawnFailed(format!(
                    "M004 PTY launch unavailable: {}",
                    dimensions.join(", ")
                )))
            }
            _ => Err(InteractiveError::SpawnFailed(
                "M004 PTY launch did not select the required process isolation plan".into(),
            )),
        }
    }
}

async fn finish_session(session: &Arc<LiveSession>) {
    session.cancel.cancel();
    session.reader_cancel.cancel();
    // Release the admission permit exactly once when the session exits.
    session.permit.lock().await.take();
    *session.state.write().await = SessionState::Exited;
    session.notify_exit.notify_waiters();
}

#[cfg(unix)]
fn spawn_reader_task(
    pty: Arc<AsyncFd<std::os::fd::OwnedFd>>,
    ring: Arc<Mutex<SequenceRing>>,
    cancel: CancellationToken,
    child_started: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buffer = vec![0_u8; 8192];
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let notified = pty.readable();
            tokio::pin!(notified);
            tokio::select! {
                result = &mut notified => {
                    let read = {
                        let mut guard = match result {
                            Ok(guard) => guard,
                            Err(error) => {
                                tracing::debug!("interactive PTY readability failed: {error}");
                                break;
                            }
                        };
                        match guard.try_io(|afd| {
                            #[allow(unsafe_code)]
                            unsafe {
                                let slice = &mut buffer[..];
                                let read = libc::read(
                                    afd.as_raw_fd(),
                                    slice.as_mut_ptr().cast(),
                                    slice.len(),
                                );
                                if read < 0 {
                                    Err(io::Error::last_os_error())
                                } else {
                                    Ok(read as usize)
                                }
                            }
                        }) {
                            Ok(Ok(read)) => read,
                            Ok(Err(error))
                                if error.raw_os_error() == Some(libc::EIO) =>
                            {
                                if !child_started.load(Ordering::Acquire) {
                                    tokio::time::sleep(Duration::from_millis(1)).await;
                                    continue;
                                }
                                // EIO after slave close is EOF-equivalent on supported PTYs.
                                break;
                            }
                            Ok(Err(error)) => {
                                tracing::debug!("interactive PTY read failed: {error}");
                                break;
                            }
                            Err(_) => continue,
                        }
                    };
                    if read == 0 {
                        break;
                    }
                    ring.lock().await.push(&buffer[..read]);
                }
                _ = cancel.cancelled() => break,
            }
        }
    })
}

fn spawn_waiter_task(session: Arc<LiveSession>) {
    tokio::spawn(async move {
        let status = {
            let mut guard = session.child.lock().await;
            let Some(child) = guard.as_mut() else {
                return;
            };
            child.wait().await
        };
        // Keep a slave open until child exit so the master can drain buffered output.
        #[cfg(unix)]
        session.pty_slave_keeper.lock().await.take();
        #[cfg(target_os = "linux")]
        let sandbox_status_ok = if let Some(task) = session.sandbox_status_task.lock().await.take()
        {
            match tokio::time::timeout(Duration::from_secs(2), task).await {
                Ok(Ok(Ok(()))) => true,
                Ok(Ok(Err(error))) => {
                    tracing::error!("interactive M004 terminal status failed: {error}");
                    false
                }
                Ok(Err(error)) => {
                    tracing::error!("interactive M004 status task failed: {error}");
                    false
                }
                Err(_) => {
                    tracing::error!("interactive M004 status channel did not close");
                    false
                }
            }
        } else {
            true
        };
        #[cfg(not(target_os = "linux"))]
        let sandbox_status_ok = true;
        if let Some(mut reader_task) = session.reader_task.lock().await.take() {
            match tokio::time::timeout(Duration::from_millis(500), &mut reader_task).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::debug!("interactive PTY reader task failed: {error}");
                }
                Err(_) => {
                    session.cancel.cancel();
                    reader_task.abort();
                }
            }
        }
        let exit = match status {
            Ok(status) => {
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    ExitInfo {
                        code: sandbox_status_ok.then(|| status.code()).flatten(),
                        signal: sandbox_status_ok.then(|| status.signal()).flatten(),
                    }
                }
                #[cfg(not(unix))]
                {
                    ExitInfo {
                        code: sandbox_status_ok.then(|| status.code()).flatten(),
                        signal: None,
                    }
                }
            }
            Err(error) => {
                tracing::debug!("interactive child wait failed: {error}");
                ExitInfo {
                    code: None,
                    signal: None,
                }
            }
        };
        *session.exit.write().await = Some(exit);
        finish_session(&session).await;
    });
}

#[cfg(unix)]
async fn write_pty_bytes(pty: &Arc<AsyncFd<std::os::fd::OwnedFd>>, bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut written = 0;
    while written < bytes.len() {
        let mut guard = pty.writable().await?;
        match guard.try_io(|afd| {
            #[allow(unsafe_code)]
            unsafe {
                let slice = &bytes[written..];
                let result = libc::write(afd.as_raw_fd(), slice.as_ptr().cast(), slice.len());
                if result < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(result as usize)
                }
            }
        }) {
            Ok(Ok(0)) => {
                return Err(io::Error::other("interactive PTY write returned zero"));
            }
            Ok(Ok(count)) => written += count,
            Ok(Err(error)) => return Err(error),
            // Spurious readiness; poll again.
            Err(_) => continue,
        }
    }
    Ok(())
}

#[cfg(unix)]
struct SpawnedChild {
    child: tokio::process::Child,
    slave_keeper: OwnedFd,
    pid: Option<u32>,
    #[cfg(target_os = "linux")]
    status_task: Option<tokio::task::JoinHandle<Result<(), String>>>,
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn open_pty_pair(size: PtySize) -> io::Result<(OwnedFd, OwnedFd)> {
    use std::os::fd::FromRawFd;

    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    let mut winsize: libc::winsize = unsafe { std::mem::zeroed() };
    winsize.ws_col = size.cols;
    winsize.ws_row = size.rows;
    let result = unsafe {
        #[cfg(target_vendor = "apple")]
        {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut winsize,
            )
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &winsize,
            )
        }
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    let master_fd = unsafe { OwnedFd::from_raw_fd(master) };
    let slave_fd = unsafe { OwnedFd::from_raw_fd(slave) };
    set_nonblocking(&master_fd)?;
    Ok((master_fd, slave_fd))
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn set_nonblocking(fd: &OwnedFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let result = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
#[allow(unsafe_code)]
async fn spawn_unix_child(
    spec: &SpawnSpec,
    cwd: &std::path::Path,
    ctx: &Arc<ExecutionContext>,
    handle: &str,
    sandbox_spec: Option<crate::security::sandbox::SandboxLaunchSpec>,
    #[cfg(target_os = "linux")] shutdown: &CancellationToken,
    #[cfg(not(target_os = "linux"))] _shutdown: &CancellationToken,
    slave_fd: OwnedFd,
) -> io::Result<SpawnedChild> {
    use std::os::unix::ffi::OsStrExt;

    let mut executable = spec.argv.iter();
    let program = executable.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "interactive argv must not be empty",
        )
    })?;

    // Reuse canonical sanitization; denied variables stay denied and values are never logged.
    let mut policy = crate::managed_process::EnvironmentPolicy::sanitized();
    for (name, value) in &spec.env_overrides {
        // Reject NUL-bearing names at the child boundary as defense in depth.
        if name.as_bytes().contains(&0) || value.as_bytes().contains(&0) {
            continue;
        }
        // Loader-injection variables remain denied even when requested.
        if PTY_HARD_DENIED_ENV_VARS
            .iter()
            .any(|denied| name.as_bytes() == denied.as_bytes())
        {
            continue;
        }
        policy = policy.with_var(name, value);
    }

    let stdin_slave = slave_fd.try_clone().map_err(io::Error::other)?;
    let stdout_slave = slave_fd.try_clone().map_err(io::Error::other)?;
    let child_stdin = std::process::Stdio::from(stdin_slave);
    let child_stdout = std::process::Stdio::from(stdout_slave);
    let slave_keeper = slave_fd.try_clone()?;
    let child_stderr = std::process::Stdio::from(slave_fd);
    #[cfg(target_os = "linux")]
    let (child, status_task) = if let Some(sandbox_spec) = sandbox_spec {
        let sandbox_policy = policy
            .clone()
            .with_var("CODEGG_INTERACTIVE_PROCESS", "1")
            .with_var("CODEGG_INTERACTIVE_HANDLE", handle)
            .with_var("CODEGG_WORKSPACE_ID", ctx.workspace_id.as_str());
        let owned = crate::managed_process::spawn_sandboxed_interactive_child(
            sandbox_spec,
            cwd,
            &sandbox_policy,
            crate::managed_process::SandboxInteractiveIo::terminal(
                child_stdin,
                child_stdout,
                child_stderr,
            ),
            &ctx.cancellation,
            shutdown,
        )
        .await
        .map_err(|error| io::Error::other(error.to_string()))?;
        (owned.child, Some(owned.status_task))
    } else {
        let mut command = tokio::process::Command::new(program);
        command
            .args(executable)
            .current_dir(cwd)
            .stdin(child_stdin)
            .stdout(child_stdout)
            .stderr(child_stderr)
            .env_clear()
            .kill_on_drop(true);
        policy.apply(&mut command);
        command
            .env("TERM", "xterm-256color")
            .env("CODEGG_INTERACTIVE_PROCESS", "1")
            .env("CODEGG_INTERACTIVE_HANDLE", handle)
            .env("CODEGG_WORKSPACE_ID", ctx.workspace_id.as_str());
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                // Attach the controlling terminal for normal job-control and signal behavior.
                let result = libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0);
                if result == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        (command.spawn()?, None)
    };
    #[cfg(not(target_os = "linux"))]
    let child = {
        if sandbox_spec.is_some() {
            return Err(io::Error::other(
                "constrained PTY M004 launch is available only on Linux",
            ));
        }
        let mut command = tokio::process::Command::new(program);
        command
            .args(executable)
            .current_dir(cwd)
            .stdin(child_stdin)
            .stdout(child_stdout)
            .stderr(child_stderr)
            .env_clear()
            .kill_on_drop(true);
        policy.apply(&mut command);
        command
            .env("TERM", "xterm-256color")
            .env("CODEGG_INTERACTIVE_PROCESS", "1")
            .env("CODEGG_INTERACTIVE_HANDLE", handle)
            .env("CODEGG_WORKSPACE_ID", ctx.workspace_id.as_str());
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                let result = libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0);
                if result == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command.spawn()?
    };
    let pid = child.id();
    tracing::info!(
        workspace_id = %ctx.workspace_id,
        child_pid = ?pid,
        "interactive PTY spawned"
    );
    Ok(SpawnedChild {
        child,
        slave_keeper,
        pid,
        #[cfg(target_os = "linux")]
        status_task,
    })
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn apply_winsize(
    pty: &Arc<AsyncFd<OwnedFd>>,
    size: PtySize,
    child_pid: Option<u32>,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    let mut winsize: libc::winsize = unsafe { std::mem::zeroed() };
    winsize.ws_col = size.cols;
    winsize.ws_row = size.rows;
    let result = unsafe {
        libc::ioctl(
            pty.as_raw_fd(),
            libc::TIOCSWINSZ as libc::c_ulong,
            &raw const winsize,
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    if let Some(pid) = child_pid {
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGWINCH);
        }
    }
    Ok(())
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn signal_process_group(child_pid: Option<u32>, signal: libc::c_int) {
    let Some(pid) = child_pid else {
        return;
    };
    // Signal the child process group so backgrounded descendants also terminate.
    unsafe {
        libc::kill(-(pid as libc::pid_t), signal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn pty_size_validation_rejects_nonpositive_and_oversized() {
        assert!(PtySize::new(80, 24).is_ok());
        assert!(matches!(
            PtySize::new(0, 24),
            Err(InteractiveError::InvalidSize { .. })
        ));
        assert!(matches!(
            PtySize::new(80, 0),
            Err(InteractiveError::InvalidSize { .. })
        ));
        assert!(matches!(
            PtySize::new(MAX_PTY_DIMENSION + 1, 24),
            Err(InteractiveError::InvalidSize { .. })
        ));
    }

    #[test]
    fn sequence_ring_is_ordered_and_bounded() {
        let mut ring = SequenceRing::new(16).expect("ring");
        ring.push(b"hello ");
        ring.push(b"world!");
        assert_eq!(ring.next_seq(), 12);
        assert_eq!(ring.retained_bytes(), 12);
        assert!(!ring.is_truncated());

        let read = ring.read_from(0, 64);
        assert_eq!(read.bytes, b"hello world!");
        assert_eq!(read.next_seq, 12);
        assert!(!read.gap);

        let read = ring.read_from(6, 64);
        assert_eq!(read.bytes, b"world!");
        assert!(!read.gap);

        ring.push(b"0123456789ABCDEF");
        assert_eq!(ring.next_seq(), 28);
        assert_eq!(ring.retained_bytes(), 16);
        assert!(ring.is_truncated());
        let read = ring.read_from(0, 64);
        assert!(read.gap);
        assert_eq!(read.bytes.len(), 16);
        assert_eq!(read.next_seq, 28);

        ring.push(&[b'x'; MAX_SCROLLBACK_BYTES]);
        assert_eq!(
            ring.retained_bytes(),
            ring.capacity().min(MAX_SCROLLBACK_BYTES)
        );
    }

    #[test]
    fn ring_read_is_capped_and_cursor_stable() {
        let mut ring = SequenceRing::new(MIN_SCROLLBACK_BYTES).expect("ring");
        ring.push(b"abcdef");
        let read = ring.read_from(2, 2);
        assert_eq!(read.bytes, b"cd");
        assert_eq!(read.next_seq, 6);
        let read = ring.read_from(6, 16);
        assert!(read.bytes.is_empty());
        assert_eq!(read.next_seq, 6);
    }

    #[test]
    fn scrollback_bounds_are_enforced_before_admission() {
        assert!(SequenceRing::new(0).is_err());
        assert!(SequenceRing::new(MAX_SCROLLBACK_BYTES + 1).is_err());
        assert!(SequenceRing::new(MIN_SCROLLBACK_BYTES - 1).is_ok());
        assert!(SequenceRing::new(DEFAULT_SCROLLBACK_BYTES).is_ok());
    }

    #[test]
    fn argv_validation_rejects_empty_and_nul() {
        assert!(matches!(
            validate_argv(&[]),
            Err(InteractiveError::EmptyArgv)
        ));
        assert!(matches!(
            validate_argv(&[OsString::from("bad\0arg")]),
            Err(InteractiveError::InvalidArgument(_))
        ));
        assert!(validate_argv(&[OsString::from("sh"), OsString::from("-c")]).is_ok());
    }

    #[test]
    fn permit_contract_uses_one_process_slot_without_exclusivity() {
        let dims = permit_dimensions_for_interactive();
        assert_eq!(dims.process_slots, 1);
        assert!(dims.exclusivity_keys.is_empty());
        assert!(dims.cpu_weight > 0);
    }

    async fn test_context(root: &std::path::Path) -> Arc<ExecutionContext> {
        use codegg_core::workspace::{InMemoryWorkspaceStore, WorkspaceRegistry};
        use codegg_core::workspace_services::{
            ProductionWorkspaceServicesFactory, WorkspaceServicePolicy, WorkspaceServiceRegistry,
        };

        let store = Arc::new(InMemoryWorkspaceStore::new());
        let registry = WorkspaceRegistry::load(store).await.expect("registry");
        let record = registry.get_or_register(root).await.expect("register");
        let _services = WorkspaceServiceRegistry::new(
            registry,
            Arc::new(ProductionWorkspaceServicesFactory),
            WorkspaceServicePolicy::default(),
        );
        ExecutionContext::new(
            record,
            Some("session-test".to_string()),
            CancellationToken::new(),
        )
    }

    fn test_admission(process_slots: u32) -> Arc<AdmissionController> {
        let mut config = crate::scheduler::config::ResolvedSchedulerConfig::default();
        config.resources.max_process_slots = process_slots;
        Arc::new(AdmissionController::new(config))
    }

    #[tokio::test(flavor = "current_thread")]
    async fn empty_argv_fails_before_admission_or_spawn() {
        let dir = tempfile::tempdir().expect("workspace");
        let ctx = test_context(dir.path()).await;
        let service = InteractiveProcessService::new(test_admission(4));
        let error = service
            .spawn(&ctx, SpawnSpec::new(Vec::new()))
            .await
            .expect_err("empty argv must fail");
        assert!(matches!(error, InteractiveError::EmptyArgv));
        assert_eq!(service.session_count(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn absolute_cwd_is_rejected_without_a_permit_or_handle() {
        let dir = tempfile::tempdir().expect("workspace");
        let ctx = test_context(dir.path()).await;
        let admission = test_admission(4);
        let used_before = admission.used_process_slots();
        let service = InteractiveProcessService::new(admission.clone());
        let error = service
            .spawn(
                &ctx,
                SpawnSpec::new(vec![OsString::from("sh")]).with_cwd(PathBuf::from("/tmp")),
            )
            .await
            .expect_err("absolute cwd must fail");
        assert!(matches!(error, InteractiveError::AbsoluteCwdRejected));
        assert_eq!(service.session_count(), 0);
        assert_eq!(admission.used_process_slots(), used_before);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn workspace_escape_is_rejected_without_a_permit_or_handle() {
        let dir = tempfile::tempdir().expect("workspace");
        let ctx = test_context(dir.path()).await;
        let admission = test_admission(4);
        let used_before = admission.used_process_slots();
        let service = InteractiveProcessService::new(admission.clone());
        let error = service
            .spawn(
                &ctx,
                SpawnSpec::new(vec![OsString::from("sh")]).with_cwd(PathBuf::from("../escape")),
            )
            .await
            .expect_err("escape must fail");
        assert!(matches!(error, InteractiveError::WorkspacePolicy(_)));
        assert_eq!(service.session_count(), 0);
        assert_eq!(admission.used_process_slots(), used_before);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn oversized_input_is_rejected_before_pty_write() {
        let dir = tempfile::tempdir().expect("workspace");
        let ctx = test_context(dir.path()).await;
        let service = InteractiveProcessService::new(test_admission(4));
        let _ = ctx;
        let error = service
            .write_input(
                &InteractiveHandle("missing".to_string()),
                &vec![b'x'; MAX_INPUT_WRITE_BYTES + 1],
            )
            .await
            .expect_err("oversized input must fail");
        assert!(matches!(error, InteractiveError::InputTooLarge { .. }));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unknown_handles_error_without_side_effects() {
        let dir = tempfile::tempdir().expect("workspace");
        let _ctx = test_context(dir.path()).await;
        let service = InteractiveProcessService::new(test_admission(4));
        let handle = InteractiveHandle("no-such-handle".to_string());
        assert!(matches!(
            service.read_output(&handle, 0, 16).await,
            Err(InteractiveError::UnknownHandle)
        ));
        assert!(matches!(
            service.snapshot(&handle).await,
            Err(InteractiveError::UnknownHandle)
        ));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scheduler_contention_spawns_nothing_without_a_permit() {
        let dir = tempfile::tempdir().expect("workspace");
        let ctx = test_context(dir.path()).await;
        let service = InteractiveProcessService::new(test_admission(1));
        let first = service
            .spawn(&ctx, SpawnSpec::new(vec![OsString::from("cat")]))
            .await
            .expect("first spawn admitted");
        assert_eq!(service.session_count(), 1);
        let error = service
            .spawn(&ctx, SpawnSpec::new(vec![OsString::from("cat")]))
            .await
            .expect_err("second spawn must block");
        assert!(
            matches!(error, InteractiveError::AdmissionBlocked(_)),
            "unexpected error: {error:?}"
        );
        assert_eq!(service.session_count(), 1);
        service.shutdown().await;
        let _ = service.remove(&first).await;
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn terminate_kills_session_descendant_before_releasing_process_slot() {
        let dir = tempfile::tempdir().expect("workspace");
        let ctx = test_context(dir.path()).await;
        let admission = test_admission(1);
        let service = InteractiveProcessService::new(admission.clone());
        let script = "(sleep 1; printf escaped > descendant-marker) & wait";
        let handle = service
            .spawn(
                &ctx,
                SpawnSpec::new(vec![
                    OsString::from("sh"),
                    OsString::from("-c"),
                    OsString::from(script),
                ]),
            )
            .await
            .expect("spawn shell with a background descendant");

        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(admission.used_process_slots(), 1);
        service
            .terminate(&handle)
            .await
            .expect("terminate process group");
        assert_eq!(admission.used_process_slots(), 0);

        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(
            !dir.path().join("descendant-marker").exists(),
            "background writer ran after process-group termination"
        );
        service
            .remove(&handle)
            .await
            .expect("remove terminated session");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn spawn_failure_releases_the_permit() {
        let dir = tempfile::tempdir().expect("workspace");
        let ctx = test_context(dir.path()).await;
        let admission = test_admission(4);
        let service = InteractiveProcessService::new(admission.clone());
        let error = service
            .spawn(
                &ctx,
                SpawnSpec::new(vec![OsString::from("/definitely/not/a/real/binary-xyz")]),
            )
            .await
            .expect_err("missing binary must fail");
        assert!(
            matches!(error, InteractiveError::SpawnFailed(_)),
            "unexpected error: {error:?}"
        );
        assert_eq!(service.session_count(), 0);
        assert_eq!(admission.used_process_slots(), 0);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn protected_mount_pty_first_hop_preserves_terminal_and_workspace_write() {
        if std::env::var_os("CODEGG_RUN_C006_BWRAP_NATIVE").as_deref()
            != Some(std::ffi::OsStr::new("1"))
        {
            eprintln!(
                "skipped: set CODEGG_RUN_C006_BWRAP_NATIVE=1 for native Bubblewrap qualification"
            );
            return;
        }

        let fixture = tempfile::tempdir().expect("PTY protected-mount fixture");
        let workspace = fixture.path().canonicalize().expect("canonical workspace");
        let marker = workspace.join("pty-write-marker");
        let ctx = test_context(&workspace).await;
        let service = InteractiveProcessService::new(test_admission(2));
        let script = format!(
            "import os, pathlib; assert os.isatty(0) and os.isatty(1) and os.isatty(2); pathlib.Path({:?}).write_text('ok'); print('PTY_BWRAP_OK', flush=True)",
            marker.to_string_lossy()
        );
        let argv = [
            "bwrap",
            "--unshare-user",
            "--die-with-parent",
            "--tmpfs",
            "/",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/usr",
            "--ro-bind",
            "/usr",
            "/usr",
            "--dir",
            "/lib",
            "--ro-bind",
            "/lib",
            "/lib",
            "--dir",
            "/lib64",
            "--ro-bind",
            "/lib64",
            "/lib64",
            "--dir",
            workspace.to_str().expect("UTF-8 workspace"),
            "--bind",
            workspace.to_str().expect("UTF-8 workspace"),
            workspace.to_str().expect("UTF-8 workspace"),
            "--chdir",
            workspace.to_str().expect("UTF-8 workspace"),
            "--clearenv",
            "--setenv",
            "PATH",
            "/usr/bin",
            "--setenv",
            "HOME",
            workspace.to_str().expect("UTF-8 workspace"),
            "--",
            "/usr/bin/python3",
            "-c",
            &script,
        ]
        .map(OsString::from)
        .to_vec();
        let handle = service
            .spawn(&ctx, SpawnSpec::new(argv))
            .await
            .expect("spawn Bubblewrap first hop through PTY service");

        let output = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let read = service
                    .read_output(&handle, 0, MAX_READ_BYTES)
                    .await
                    .expect("read PTY output");
                let text = String::from_utf8_lossy(&read.bytes).into_owned();
                let snapshot = service.snapshot(&handle).await.expect("PTY snapshot");
                if snapshot.state == SessionState::Exited {
                    break text;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Bubblewrap PTY child should finish promptly");
        assert!(output.contains("PTY_BWRAP_OK"), "PTY output: {output:?}");
        assert_eq!(
            std::fs::read_to_string(&marker).expect("workspace marker"),
            "ok"
        );
        let snapshot = service
            .snapshot(&handle)
            .await
            .expect("completed PTY snapshot");
        assert_eq!(snapshot.state, SessionState::Exited);
        assert_eq!(snapshot.exit.and_then(|exit| exit.code), Some(0));
        service.remove(&handle).await.expect("remove completed PTY");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn m004_live_owner_preserves_tty_and_private_process_view() {
        if std::env::var_os("CODEGG_RUN_M004_PTY_NATIVE").as_deref()
            != Some(std::ffi::OsStr::new("1"))
        {
            eprintln!(
                "skipped: set CODEGG_RUN_M004_PTY_NATIVE=1 to run the native M004 child probe"
            );
            return;
        }
        if let Err(reason) = crate::security::sandbox::landlock::probe_process_scopes() {
            panic!("M004 PTY probe requires the qualified process scopes: {reason}");
        }

        let fixture = tempfile::tempdir().expect("workspace");
        let workspace = fixture.path().canonicalize().expect("canonical workspace");
        let marker = workspace.join("m004-pty-marker");
        let ctx = test_context(&workspace).await;
        let service = InteractiveProcessService::new(test_admission(2));
        let host_pid = std::process::id();
        let script = format!(
            "import os,pathlib,signal,struct,termios,fcntl,time; host={host_pid}; marker=pathlib.Path({:?}); tty=[os.isatty(fd) for fd in (0,1,2)]; assert all(tty), f'isatty(0,1,2)={{tty}}'; foreground=os.tcgetpgrp(0); assert foreground>0, f'tcgetpgrp(0)={{foreground}}'; host_proc=os.path.exists(f'/proc/{{host}}/environ'); assert not host_proc, f'host proc environ visible for pid {{host}}'; marker.write_text('ok'); print('M004_PTY_READY', flush=True); seen=[]; signal.signal(signal.SIGWINCH, lambda *_: seen.append(struct.unpack('HHHH', fcntl.ioctl(0,termios.TIOCGWINSZ,bytes(8)))[:2])); deadline=time.monotonic()+10;\nwhile not seen and time.monotonic()<deadline: time.sleep(.01)\nassert seen and seen[-1]==(33,111),seen; print('M004_PTY_RESIZED', flush=True)",
            marker.to_string_lossy()
        );
        let mut spawn = SpawnSpec::new(vec![
            OsString::from("/usr/bin/python3"),
            OsString::from("-c"),
            OsString::from(script),
        ]);
        spawn.constrained_profile = Some(codegg_core::approval::SandboxProfile::WorkspaceWrite);
        let handle = service.spawn(&ctx, spawn).await.expect("M004 PTY spawn");

        let mut observed_output = String::new();
        let ready = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let output = service
                    .read_output(&handle, 0, MAX_READ_BYTES)
                    .await
                    .expect("read PTY output");
                observed_output = String::from_utf8_lossy(&output.bytes).into_owned();
                if observed_output.contains("M004_PTY_READY") {
                    break;
                }
                let snapshot = service.snapshot(&handle).await.expect("PTY snapshot");
                if snapshot.state == SessionState::Exited {
                    panic!(
                        "M004 PTY target exited before setup marker: snapshot={snapshot:?}; output={observed_output:?}"
                    );
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            ready.is_ok(),
            "M004 PTY target reached setup marker: output={observed_output:?}; snapshot={:?}",
            service.snapshot(&handle).await.expect("PTY snapshot")
        );
        let _ = ready;
        assert_eq!(
            std::fs::read_to_string(&marker).expect("workspace write"),
            "ok"
        );
        service
            .resize(&handle, PtySize::new(111, 33).expect("size"))
            .await
            .expect("resize contained PTY");
        let output = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let output = service
                    .read_output(&handle, 0, MAX_READ_BYTES)
                    .await
                    .expect("read resized PTY output");
                if String::from_utf8_lossy(&output.bytes).contains("M004_PTY_RESIZED") {
                    break String::from_utf8_lossy(&output.bytes).into_owned();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("PTY resize reached contained target");
        assert!(output.contains("M004_PTY_RESIZED"));
        let snapshot = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let snapshot = service.snapshot(&handle).await.expect("PTY snapshot");
                if snapshot.state == SessionState::Exited {
                    break snapshot;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("PTY child exit and helper status were reaped");
        assert_eq!(snapshot.state, SessionState::Exited);
        assert_eq!(snapshot.exit.and_then(|exit| exit.code), Some(0));
        service.remove(&handle).await.expect("remove M004 PTY");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unsupported_m004_pty_setup_refuses_before_handle_or_target() {
        if crate::security::sandbox::landlock::probe_process_scopes().is_ok() {
            return;
        }
        let fixture = tempfile::tempdir().expect("workspace");
        let workspace = fixture.path().canonicalize().expect("canonical workspace");
        let marker = workspace.join("m004-pty-must-not-start");
        let ctx = test_context(&workspace).await;
        let admission = test_admission(2);
        let service = InteractiveProcessService::new(admission.clone());
        let mut spawn = SpawnSpec::new(vec![
            OsString::from("/bin/sh"),
            OsString::from("-c"),
            OsString::from(format!("touch '{}'", marker.display())),
        ]);
        spawn.constrained_profile = Some(codegg_core::approval::SandboxProfile::WorkspaceWrite);

        let refused = match service.spawn(&ctx, spawn).await {
            Ok(handle) => {
                service.terminate(&handle).await.expect("terminate PTY");
                service.remove(&handle).await.expect("remove PTY");
                tokio::time::sleep(Duration::from_millis(50)).await;
                false
            }
            Err(_) => true,
        };
        assert!(refused, "unsupported M004 host started a PTY");
        assert_eq!(service.session_count(), 0);
        assert_eq!(admission.used_process_slots(), 0);
        assert!(
            !marker.exists(),
            "target ran despite unsupported M004 setup"
        );
    }
}
