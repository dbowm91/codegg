//! Tool-facing contract for checkout-scoped writer authorization.
//!
//! The daemon resolves scope and owns permit state. Tools consult this trait before native
//! effects; it enforces containment and serializes shared-checkout writes without widening
//! permission, sandbox, or Git authorization.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;

use crate::tool::backend::ToolExecutionContext;

/// Native effect class; unsupported classes are refused before the effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeEffectClass {
    FileWrite,
    GitMutation,
    ProcessSpawn,
    /// Unknown is not "probably fine". It is refused under a shared profile.
    Unknown,
}

impl NativeEffectClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FileWrite => "file_write",
            Self::GitMutation => "git_mutation",
            Self::ProcessSpawn => "process_spawn",
            Self::Unknown => "unknown",
        }
    }
}

/// Daemon-resolved checkout scope; fields are never model-supplied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutWriterScope {
    /// Empty without a managed checkout; such a turn cannot mint a permit.
    pub worktree_id: String,
    pub checkout_root: PathBuf,
    pub agent_run_id: Option<String>,
    pub group_id: Option<String>,
}

impl CheckoutWriterScope {
    pub fn workspace(root: PathBuf) -> Self {
        Self {
            worktree_id: String::new(),
            checkout_root: root,
            agent_run_id: None,
            group_id: None,
        }
    }
}

/// Why an effect was refused before reaching the filesystem, index, or ref.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WriterFenceError {
    #[error("no checkout writer scope was resolved for this call")]
    ScopeMissing,
    #[error("refusing to write '{path}': it resolves outside this run's checkout '{root}'")]
    OutsideScope { path: String, root: String },
    #[error("refusing a {class} effect: {reason}")]
    EffectClassDenied { class: &'static str, reason: String },
    #[error("this run is not a writer of checkout '{root}'")]
    NotAuthorized { root: String },
    #[error("this checkout is being written by another writer")]
    Held,
    #[error("the write was cancelled before it took effect")]
    Cancelled,
    #[error("this checkout's writer permit is quarantined and needs operator recovery")]
    Quarantined,
    #[error("the checkout writer fence is unavailable: {0}")]
    Unavailable(String),
}

impl WriterFenceError {
    /// Whether the refusal needs operator attention.
    pub fn needs_attention(&self) -> bool {
        matches!(self, Self::Held | Self::Quarantined)
    }
}

#[derive(Debug, Clone)]
pub struct WriterFenceRequest {
    pub effect_class: NativeEffectClass,
    /// Every target must resolve inside the run's checkout or granted roots.
    pub targets: Vec<PathBuf>,
    /// Stable identity so a retry does not mint a second permit.
    pub idempotency_key: String,
    /// Additional daemon-granted write roots; never model-chosen.
    pub granted_roots: Vec<PathBuf>,
    /// Daemon-bound actor; shared-checkout writes without one are refused.
    pub principal: Option<codegg_core::transport_auth::AuthenticatedPrincipal>,
}

/// Evidence used to settle a writer permit; `Unproven` leaves it parked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriterFenceOutcome {
    Settled,
    NoEffect,
    Unproven(String),
}

/// A permit held through the effect; dropping it unsettled leaves the checkout parked.
pub struct WriterFencePermit {
    settler: Box<dyn WriterFencePermitSettler>,
}

impl WriterFencePermit {
    pub(crate) fn new(settler: Box<dyn WriterFencePermitSettler>) -> Self {
        Self { settler }
    }

    /// Settle with evidence; `Unproven` keeps the checkout parked.
    pub async fn settle(self, outcome: WriterFenceOutcome) -> Result<(), WriterFenceError> {
        self.settler.settle(outcome).await
    }
}

impl std::fmt::Debug for WriterFencePermit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WriterFencePermit").finish_non_exhaustive()
    }
}

/// Daemon-side authority behind a [`WriterFencePermit`].
#[async_trait]
// Stable >=1.99 flags the `#[must_use]` injected by the async-trait expansion
// (the desugared future is already `must_use`). Suppressed at the macro site;
// no behavior change. Same convention as `crate::core::CoreClient`.
#[allow(clippy::double_must_use)]
pub trait WriterFencePermitSettler: Send {
    async fn settle(self: Box<Self>, outcome: WriterFenceOutcome) -> Result<(), WriterFenceError>;
}

/// Daemon authority over writers for one checkout.
#[async_trait]
// Stable >=1.99 flags the `#[must_use]` injected by the async-trait expansion
// (the desugared future is already `must_use`). Suppressed at the macro site;
// no behavior change. Same convention as `crate::core::CoreClient`.
#[allow(clippy::double_must_use)]
pub trait CheckoutWriterFence: Send + Sync + std::fmt::Debug {
    fn scope(&self) -> &CheckoutWriterScope;

    /// Authorize one in-scope effect; shared checkouts return a permit held until settlement.
    async fn begin(
        &self,
        request: WriterFenceRequest,
    ) -> Result<Option<WriterFencePermit>, WriterFenceError>;
}

/// No fence means no resolved scope, containment, or permit.
pub async fn acquire_writer_permit(
    ctx: Option<&ToolExecutionContext>,
    effect_class: NativeEffectClass,
    targets: Vec<PathBuf>,
    idempotency_key: impl Into<String>,
) -> Result<Option<WriterFencePermit>, crate::error::ToolError> {
    let Some(ctx) = ctx else {
        return Ok(None);
    };
    let Some(fence) = ctx.writer_fence.as_ref() else {
        return Ok(None);
    };
    let request = WriterFenceRequest {
        effect_class,
        targets,
        idempotency_key: idempotency_key.into(),
        granted_roots: granted_roots(ctx),
        principal: ctx
            .execution_audit
            .as_ref()
            .map(|audit| audit.principal().clone()),
    };
    fence
        .begin(request)
        .await
        .map_err(|error| crate::error::ToolError::Permission(error.to_string()))
}

/// Digest the tool, target paths, and invocation key into a bounded idempotency key.
/// Retries retain the same key while distinct operations remain separate.
pub fn writer_fence_key(
    tool: &str,
    targets: &[PathBuf],
    ctx: Option<&ToolExecutionContext>,
) -> String {
    let paths = targets
        .iter()
        .map(|target| target.display().to_string())
        .collect::<Vec<_>>()
        .join(",");
    let material = match ctx.and_then(|ctx| ctx.invocation_key.as_deref()) {
        Some(invocation) => format!("{tool}:{paths}:{invocation}"),
        None => format!("{tool}:{paths}"),
    };
    use sha2::Digest;
    format!(
        "wf1:{}:{:x}",
        tool.chars()
            .take(MAX_FENCE_KEY_LABEL_CHARS)
            .collect::<String>(),
        sha2::Sha256::digest(material.as_bytes())
    )
}

const MAX_FENCE_KEY_LABEL_CHARS: usize = 32;

/// Settle a permit after the effect; surface settlement failure after success.
pub async fn settle_writer_fence(
    permit: Option<WriterFencePermit>,
    outcome: WriterFenceOutcome,
    effect_failed: bool,
) -> Result<(), crate::error::ToolError> {
    match settle_writer_permit(permit, outcome).await {
        Ok(()) => Ok(()),
        Err(error) if effect_failed => {
            tracing::warn!(error = %error, "writer fence settlement failed after a failed effect");
            Ok(())
        }
        Err(error) => Err(error),
    }
}

/// A failure to settle is reported, never swallowed: the permit stays
/// parked, and the caller is told.
pub async fn settle_writer_permit(
    permit: Option<WriterFencePermit>,
    outcome: WriterFenceOutcome,
) -> Result<(), crate::error::ToolError> {
    let Some(permit) = permit else {
        return Ok(());
    };
    permit
        .settle(outcome)
        .await
        .map_err(|error| crate::error::ToolError::Execution(error.to_string()))
}

/// Resolve existing and new targets canonically so symlinks cannot escape the checkout.
pub fn resolve_within_scope(
    scope: &CheckoutWriterScope,
    target: &Path,
    granted_roots: &[PathBuf],
) -> Result<PathBuf, WriterFenceError> {
    let root = canonical_root(&scope.checkout_root);

    let absolute = if target.is_absolute() {
        target.to_path_buf()
    } else {
        root.join(target)
    };

    let candidate = codegg_core::checkout_reservation::canonicalize_existing_prefix(&absolute);

    if is_under(&candidate, &root) {
        return Ok(candidate);
    }

    for granted in granted_roots {
        let granted_root = canonical_root(granted);
        if is_under(&candidate, &granted_root) {
            return Ok(candidate);
        }
    }

    Err(WriterFenceError::OutsideScope {
        path: absolute.to_string_lossy().into_owned(),
        root: root.to_string_lossy().into_owned(),
    })
}

/// Canonicalize a root, falling back to its lexical path when unreadable.
fn canonical_root(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

fn is_under(candidate: &Path, root: &Path) -> bool {
    candidate == root || candidate.starts_with(root)
}

pub type SharedWriterFence = Arc<dyn CheckoutWriterFence>;

/// Contains plain-workspace effects; without a managed checkout lease, no permit is minted.
#[derive(Debug)]
pub struct WorkspaceWriterFence {
    scope: CheckoutWriterScope,
}

impl WorkspaceWriterFence {
    pub fn new(root: PathBuf) -> Self {
        Self {
            scope: CheckoutWriterScope::workspace(root),
        }
    }
}

#[async_trait]
impl CheckoutWriterFence for WorkspaceWriterFence {
    fn scope(&self) -> &CheckoutWriterScope {
        &self.scope
    }

    async fn begin(
        &self,
        request: WriterFenceRequest,
    ) -> Result<Option<WriterFencePermit>, WriterFenceError> {
        contain_targets(&self.scope, &request.targets, &request.granted_roots)?;
        Ok(None)
    }
}

/// Refuse targets outside the checkout and daemon-granted roots.
pub fn contain_targets(
    scope: &CheckoutWriterScope,
    targets: &[PathBuf],
    granted_roots: &[PathBuf],
) -> Result<(), WriterFenceError> {
    for target in targets {
        resolve_within_scope(scope, target, granted_roots)?;
    }
    Ok(())
}

/// Resolve daemon-granted scratch roots, or a local fallback derived from session identity.
pub fn granted_roots(ctx: &ToolExecutionContext) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(scope) = ctx
        .execution_authorization
        .as_ref()
        .and_then(|authorization| authorization.scratch_scope.as_ref())
    {
        roots.push(scope.private_root.clone());
        roots.extend(scope.shared.iter().map(|root| root.path.clone()));
    } else if let Some(session_id) = ctx.session_id.as_deref().filter(|id| !id.is_empty()) {
        if let Ok(dir) = crate::scratch::session_scratch_dir(session_id) {
            roots.push(dir);
        }
    }
    roots
}

#[derive(Debug, Clone)]
pub struct WriterScopeRequest {
    pub agent_run_id: Option<String>,
    pub workspace_root: PathBuf,
    /// Attempt identity recorded on the permit.
    pub attempt_id: Option<String>,
    pub cancellation: Option<tokio_util::sync::CancellationToken>,
}

/// Resolve authoritative scope from the run record and worktree lease, never a model path.
#[async_trait]
// Stable >=1.99 flags the `#[must_use]` injected by the async-trait expansion
// (the desugared future is already `must_use`). Suppressed at the macro site;
// no behavior change. Same convention as `crate::core::CoreClient`.
#[allow(clippy::double_must_use)]
pub trait WriterFenceFactory: Send + Sync {
    async fn fence_for(
        &self,
        request: WriterScopeRequest,
    ) -> Result<Option<Arc<dyn CheckoutWriterFence>>, WriterFenceError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::backend::{ToolBackendKind, ToolExecutionContext};

    const BOUND: usize = codegg_core::writer_permit::MAX_WRITER_PERMIT_IDEMPOTENCY_BYTES;

    fn checkout_path() -> PathBuf {
        PathBuf::from(
            "/home/user/.local/share/codegg/worktrees/8f2c1a9e-4b7d-4c3a-9f1e-2d6b8a0c5e31/wt-6b41d2f9c8a3",
        )
    }

    fn context() -> ToolExecutionContext {
        let mut context = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        context.invocation_key = Some(format!("agent-invocation-{}", "a".repeat(64)));
        context
    }

    #[test]
    fn a_realistic_checkout_key_fits_the_permit_bound() {
        let context = context();
        let key = writer_fence_key(
            "write",
            &[checkout_path().join("alpha.txt")],
            Some(&context),
        );
        assert!(
            key.len() <= BOUND,
            "the permit store refuses a key of {} bytes: {key}",
            key.len()
        );
    }

    #[test]
    fn a_key_without_an_invocation_fits_the_permit_bound() {
        let key = writer_fence_key("write", &[checkout_path().join("alpha.txt")], None);
        assert!(key.len() <= BOUND, "the permit store refuses: {key}");
    }

    #[test]
    fn the_key_separates_operations_and_survives_a_retry() {
        let context = context();
        let first = writer_fence_key(
            "write",
            &[checkout_path().join("alpha.txt")],
            Some(&context),
        );
        let retried = writer_fence_key(
            "write",
            &[checkout_path().join("alpha.txt")],
            Some(&context),
        );
        let other_path =
            writer_fence_key("write", &[checkout_path().join("beta.txt")], Some(&context));
        let other_tool =
            writer_fence_key("edit", &[checkout_path().join("alpha.txt")], Some(&context));

        assert_eq!(
            first, retried,
            "a retried operation must carry the same key"
        );
        assert_ne!(
            first, other_path,
            "a different path must carry a different key"
        );
        assert_ne!(
            first, other_tool,
            "a different tool must carry a different key"
        );
    }
}
