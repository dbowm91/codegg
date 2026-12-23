//! Approval routing and durable mode state.
//!
//! One production [`ApprovalRouter`] resolves deterministic
//! permission/security escalations according to an explicit
//! [`ApprovalMode`]. Deterministic `Allow`/`Deny` never reach the router as
//! an escalation: hard deny and caller/session/agent/project authority
//! ceilings are evaluated before routing, and `Yolo` auto-allows only
//! `Escalate`, never `Deny`.
//!
//! Until the `Automatic` mode is a typed placeholder that safely
//! defers to the human (or is feature-gated unavailable) under an explicit
//! rollout flag — never fail-open.
//!
//! A dedicated bounded reviewer (`super::reviewer`) exists: the sync
//! [`ApprovalRouter::route_escalation`] still never auto-allows (it defers),
//! while the async reviewer path in `super::reviewer` may resolve an
//! `Automatic` escalation to Allow/Deny/DeferUser with strict schema,
//! read-only investigation bounds, stale-policy invalidation, and
//! fail-closed (Defer/deny, never Allow) semantics.

use std::sync::Arc;
use std::time::Duration;

pub use codegg_core::approval::{
    child_mode_allowed, child_sandbox_allowed, resolve_effective_mode, ApprovalMode,
    ExecutionPolicySnapshot, LivePolicy, LivePolicyRegistry, PreferenceError, RuntimePreference,
    RuntimePreferenceStore, SandboxProfile,
};

/// Bounded diagnostic source labels for receipts and audit.
pub mod source {
    pub const PERMISSION_EVALUATION: &str = "permission_evaluation";
    pub const WORKSPACE_FILE_MUTATION: &str = "workspace_file_mutation";
    pub const USER_CHOICE: &str = "user_choice";
    pub const USER_CHOICE_UNPERSISTED: &str = "user_choice_unpersisted";
    pub const YOLO: &str = "yolo";
    pub const AUTOMATIC_DEFER: &str = "automatic_defer";
    pub const SECURITY_DENY: &str = "security_deny";
    pub const PERMISSION_DENY: &str = "permission_deny";
    pub const SENSITIVE_DENY: &str = "sensitive_deny";
    pub const TIMEOUT_DENY: &str = "timeout_deny";
    /// The responder vanished before answering. Distinguished from
    /// `timeout_deny` so an audit reader is not told the user ran out of
    /// patience when the wait was actually abandoned.
    pub const CHANNEL_CLOSED_DENY: &str = "channel_closed_deny";
    /// The turn was cancelled while the human wait was pending. The wait
    /// unregisters its pending entry and returns this typed deny so a stopped
    /// turn does not park forever or blame the operator.
    pub const TURN_CANCELLED_DENY: &str = "turn_cancelled_deny";
    /// Reviewer verdict sources. The reviewer is an authorization
    /// helper: it only resolves `Escalate` in `Automatic` mode and can never
    /// override a deterministic `Deny` or widen the sandbox ceiling.
    pub const REVIEWER_ALLOW: &str = "reviewer_allow";
    pub const REVIEWER_DENY: &str = "reviewer_deny";
    pub const REVIEWER_DEFER: &str = "reviewer_defer";
}

/// Normalized escalation request. Raw sensitive args never enter durable
/// preference/audit payloads unless existing redaction policy permits them;
/// callers pass a bounded redacted summary.
#[derive(Debug, Clone)]
pub struct ApprovalRequest {
    pub tool: String,
    pub path: Option<String>,
    /// Bounded redacted args/command summary (never raw secrets).
    pub args_summary: Option<String>,
    /// Bounded escalation reasons (policy, security, sensitive-path).
    pub escalation_reasons: Vec<String>,
    /// Bounded effect metadata (risk class, destructive pattern, ...).
    pub effect_metadata: Option<String>,
    pub policy_revision: Option<String>,
    pub session_id: String,
    pub turn_id: Option<String>,
}

impl ApprovalRequest {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tool: impl Into<String>,
        path: Option<String>,
        args_summary: Option<String>,
        escalation_reasons: Vec<String>,
        effect_metadata: Option<String>,
        policy_revision: Option<String>,
        session_id: impl Into<String>,
        turn_id: Option<String>,
    ) -> Self {
        Self {
            tool: truncate_bounded(tool.into(), 128),
            path: path.and_then(|p| {
                let t = p.trim().to_owned();
                if t.is_empty() {
                    None
                } else {
                    Some(truncate_bounded(t, 1024))
                }
            }),
            args_summary: args_summary.map(|s| truncate_bounded(s, 512)),
            escalation_reasons: escalation_reasons
                .into_iter()
                .take(8)
                .map(|r| truncate_bounded(r, 512))
                .collect(),
            effect_metadata: effect_metadata.map(|s| truncate_bounded(s, 512)),
            policy_revision: policy_revision.map(|s| truncate_bounded(s, 256)),
            session_id: truncate_bounded(session_id.into(), 256),
            turn_id: turn_id.map(|s| truncate_bounded(s, 256)),
        }
    }
}

/// Normalized router outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    Allow {
        source: String,
        reason: String,
    },
    Deny {
        source: String,
        reason: String,
    },
    /// Safe deferral to the human (Automatic placeholder, timeout, ...).
    DeferUser {
        source: String,
        reason: String,
    },
}

impl ApprovalDecision {
    pub fn allow(source: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Allow {
            source: truncate_bounded(source.into(), 64),
            reason: truncate_bounded(reason.into(), 512),
        }
    }

    pub fn deny(source: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Deny {
            source: truncate_bounded(source.into(), 64),
            reason: truncate_bounded(reason.into(), 512),
        }
    }

    pub fn defer(source: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::DeferUser {
            source: truncate_bounded(source.into(), 64),
            reason: truncate_bounded(reason.into(), 512),
        }
    }

    pub const fn allowed(&self) -> bool {
        matches!(self, Self::Allow { .. })
    }

    pub fn source(&self) -> &str {
        match self {
            Self::Allow { source, .. }
            | Self::Deny { source, .. }
            | Self::DeferUser { source, .. } => source,
        }
    }

    pub fn reason(&self) -> &str {
        match self {
            Self::Allow { reason, .. }
            | Self::Deny { reason, .. }
            | Self::DeferUser { reason, .. } => reason,
        }
    }
}

/// Normalized deterministic outcome before routing.
#[derive(Debug, Clone)]
pub enum DeterministicVerdict {
    Allow,
    Deny { reason: String, source: String },
    Escalate { request: ApprovalRequest },
}

/// One production approval router.
///
/// Constructed per tool permission decision from the
/// [`ExecutionPolicySnapshot`] captured at that decision boundary. When the
/// daemon attaches a principal-scoped [`LivePolicyRegistry`], the router
/// reads the current revision at each permission decision and while a human
/// wait is pending, so a `/approval` change applies immediately without
/// retroactively altering completed calls. A router without a live registry
/// keeps the snapshot-only behavior (tests and pool-less paths).
#[derive(Debug, Clone)]
pub struct ApprovalRouter {
    snapshot: ExecutionPolicySnapshot,
    live_policy: Option<(Arc<LivePolicyRegistry>, String)>,
    /// Turn-scoped cancellation signal. When the turn stops while a human
    /// wait is pending, the wait unregisters and resolves as a typed deny.
    cancel: Option<tokio_util::sync::CancellationToken>,
    /// Explicit rollout flag for the reviewer. `false` (default)
    /// means `Automatic` safely defers to the human; `true` is reserved
    /// for the reviewer implementation and must never auto-allow.
    automatic_rollout: bool,
    /// Upper bound on the human wait. `None` (the default) waits until the
    /// user actually answers.
    ///
    /// There was a hardcoded 300s bound here. Combined with the registry's
    /// own 310s sweep it meant a permission the user had merely not looked
    /// at yet was denied out from under them, with no dialog and no error —
    /// the tool simply failed. Blocking by default is the honest contract:
    /// the request stays pending until the user decides, the turn stays
    /// parked, and the wait is only bounded when the operator opts in.
    approval_timeout: Option<Duration>,
}

impl ApprovalRouter {
    pub fn new(snapshot: ExecutionPolicySnapshot) -> Self {
        Self {
            snapshot,
            live_policy: None,
            cancel: None,
            automatic_rollout: false,
            approval_timeout: None,
        }
    }

    /// Attach the daemon-owned live policy projection for `principal_id`.
    ///
    /// The durable preference store remains the compare-and-set authority;
    /// this handle lets an active turn observe the latest published revision
    /// without waiting for the next turn admission.
    pub fn with_live_policy(
        mut self,
        registry: Arc<LivePolicyRegistry>,
        principal_id: impl Into<String>,
    ) -> Self {
        self.live_policy = Some((registry, principal_id.into()));
        self
    }

    /// Attach the turn's cancellation token. A cancelled turn resolves a
    /// pending human wait as `turn_cancelled_deny` instead of leaving the
    /// approval dialog and pending entry stranded.
    pub fn with_cancellation(mut self, cancellation: tokio_util::sync::CancellationToken) -> Self {
        self.cancel = Some(cancellation);
        self
    }

    /// Explicit rollout gate. callers must leave this `false`.
    pub fn with_automatic_rollout(mut self, enabled: bool) -> Self {
        self.automatic_rollout = enabled;
        self
    }

    /// Bound the human wait. `None` (the default) waits indefinitely.
    ///
    /// A caller that sets this must also raise
    /// [`PermissionRegistry::set_pending_ttl`] above the same duration (plus a
    /// grace margin) so the registry's leak guard cannot evict a request this
    /// router is still waiting on.
    pub fn with_approval_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.approval_timeout = timeout;
        self
    }

    /// The configured human-wait bound, or `None` when unbounded.
    pub fn approval_timeout(&self) -> Option<Duration> {
        self.approval_timeout
    }

    pub fn snapshot(&self) -> &ExecutionPolicySnapshot {
        &self.snapshot
    }

    pub fn approval_mode(&self) -> ApprovalMode {
        self.live_policy
            .as_ref()
            .and_then(|(registry, principal_id)| registry.current(principal_id))
            .map(|policy| policy.approval_mode)
            .unwrap_or_else(|| self.snapshot.approval_mode())
    }

    /// Pure routing for deterministic `Allow`/`Deny`. Escalations require
    /// [`Self::resolve_escalation`] (Yolo/Automatic) or
    /// [`Self::request_human_approval`] (Interactive).
    pub fn decide_deterministic(&self, verdict: &DeterministicVerdict) -> ApprovalDecision {
        match verdict {
            DeterministicVerdict::Allow => {
                ApprovalDecision::allow(source::PERMISSION_EVALUATION, "deterministic allow")
            }
            DeterministicVerdict::Deny { reason, source } => {
                ApprovalDecision::deny(source.clone(), reason.clone())
            }
            DeterministicVerdict::Escalate { request } => self.route_escalation(request),
        }
    }

    /// Route an escalation without human I/O. Interactive escalations
    /// return `DeferUser` here; use [`Self::request_human_approval`] to
    /// perform the single human wait.
    pub fn route_escalation(&self, request: &ApprovalRequest) -> ApprovalDecision {
        match self.approval_mode() {
            ApprovalMode::Interactive => ApprovalDecision::defer(
                source::USER_CHOICE,
                format!(
                    "interactive escalation for '{}': {}",
                    request.tool,
                    request
                        .escalation_reasons
                        .first()
                        .cloned()
                        .unwrap_or_default()
                ),
            ),
            ApprovalMode::Yolo => ApprovalDecision::allow(
                source::YOLO,
                format!(
                    "yolo auto-allow escalation for '{}' within authority ceiling",
                    request.tool
                ),
            ),
            ApprovalMode::Automatic => {
                // The sync route still never auto-allows. The async
                // reviewer (`super::reviewer::resolve_automatic_escalation`)
                // is the only path that may return Allow/Deny for
                // Automatic, with strict schema and fail-closed semantics.
                // Direct sync callers without a reviewer backend defer
                // safely here, regardless of the rollout flag.
                let _ = self.automatic_rollout;
                ApprovalDecision::defer(
                    source::AUTOMATIC_DEFER,
                    "automatic reviewer unavailable (M006); deferred to human",
                )
            }
        }
    }

    /// The single production human-wait owner. Registers before publishing,
    /// waits for the human, and unregisters.
    ///
    /// The wait is unbounded unless [`Self::with_approval_timeout`] supplied a
    /// bound. A timeout is recorded distinctly from an explicit user deny
    /// (`timeout_deny`); a responder channel that closes without a decision is
    /// also a deny, but reported as a closed channel rather than a timeout so
    /// an operator reading the audit trail is not told the user ran out of
    /// patience when the waiter actually went away.
    ///
    /// Returns the normalized decision plus whether the human chose an
    /// `Always` persistence style and whether the outcome allows execution.
    pub async fn request_human_approval(
        &self,
        perm_id: &str,
        request: &ApprovalRequest,
        args: Option<serde_json::Value>,
    ) -> HumanApprovalOutcome {
        use crate::bus::events::AppEvent;
        use crate::bus::{global::GlobalEventBus, PermissionDecision, PermissionRegistry};

        // Subscribe before reading the current mode so a publish that lands
        // between the two cannot be missed.
        let mut live_rx = self
            .live_policy
            .as_ref()
            .map(|(registry, _)| registry.subscribe());
        let entry_mode = self.approval_mode();
        if entry_mode == ApprovalMode::Yolo {
            // A live switch to YOLO before the wait begins resolves the
            // eligible escalation without ever mounting a human dialog.
            return HumanApprovalOutcome {
                decision: ApprovalDecision::allow(
                    source::YOLO,
                    "yolo auto-allow escalation while approval pending",
                ),
                persist: false,
                allow: true,
                reroute: None,
            };
        }
        if self
            .cancel
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
        {
            return HumanApprovalOutcome {
                decision: ApprovalDecision::deny(
                    source::TURN_CANCELLED_DENY,
                    "turn cancelled before approval wait began",
                ),
                persist: false,
                allow: false,
                reroute: None,
            };
        }

        let (resp_tx, mut resp_rx) = tokio::sync::oneshot::channel();
        PermissionRegistry::register_with_session(
            request.session_id.clone(),
            request.turn_id.clone(),
            perm_id.to_owned(),
            resp_tx,
        );
        // Unregisters on every exit path, including a dropped/cancelled wait
        // future, so an aborted turn never strands the pending entry.
        let _pending_guard = PendingPermissionGuard::new(&request.session_id, perm_id);
        GlobalEventBus::publish(AppEvent::PermissionPending {
            session_id: request.session_id.clone(),
            perm_id: perm_id.to_owned(),
            turn_id: request.turn_id.clone(),
            tool: request.tool.clone(),
            path: request.path.clone(),
            args,
        });
        // `None` => no deadline: `timeout` is never armed, so the wait
        // resolves only on a real response or a live policy change.
        let deadline = self
            .approval_timeout
            .map(|limit| tokio::time::Instant::now() + limit);
        let mut received: Option<
            Result<PermissionDecision, tokio::sync::oneshot::error::RecvError>,
        > = None;
        let mut timed_out = false;
        let mut cancelled = false;
        let mut live_resolution: Option<LiveWaitResolution> = None;
        let cancellation = self.cancel.clone();
        loop {
            let mode_change = async {
                match live_rx.as_mut() {
                    Some(rx) => {
                        if rx.changed().await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            let timeout_sleep = async {
                match deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            };
            let cancel_signal = async {
                match &cancellation {
                    Some(token) => token.cancelled().await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                biased;
                resp = &mut resp_rx => {
                    received = Some(resp);
                    break;
                }
                _ = cancel_signal => {
                    cancelled = true;
                    break;
                }
                _ = mode_change => {
                    match self.approval_mode() {
                        ApprovalMode::Yolo => {
                            live_resolution = Some(LiveWaitResolution::Yolo);
                            break;
                        }
                        // Only a wait begun outside Automatic re-routes to
                        // the reviewer; an Automatic fallback dialog that is
                        // already waiting for a human must not bounce back
                        // into the reviewer in a loop.
                        ApprovalMode::Automatic if entry_mode != ApprovalMode::Automatic => {
                            live_resolution = Some(LiveWaitResolution::Automatic);
                            break;
                        }
                        _ => {}
                    }
                }
                _ = timeout_sleep => {
                    timed_out = true;
                    break;
                }
            }
        }
        drop(_pending_guard);
        if cancelled {
            return HumanApprovalOutcome {
                decision: ApprovalDecision::deny(
                    source::TURN_CANCELLED_DENY,
                    "turn cancelled while approval pending",
                ),
                persist: false,
                allow: false,
                reroute: None,
            };
        }
        if let Some(resolution) = live_resolution {
            return match resolution {
                LiveWaitResolution::Yolo => HumanApprovalOutcome {
                    decision: ApprovalDecision::allow(
                        source::YOLO,
                        "yolo auto-allow escalation while approval pending",
                    ),
                    persist: false,
                    allow: true,
                    reroute: None,
                },
                LiveWaitResolution::Automatic => HumanApprovalOutcome {
                    decision: ApprovalDecision::defer(
                        source::AUTOMATIC_DEFER,
                        "policy changed to automatic while approval pending",
                    ),
                    persist: false,
                    allow: false,
                    reroute: Some(ApprovalMode::Automatic),
                },
            };
        }
        // A live switch to Interactive (or an unrelated policy revision while
        // still Interactive) keeps the human wait in place; only a real
        // response, timeout, or channel close ends it below.
        let choice = received.and_then(Result::ok);
        match choice {
            Some(PermissionDecision::AllowOnce) => HumanApprovalOutcome {
                decision: ApprovalDecision::allow(source::USER_CHOICE, "human approved"),
                persist: false,
                allow: true,
                reroute: None,
            },
            Some(PermissionDecision::AlwaysAllow) => HumanApprovalOutcome {
                decision: ApprovalDecision::allow(source::USER_CHOICE, "human approved (always)"),
                persist: true,
                allow: true,
                reroute: None,
            },
            Some(PermissionDecision::DenyOnce) => HumanApprovalOutcome {
                decision: ApprovalDecision::deny(source::USER_CHOICE, "human denied"),
                persist: false,
                allow: false,
                reroute: None,
            },
            Some(PermissionDecision::AlwaysDeny) => HumanApprovalOutcome {
                decision: ApprovalDecision::deny(source::USER_CHOICE, "human denied (always)"),
                persist: true,
                allow: false,
                reroute: None,
            },
            // The configured deadline elapsed with no answer.
            None if timed_out => HumanApprovalOutcome {
                decision: ApprovalDecision::deny(source::TIMEOUT_DENY, "approval timeout"),
                persist: false,
                allow: false,
                reroute: None,
            },
            // The responder went away without answering (cancelled turn,
            // registry sweep). Still a deny, but not the user's timeout.
            None => HumanApprovalOutcome {
                decision: ApprovalDecision::deny(
                    source::CHANNEL_CLOSED_DENY,
                    "approval request closed before a decision",
                ),
                persist: false,
                allow: false,
                reroute: None,
            },
        }
    }
}

/// Removes the pending registry entry when the wait ends or its future is
/// dropped (for example when a turn task is aborted mid-wait).
struct PendingPermissionGuard<'a> {
    session_id: &'a str,
    perm_id: &'a str,
}

impl<'a> PendingPermissionGuard<'a> {
    fn new(session_id: &'a str, perm_id: &'a str) -> Self {
        Self {
            session_id,
            perm_id,
        }
    }
}

impl Drop for PendingPermissionGuard<'_> {
    fn drop(&mut self) {
        crate::bus::PermissionRegistry::unregister_scoped(self.session_id, self.perm_id);
    }
}

/// Resolution a pending human wait reached from the live policy projection
/// rather than a human answer.
enum LiveWaitResolution {
    Yolo,
    Automatic,
}

/// Human-wait outcome with persistence intent preserved.
#[derive(Debug, Clone)]
pub struct HumanApprovalOutcome {
    pub decision: ApprovalDecision,
    /// `true` when the human chose `AlwaysAllow`/`AlwaysDeny` and the
    /// caller must attempt the durable store write.
    pub persist: bool,
    pub allow: bool,
    /// Set when a live policy change while the wait was pending requires the
    /// caller to re-evaluate under the new mode (for example Automatic now
    /// owns the escalation). `decision` is only a placeholder in that case.
    pub reroute: Option<ApprovalMode>,
}

fn truncate_bounded(mut value: String, max_len: usize) -> String {
    if value.len() > max_len {
        value.truncate(max_len);
    }
    value = value.replace('\0', "");
    value
}

/// Canonical per-user permission decision path.
///
/// Production `PermissionChecker` constructors must use this so `Always`
/// decisions survive restart. Subagents must not receive an independent
/// global store (pass `None` for ephemeral scope); the parent ceiling
/// remains authoritative.
pub fn canonical_permission_store_path() -> Option<std::path::PathBuf> {
    if let Ok(raw) = std::env::var("CODEGG_PERMISSIONS_PATH") {
        let trimmed = raw.trim().to_owned();
        if !trimmed.is_empty() {
            return Some(std::path::PathBuf::from(trimmed));
        }
    }
    crate::permission::default_store_path()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> ApprovalRequest {
        ApprovalRequest::new(
            "edit",
            Some("/tmp/file".into()),
            Some("edit summary".into()),
            vec!["policy ask".into()],
            None,
            Some("config:1".into()),
            "session-1",
            None,
        )
    }

    fn snapshot_for(mode: ApprovalMode) -> ExecutionPolicySnapshot {
        ExecutionPolicySnapshot::capture(
            mode,
            SandboxProfile::WorkspaceWrite,
            None,
            Some("session-1".into()),
            None,
            Some("config:1".into()),
            None,
        )
    }

    #[test]
    fn human_wait_is_unbounded_by_default() {
        // An unanswered interactive approval stays pending unless bounded explicitly.
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive));
        assert_eq!(
            router.approval_timeout(),
            None,
            "router must wait indefinitely unless a timeout is configured"
        );

        // Opt-in bound is carried through.
        let bounded = router
            .clone()
            .with_approval_timeout(Some(Duration::from_secs(900)));
        assert_eq!(bounded.approval_timeout(), Some(Duration::from_secs(900)));

        // `with_approval_timeout(None)` restores the unbounded default.
        assert_eq!(bounded.with_approval_timeout(None).approval_timeout(), None);
    }

    #[tokio::test]
    async fn bounded_wait_denies_with_timeout_source() {
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive))
            .with_approval_timeout(Some(Duration::from_millis(60)));
        let req = request();

        // Nobody answers: the wait ends on the configured deadline and is
        // recorded as a timeout, not as a user deny.
        let outcome = router.request_human_approval("perm-1", &req, None).await;
        assert!(!outcome.allow);
        assert_eq!(outcome.decision.source(), source::TIMEOUT_DENY);
        assert!(
            outcome.decision.reason().contains("timeout"),
            "tool_batch keys its timeout-specific message off `timeout`, got {:?}",
            outcome.decision.reason()
        );
        // A timeout must never be cached as an `Always` preference.
        assert!(!outcome.persist);
    }

    #[tokio::test]
    async fn unbounded_wait_survives_past_the_old_deadline() {
        // The wait remains pending without a configured deadline, then accepts a late answer.
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive));
        let req = request();

        let mut fut = Box::pin(router.request_human_approval("perm-late", &req, None));

        // Elapsing the wrapper must leave the underlying wait untouched --
        // i.e. there is no deadline armed.
        assert!(
            tokio::time::timeout(Duration::from_millis(120), fut.as_mut())
                .await
                .is_err(),
            "unbounded approval wait must not resolve without a response"
        );

        // A late answer still lands and is honoured.
        assert!(codegg_core::bus::PermissionRegistry::respond_scoped(
            "session-1",
            "perm-late",
            codegg_core::bus::PermissionDecision::AllowOnce
        ));
        let outcome = fut.await;
        assert!(outcome.allow);
        assert!(!outcome.persist);
    }

    #[test]
    fn router_matrix_allow_deny_escalate() {
        let req = request();
        // Allow/Deny are mode-independent.
        for mode in [
            ApprovalMode::Interactive,
            ApprovalMode::Automatic,
            ApprovalMode::Yolo,
        ] {
            let router = ApprovalRouter::new(snapshot_for(mode));
            assert!(router
                .decide_deterministic(&DeterministicVerdict::Allow)
                .allowed());
            let deny = router.decide_deterministic(&DeterministicVerdict::Deny {
                reason: "hard deny".into(),
                source: source::PERMISSION_DENY.into(),
            });
            assert!(!deny.allowed());
            assert_eq!(deny.source(), source::PERMISSION_DENY);
        }
        // Escalate routing per mode.
        let interactive =
            ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive)).route_escalation(&req);
        assert!(matches!(interactive, ApprovalDecision::DeferUser { .. }));

        let yolo = ApprovalRouter::new(snapshot_for(ApprovalMode::Yolo)).route_escalation(&req);
        assert!(yolo.allowed());
        assert_eq!(yolo.source(), source::YOLO);

        let automatic =
            ApprovalRouter::new(snapshot_for(ApprovalMode::Automatic)).route_escalation(&req);
        assert!(!automatic.allowed());
        assert!(matches!(automatic, ApprovalDecision::DeferUser { .. }));
        assert_eq!(automatic.source(), source::AUTOMATIC_DEFER);

        // Automatic never auto-allows even with rollout enabled.
        let rollout = ApprovalRouter::new(snapshot_for(ApprovalMode::Automatic))
            .with_automatic_rollout(true)
            .route_escalation(&req);
        assert!(!rollout.allowed());
    }

    #[test]
    fn hard_deny_always_wins_over_yolo() {
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Yolo));
        let deny = router.decide_deterministic(&DeterministicVerdict::Deny {
            reason: "explicit deny".into(),
            source: source::PERMISSION_DENY.into(),
        });
        assert!(!deny.allowed());
        assert_ne!(deny.source(), source::YOLO);
    }

    #[test]
    fn snapshot_is_captured_and_child_ceiling_enforced() {
        let parent = snapshot_for(ApprovalMode::Interactive);
        assert!(parent
            .narrow_for_child(ApprovalMode::Yolo, SandboxProfile::WorkspaceWrite)
            .is_err());
        let yolo_parent = snapshot_for(ApprovalMode::Yolo);
        assert!(yolo_parent
            .narrow_for_child(ApprovalMode::Interactive, SandboxProfile::ReadOnly)
            .is_ok());
    }

    #[test]
    fn request_bounds_sensitive_shapes() {
        let req = ApprovalRequest::new(
            "bash",
            Some("/tmp/x".into()),
            Some("x".repeat(5000)),
            vec!["r".repeat(5000); 20],
            None,
            None,
            "s",
            None,
        );
        assert!(req.args_summary.unwrap().len() <= 512);
        assert_eq!(req.escalation_reasons.len(), 8);
        assert!(req.tool.len() <= 128);
    }

    #[test]
    fn canonical_store_path_prefers_env_override() {
        std::env::remove_var("CODEGG_PERMISSIONS_PATH");
        let _ = crate::permission::default_store_path();
        std::env::set_var("CODEGG_PERMISSIONS_PATH", "/tmp/m003-perms.json");
        assert_eq!(
            canonical_permission_store_path(),
            Some(std::path::PathBuf::from("/tmp/m003-perms.json"))
        );
        std::env::remove_var("CODEGG_PERMISSIONS_PATH");
    }

    const LIVE_PRINCIPAL: &str = "principal-live";

    async fn wait_until_pending(perm_id: &str) {
        for _ in 0..500 {
            if codegg_core::bus::PermissionRegistry::resolve_pending_owner(perm_id).is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        panic!("permission '{perm_id}' never became pending");
    }

    fn live_registry_for(principal: &str, mode: ApprovalMode) -> Arc<LivePolicyRegistry> {
        let registry = Arc::new(LivePolicyRegistry::new());
        assert!(registry.publish(
            &principal.to_owned(),
            &RuntimePreference {
                principal_id: principal.to_owned(),
                approval_mode: Some(mode),
                sandbox_profile: Some(SandboxProfile::WorkspaceWrite),
                network_intent: None,
                last_provider_connection_id: None,
                last_model_id: None,
                last_task_provider_connection_id: None,
                last_task_model_id: None,
                reasoning_selection: None,
                revision: 1,
                updated_at_ms: 1,
            }
        ));
        registry
    }

    #[tokio::test]
    async fn live_policy_yolo_resolves_a_pending_human_wait() {
        let registry = live_registry_for(LIVE_PRINCIPAL, ApprovalMode::Interactive);
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive))
            .with_live_policy(Arc::clone(&registry), LIVE_PRINCIPAL);
        let req = request();
        let wait_router = router.clone();
        let wait_req = req.clone();
        let mut handle = tokio::spawn(async move {
            wait_router
                .request_human_approval("perm-live-yolo", &wait_req, None)
                .await
        });
        wait_until_pending("perm-live-yolo").await;
        assert!(registry.publish(
            &LIVE_PRINCIPAL.to_owned(),
            &RuntimePreference {
                principal_id: LIVE_PRINCIPAL.to_owned(),
                approval_mode: Some(ApprovalMode::Yolo),
                sandbox_profile: Some(SandboxProfile::WorkspaceWrite),
                network_intent: None,
                last_provider_connection_id: None,
                last_model_id: None,
                last_task_provider_connection_id: None,
                last_task_model_id: None,
                reasoning_selection: None,
                revision: 2,
                updated_at_ms: 2,
            }
        ));
        let outcome = tokio::time::timeout(Duration::from_secs(2), &mut handle)
            .await
            .expect("live yolo policy must resolve the pending wait")
            .expect("wait task must not panic");
        assert!(outcome.allow);
        assert!(!outcome.persist);
        assert_eq!(outcome.decision.source(), source::YOLO);
        assert_eq!(outcome.reroute, None);
        assert!(
            codegg_core::bus::PermissionRegistry::resolve_pending_owner("perm-live-yolo").is_none(),
            "resolved live wait must unregister its pending entry"
        );
    }

    #[tokio::test]
    async fn live_policy_automatic_reroutes_a_pending_human_wait() {
        let registry = live_registry_for(LIVE_PRINCIPAL, ApprovalMode::Interactive);
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive))
            .with_live_policy(Arc::clone(&registry), LIVE_PRINCIPAL);
        let req = request();
        let wait_router = router.clone();
        let wait_req = req.clone();
        let mut handle = tokio::spawn(async move {
            wait_router
                .request_human_approval("perm-live-auto", &wait_req, None)
                .await
        });
        wait_until_pending("perm-live-auto").await;
        assert!(registry.publish(
            &LIVE_PRINCIPAL.to_owned(),
            &RuntimePreference {
                principal_id: LIVE_PRINCIPAL.to_owned(),
                approval_mode: Some(ApprovalMode::Automatic),
                sandbox_profile: Some(SandboxProfile::WorkspaceWrite),
                network_intent: None,
                last_provider_connection_id: None,
                last_model_id: None,
                last_task_provider_connection_id: None,
                last_task_model_id: None,
                reasoning_selection: None,
                revision: 2,
                updated_at_ms: 2,
            }
        ));
        let outcome = tokio::time::timeout(Duration::from_secs(2), &mut handle)
            .await
            .expect("live automatic policy must end the human wait for rerouting")
            .expect("wait task must not panic");
        assert!(!outcome.allow);
        assert!(!outcome.persist);
        assert_eq!(outcome.reroute, Some(ApprovalMode::Automatic));
        assert_eq!(outcome.decision.source(), source::AUTOMATIC_DEFER);
    }

    #[tokio::test]
    async fn live_policy_interactive_keeps_a_pending_human_wait() {
        let registry = live_registry_for(LIVE_PRINCIPAL, ApprovalMode::Interactive);
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive))
            .with_live_policy(Arc::clone(&registry), LIVE_PRINCIPAL);
        let req = request();
        let wait_router = router.clone();
        let wait_req = req.clone();
        let mut handle = tokio::spawn(async move {
            wait_router
                .request_human_approval("perm-live-interactive", &wait_req, None)
                .await
        });
        wait_until_pending("perm-live-interactive").await;
        // A sandbox revision change under Interactive does not resolve or
        // cancel the pending human decision.
        assert!(registry.publish_parts(
            LIVE_PRINCIPAL,
            ApprovalMode::Interactive,
            SandboxProfile::ReadOnly,
            codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            2,
        ));
        assert!(
            tokio::time::timeout(Duration::from_millis(80), &mut handle)
                .await
                .is_err(),
            "interactive policy revision must leave the human wait pending"
        );
        assert!(codegg_core::bus::PermissionRegistry::respond_scoped(
            "session-1",
            "perm-live-interactive",
            codegg_core::bus::PermissionDecision::AllowOnce
        ));
        let outcome = tokio::time::timeout(Duration::from_secs(2), &mut handle)
            .await
            .expect("human response must resolve the wait")
            .expect("wait task must not panic");
        assert!(outcome.allow);
        assert_eq!(outcome.decision.source(), source::USER_CHOICE);
        assert_eq!(outcome.reroute, None);
    }

    #[tokio::test]
    async fn live_policy_registry_rejects_stale_and_conflicting_revisions() {
        let registry = LivePolicyRegistry::new();
        let changes = registry.subscribe();
        assert!(registry.publish_parts(
            "principal-a",
            ApprovalMode::Interactive,
            SandboxProfile::WorkspaceWrite,
            codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            2,
        ));
        assert!(changes.has_changed().unwrap_or(false));
        assert!(
            !registry.publish_parts(
                "principal-a",
                ApprovalMode::Yolo,
                SandboxProfile::WorkspaceWrite,
                codegg_core::approval::NetworkIntent::LegacyUnrestricted,
                1,
            ),
            "a stale revision must never overwrite newer live policy"
        );
        assert!(
            !registry.publish_parts(
                "principal-a",
                ApprovalMode::Yolo,
                SandboxProfile::WorkspaceWrite,
                codegg_core::approval::NetworkIntent::LegacyUnrestricted,
                2,
            ),
            "a conflicting value at the same revision must be rejected"
        );
        assert!(registry.publish_parts(
            "principal-a",
            ApprovalMode::Yolo,
            SandboxProfile::FullHost,
            codegg_core::approval::NetworkIntent::OfflineRequired,
            3,
        ));
        let current = registry.current("principal-a").expect("published policy");
        assert_eq!(current.approval_mode, ApprovalMode::Yolo);
        assert_eq!(current.sandbox_profile, SandboxProfile::FullHost);
        assert_eq!(
            current.network_intent,
            codegg_core::approval::NetworkIntent::OfflineRequired
        );
        assert_eq!(current.policy_revision(), "runtime:3");
        assert!(
            registry.current("principal-b").is_none(),
            "live policy must not leak across principals"
        );
    }

    #[tokio::test]
    async fn live_policy_yolo_at_entry_never_registers_a_pending_dialog() {
        let registry = live_registry_for(LIVE_PRINCIPAL, ApprovalMode::Yolo);
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive))
            .with_live_policy(Arc::clone(&registry), LIVE_PRINCIPAL);
        let outcome = router
            .request_human_approval("perm-live-entry-yolo", &request(), None)
            .await;
        assert!(outcome.allow);
        assert_eq!(outcome.decision.source(), source::YOLO);
        assert!(
            codegg_core::bus::PermissionRegistry::resolve_pending_owner("perm-live-entry-yolo")
                .is_none(),
            "a wait resolved by live YOLO must not register a pending entry"
        );
    }

    #[tokio::test]
    async fn a_cancelled_turn_resolves_a_pending_wait_and_unregisters_it() {
        let token = tokio_util::sync::CancellationToken::new();
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive))
            .with_cancellation(token.clone());
        let req = request();
        let wait_router = router.clone();
        let mut handle = tokio::spawn(async move {
            wait_router
                .request_human_approval("perm-cancel-pending", &req, None)
                .await
        });
        wait_until_pending("perm-cancel-pending").await;
        token.cancel();
        let outcome = tokio::time::timeout(Duration::from_secs(2), &mut handle)
            .await
            .expect("turn cancellation must end the human wait")
            .expect("wait task must not panic");
        assert!(!outcome.allow);
        assert!(!outcome.persist);
        assert_eq!(outcome.decision.source(), source::TURN_CANCELLED_DENY);
        assert_eq!(outcome.reroute, None);
        assert!(
            !codegg_core::bus::PermissionRegistry::is_registered_scoped(
                "session-1",
                "perm-cancel-pending"
            ),
            "a cancelled wait must unregister its pending entry"
        );
    }

    #[tokio::test]
    async fn an_already_cancelled_turn_denies_without_registration() {
        let token = tokio_util::sync::CancellationToken::new();
        token.cancel();
        let router =
            ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive)).with_cancellation(token);
        let outcome = router
            .request_human_approval("perm-cancel-entry", &request(), None)
            .await;
        assert!(!outcome.allow);
        assert_eq!(outcome.decision.source(), source::TURN_CANCELLED_DENY);
        assert!(
            codegg_core::bus::PermissionRegistry::resolve_pending_owner("perm-cancel-entry")
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_dropped_wait_future_unregisters_its_pending_entry() {
        let router = ApprovalRouter::new(snapshot_for(ApprovalMode::Interactive));
        let req = request();
        let wait_router = router.clone();
        let handle = tokio::spawn(async move {
            wait_router
                .request_human_approval("perm-dropped-wait", &req, None)
                .await
        });
        wait_until_pending("perm-dropped-wait").await;
        handle.abort();
        let mut cleared = false;
        for _ in 0..500 {
            if codegg_core::bus::PermissionRegistry::resolve_pending_owner("perm-dropped-wait")
                .is_none()
            {
                cleared = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(
            cleared,
            "an aborted wait must not leave a pending entry behind"
        );
    }
}
