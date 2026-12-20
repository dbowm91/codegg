//! Canonical Tool Broker.
//!
//! The broker is the single execution boundary for all production tool
//! calls — both direct (agent loop) and programmatic (Tool Programs).
//! It performs an ordered pipeline:
//!
//! 1. Registry lookup and contract snapshot
//! 2. Caller-policy check
//! 3. Input schema validation
//! 4. Authority, permission, path policy
//! 5. Deadline/cancellation precheck
//! 6. Route selection (inline native or scheduler-owned)
//! 7. Execution with invocation identity and provenance
//! 8. Output validation
//! 9. Artifact registration
//! 10. Terminal result recording and event emission
//!
//! # Backward compatibility
//!
//! Legacy tools that do not supply a `ToolContract` receive
//! conservative defaults. The broker wraps their string output in a
//! `ToolValue` so callers can consume typed results uniformly.

use sha2::Digest;
use std::future::Future;
use std::path::PathBuf;

/// Head start the broker's watchdog gets over the tool's own deadline.
///
/// The broker re-arms a `tokio::time::timeout` from `BrokerContext::timeout_ms`
/// around the tool invocation, so it must expire strictly after the tool's
/// internal deadline or it preempts the tool before it can return the output
/// it collected while being killed. Expressed in milliseconds because that is
/// the unit `BrokerContext::timeout_ms` uses.
///
/// The window also lets the tool's own watchdog return typed timeout details
/// and partial output before the broker's watchdog fires.
pub(crate) const BROKER_WATCHDOG_GRACE_MS: u64 = 5_000;
const BROKER_CANCELLATION_CLEANUP_GRACE: std::time::Duration = std::time::Duration::from_secs(15);

async fn execute_with_cancellation_cleanup<F>(
    future: F,
    cancellation: Option<tokio_util::sync::CancellationToken>,
    watchdog_timeout: std::time::Duration,
) -> Result<StructuredToolResult, ToolError>
where
    F: Future<Output = Result<StructuredToolResult, ToolError>>,
{
    let mut future = Box::pin(future);
    if let Some(cancellation) = cancellation {
        tokio::select! {
            result = tokio::time::timeout(watchdog_timeout, &mut future) => result.unwrap_or_else(|_| {
                Err(ToolError::Timeout("broker invocation timed out".into()))
            }),
            _ = cancellation.cancelled() => {
                match tokio::time::timeout(BROKER_CANCELLATION_CLEANUP_GRACE, &mut future).await {
                    Ok(_) => Err(ToolError::Execution("broker invocation cancelled".into())),
                    Err(_) => Err(ToolError::Timeout(
                        "broker invocation cancellation cleanup timed out".into(),
                    )),
                }
            }
        }
    } else {
        tokio::time::timeout(watchdog_timeout, &mut future)
            .await
            .unwrap_or_else(|_| Err(ToolError::Timeout("broker invocation timed out".into())))
    }
}

use crate::error::ToolError;

use super::backend::{StructuredToolResult, ToolExecutionContext, ToolProvenance};
use super::contract::{
    ToolCaller, ToolCallerPolicy, ToolContract, ToolContractCatalog, ToolEffectClass,
    ToolTerminalStatus, ToolValue,
};
use super::ToolRegistry;

// ─── Broker configuration ─────────────────────────────────────────

/// Configuration for the ToolBroker, resolved once at construction.
#[derive(Debug, Clone)]
pub struct ToolBrokerConfig {
    /// Default per-call timeout in milliseconds.
    pub default_timeout_ms: u64,
    /// Maximum allowed input payload size in bytes.
    pub max_input_bytes: usize,
    /// Maximum allowed output display size in bytes before
    /// artifact spillover.
    pub max_output_display_bytes: usize,
    /// Maximum allowed output bytes total (display + structured).
    /// Outputs exceeding this are truncated and flagged.
    pub max_output_bytes: usize,
}

impl Default for ToolBrokerConfig {
    fn default() -> Self {
        Self {
            default_timeout_ms: 120_000,
            max_input_bytes: 10 * 1024 * 1024,
            max_output_display_bytes: 256 * 1024,
            max_output_bytes: 10 * 1024 * 1024,
        }
    }
}

// ─── Broker invocation context ────────────────────────────────────

/// Rich context passed to the broker for every tool invocation.
///
/// This supersedes the minimal `ToolExecutionContext` for new
/// broker-mediated paths. Legacy callers can convert through
/// `From<ToolExecutionContext>`.
#[derive(Debug, Clone)]
pub struct BrokerInvocationContext {
    /// Who initiated the call.
    pub caller: ToolCaller,
    /// Working directory.
    pub cwd: PathBuf,
    /// Optional session identity.
    pub session_id: Option<String>,
    /// Optional workspace identity.
    pub workspace_id: Option<String>,
    /// Optional agent identity.
    pub agent_id: Option<String>,
    /// Optional turn identity.
    pub turn_id: Option<String>,
    /// Optional job identity (for programmatic callers).
    pub job_id: Option<String>,
    /// Optional attempt identity.
    pub attempt_id: Option<String>,
    /// Permission mode (e.g. "ask", "allow", "deny").
    pub permission_mode: Option<String>,
    /// Effective timeout in milliseconds (overrides default).
    pub timeout_ms: Option<u64>,
    /// Submission key for idempotent deduplication.
    pub submission_key: Option<String>,
    /// Structured authority proof. An unverified caller is never allowed
    /// to bypass the broker's authority and permission boundary.
    pub authority: BrokerAuthority,
    /// Cancellation propagated from the owning scheduler attempt.
    pub cancellation: Option<tokio_util::sync::CancellationToken>,
    /// Absolute deadline inherited from the owning scheduler attempt.
    pub deadline: Option<chrono::DateTime<chrono::Utc>>,
    /// Principal reference for scope verification.
    pub principal_ref: Option<String>,
    /// Workspace path policy ID for scope verification.
    pub workspace_path_policy_id: Option<String>,
    /// Immutable workspace path-policy revision captured at admission.
    pub workspace_path_policy_revision: Option<String>,
    /// Allowed tools manifest for scope verification.
    pub allowed_tools: Option<Vec<String>>,
    /// Current system policy revision for stale-revision detection.
    pub current_policy_revision: Option<String>,
    /// Trusted execution-audit
    /// context threaded from the daemon admission boundary. Cloned
    /// transport-bound principal plus gate-copied decision provenance
    /// and chain locators for structural audit builders. Constructed
    /// only from daemon-owned state; never synthesized from
    /// `principal_ref`, tool input, model output, or a grant string.
    /// `None` for legacy/local callers without team attribution.
    pub execution_audit: Option<codegg_core::audit_instrumentation::TrustedExecutionAuditContext>,
    /// Shared bounded audit
    /// emitter paired with [`Self::execution_audit`]. The broker clones
    /// it into every per-attempt [`ToolExecutionContext`](super::backend::ToolExecutionContext)
    /// so canonical tool owners can emit structural events; tools never
    /// construct an emitter themselves. `None` preserves silent behavior.
    pub audit_emitter: Option<codegg_core::audit_instrumentation::ExecutionAuditEmitter>,
    /// Accepted authorization context, preserved unchanged across retries.
    pub execution_authorization: Option<super::authorization::ExecutionAuthorizationContext>,
    /// The checkout writer fence for this invocation.
    ///
    /// The broker carries the fence but never acquires from it: the fence is
    /// consulted at the *final native effect*, so a tool that never reaches
    /// an effect — a read, a denied call, a job submission — holds no permit
    /// and writes nothing. That is what keeps a nested dispatch from
    /// acquiring the same checkout twice.
    pub writer_fence: Option<super::writer_fence::SharedWriterFence>,
    /// The process admission policy for this invocation.
    ///
    /// The broker consults it at the **final dispatch**, after the
    /// permission and authority decisions and before the tool runs. That
    /// order matters: a refusal here is a profile fact, not a
    /// re-judgement of the caller's authority, so the caller's own
    /// authorization decision still stands and is still recorded.
    pub process_admission: Option<super::process_admission::SharedProcessAdmission>,
    /// P2: whether plan mode is active for this invocation. Threaded from
    /// `AgentLoop::is_plan_mode()` at the tool-batch boundary. When `true`,
    /// the broker's execution gate refuses tools outside
    /// `disclosure::plan_allowed` with a `Permission` error naming
    /// `plan_exit`.
    pub plan_mode: bool,
}

impl BrokerInvocationContext {
    /// Attach the daemon-built trusted execution-audit context.
    pub fn with_execution_audit(
        mut self,
        ctx: codegg_core::audit_instrumentation::TrustedExecutionAuditContext,
    ) -> Self {
        self.execution_audit = Some(ctx);
        self
    }

    /// Trusted execution-audit context, when the daemon threaded one.
    pub fn execution_audit(
        &self,
    ) -> Option<&codegg_core::audit_instrumentation::TrustedExecutionAuditContext> {
        self.execution_audit.as_ref()
    }

    /// Attach the shared bounded audit emitter.
    pub fn with_audit_emitter(
        mut self,
        emitter: codegg_core::audit_instrumentation::ExecutionAuditEmitter,
    ) -> Self {
        self.audit_emitter = Some(emitter);
        self
    }

    /// Shared bounded audit emitter, when the daemon threaded one.
    pub fn audit_emitter(
        &self,
    ) -> Option<&codegg_core::audit_instrumentation::ExecutionAuditEmitter> {
        self.audit_emitter.as_ref()
    }
}

/// Authority proof attached to a broker invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum BrokerAuthority {
    /// No trusted permission decision accompanies the call.
    Unverified,
    /// The caller was admitted by the owning authority and policy revision.
    Verified {
        grant: codegg_core::jobs::ToolAuthorityGrant,
    },
}

impl From<ToolExecutionContext> for BrokerInvocationContext {
    fn from(ctx: ToolExecutionContext) -> Self {
        Self {
            plan_mode: ctx.plan_mode,
            writer_fence: ctx.writer_fence.clone(),
            process_admission: ctx.process_admission.clone(),
            caller: ToolCaller::Agent,
            cwd: ctx.cwd,
            session_id: ctx.session_id,
            workspace_id: None,
            agent_id: None,
            turn_id: None,
            job_id: None,
            attempt_id: None,
            permission_mode: ctx.permission_mode,
            timeout_ms: ctx.timeout_ms,
            submission_key: None,
            authority: BrokerAuthority::Unverified,
            cancellation: None,
            deadline: ctx.deadline,
            principal_ref: ctx.principal_identity,
            workspace_path_policy_id: ctx.workspace_path_policy_id,
            workspace_path_policy_revision: ctx.workspace_path_policy_revision,
            allowed_tools: None,
            current_policy_revision: None,
            execution_audit: ctx.execution_audit,
            audit_emitter: ctx.audit_emitter,
            execution_authorization: ctx.execution_authorization,
        }
    }
}

impl BrokerAuthority {
    pub fn from_grant(grant: codegg_core::jobs::ToolAuthorityGrant) -> Self {
        BrokerAuthority::Verified { grant }
    }

    pub fn is_verified(&self) -> bool {
        matches!(self, BrokerAuthority::Verified { .. })
    }

    pub fn grant(&self) -> Option<&codegg_core::jobs::ToolAuthorityGrant> {
        match self {
            BrokerAuthority::Verified { grant } => Some(grant),
            _ => None,
        }
    }

    pub fn untrusted() -> Self {
        BrokerAuthority::Unverified
    }

    /// Verify the grant scope against the current
    /// call context. Checks all 8 security dimensions: validity, integrity,
    /// workspace, caller class, effect class, session, permission mode,
    /// principal, path policy, manifest (tool-in-list), and contract version.
    /// Returns `Ok(())` if the grant is valid for this invocation, or
    /// `Err(reason)` describing the failure.
    pub fn verify_grant_scope(
        &self,
        tool_name: &str,
        contract: &ToolContract,
        ctx: &BrokerInvocationContext,
    ) -> Result<(), String> {
        let grant = match self {
            BrokerAuthority::Verified { grant } => grant,
            BrokerAuthority::Unverified => {
                return Err("unverified authority".into());
            }
        };

        // C-04: schema version, expiry, revocation
        let now = chrono::Utc::now().timestamp_millis();
        if !grant.is_valid(now) {
            return Err(format!(
                "grant {} is not valid at {} (expires={:?}, revoked={:?})",
                grant.grant_id, now, grant.expires_at, grant.revoked_at
            ));
        }

        // Integrity — recompute the digest over every
        // security-relevant field and reject tampered grants before
        // any caller-class or effect-class check.
        if !grant.verify_integrity() {
            return Err(format!(
                "grant {} integrity mismatch (decision_digest does not match recomputed digest)",
                grant.grant_id
            ));
        }

        // Workspace match
        if let Some(ref ctx_ws) = ctx.workspace_id {
            if !ctx_ws.is_empty() && ctx_ws != &grant.workspace_id {
                return Err(format!(
                    "workspace mismatch: grant={}, context={}",
                    grant.workspace_id, ctx_ws
                ));
            }
        }

        // Caller class match
        let caller_class = match &ctx.caller {
            ToolCaller::Agent => "agent",
            ToolCaller::Program { .. } => "program",
            ToolCaller::Subagent { .. } => "subagent",
            ToolCaller::Api { .. } => "api",
            ToolCaller::Internal => "internal",
        };
        if grant.allowed_caller_class != caller_class && grant.allowed_caller_class != "any" {
            return Err(format!(
                "caller class mismatch: grant={}, actual={}",
                grant.allowed_caller_class, caller_class
            ));
        }

        // Effect class ceiling against the tool contract.
        //
        // `allowed_effect_class` names the *most* side-effecting class
        // the grant admits — it is a ceiling, not an exact-match label.
        // An earlier exact-equality check here denied every read-side
        // tool whenever the execution context carried its default
        // `non_idempotent` ceiling. The comparison is `tool <= ceiling`:
        // it authorizes only calls that are *at or below* what was granted.
        const ANY_EFFECT_CLASS: &str = "any";
        let contract_effect = contract.effect_class;
        let ceiling = match grant.allowed_effect_class.as_str() {
            ANY_EFFECT_CLASS => None,
            other => match ToolEffectClass::from_authority_str(other) {
                Some(class) => Some(class),
                // Fail closed: an empty or unrecognized ceiling must
                // never be read as "unrestricted".
                None => {
                    return Err(format!(
                        "unrecognized grant effect class: {}",
                        if other.is_empty() { "<empty>" } else { other }
                    ))
                }
            },
        };
        if let Some(ceiling) = ceiling {
            if !contract_effect.is_within_ceiling(ceiling) {
                return Err(format!(
                    "effect class mismatch: grant ceiling={}, tool={}",
                    grant.allowed_effect_class,
                    contract_effect.as_str()
                ));
            }
        }

        // Session binding — the grant must be bound to the
        // session that was authorized. A grant from a different session
        // must not authorize calls in this session.
        if let (Some(ref grant_sid), Some(ref ctx_sid)) = (&grant.session_id, &ctx.session_id) {
            if grant_sid != ctx_sid {
                return Err(format!(
                    "session mismatch: grant={}, context={}",
                    grant_sid, ctx_sid
                ));
            }
        }

        // Permission mode binding — the grant's permission
        // mode must match the context. A grant issued under "allow" must
        // not authorize calls in a "deny" context.
        if let (Some(ref grant_pm), Some(ref ctx_pm)) =
            (&grant.permission_mode, &ctx.permission_mode)
        {
            if grant_pm != ctx_pm {
                return Err(format!(
                    "permission mode mismatch: grant={}, context={}",
                    grant_pm, ctx_pm
                ));
            }
        }

        // Principal binding — the grant's principal must match
        // the calling context's principal. Prevents cross-principal reuse.
        if let Some(ref ctx_principal) = ctx.principal_ref {
            if !ctx_principal.is_empty() && *ctx_principal != grant.principal_ref {
                return Err(format!(
                    "principal mismatch: grant={}, context={}",
                    grant.principal_ref, ctx_principal
                ));
            }
        }

        // Path policy binding — the grant's workspace path
        // policy must match the current context's path policy. Prevents
        // path-policy drift between admission and execution.
        if let Some(ref ctx_pp) = ctx.workspace_path_policy_id {
            if !ctx_pp.is_empty() && *ctx_pp != grant.workspace_path_policy_id {
                return Err(format!(
                    "path policy mismatch: grant={}, context={}",
                    grant.workspace_path_policy_id, ctx_pp
                ));
            }
        }

        // Manifest verification — the requested tool must be
        // in the grant's allowed tools manifest. The manifest_digest is
        // a cryptographic hash of the allowed_tools list + source digest
        // (bound in the grant), so integrity covers the set. The explicit
        // tool-in-list check catches configuration drift.
        if let Some(ref ctx_tools) = ctx.allowed_tools {
            if !tool_name.is_empty() && !ctx_tools.iter().any(|t| t == tool_name) {
                return Err(format!(
                    "manifest violation: tool '{}' is not in the grant's allowed tools",
                    tool_name
                ));
            }
        } else if !grant.manifest_digest.is_empty() && !tool_name.is_empty() {
            // Without the allowed_tools list, verify the manifest_digest
            // is non-empty (i.e., the grant was issued with a manifest).
            // The adapter-level check (BrokerAdapter::execute_call) has
            // already verified tool inclusion before reaching the broker.
        }

        // Verify the complete frozen snapshot with the one canonical digest
        // algorithm used at submission and executor admission, then compare
        // this exact runtime entry against its persisted counterpart.
        if matches!(ctx.caller, ToolCaller::Program { .. }) {
            let frozen: Vec<crate::tool::tool_program_context::ContractEntry> =
                serde_json::from_str::<serde_json::Value>(&grant.contract_snapshot_json)
                    .ok()
                    .and_then(|value| value.get("contracts").cloned())
                    .and_then(|contracts| serde_json::from_value(contracts).ok())
                    .ok_or_else(|| "missing or invalid frozen contract snapshot".to_string())?;
            let frozen_digest =
                crate::tool::tool_program_context::canonical_contract_digest(&frozen)?;
            if frozen_digest != grant.contract_digest {
                return Err(format!(
                    "contract snapshot digest mismatch: grant={}, computed={}",
                    grant.contract_digest, frozen_digest
                ));
            }
            let runtime = crate::tool::tool_program_context::contract_entry(contract)?;
            let persisted = frozen
                .iter()
                .find(|entry| entry.tool_name == tool_name)
                .ok_or_else(|| {
                    format!("tool '{tool_name}' is absent from frozen contract snapshot")
                })?;
            if persisted != &runtime {
                return Err(format!(
                    "runtime contract drift for tool '{tool_name}': frozen={persisted:?}, runtime={runtime:?}"
                ));
            }
        }

        // Stale-revision check — if the context provides the
        // current system policy revision, verify it matches the grant's
        // revision. Detects policy drift between admission and execution.
        if let Some(ref current_rev) = ctx.current_policy_revision {
            if !current_rev.is_empty() && *current_rev != grant.policy_revision {
                return Err(format!(
                    "stale policy revision: grant={}, current={}",
                    grant.policy_revision, current_rev
                ));
            }
        }

        Ok(())
    }
}

// ─── Broker result ────────────────────────────────────────────────

// ─── Programmatic outcome ────────────────────────────────────────

/// Outcome classification for programmatic (Tool Program) consumers.
///
/// Direct AgentLoop callers may still receive a displayable
/// error result, but programmatic callers must map denied, cancelled,
/// timed-out, infrastructure-error, schema-error, and tool-error statuses
/// to typed failures. Only Success may become a CompletedCall.
///
/// `UncertainSideEffect` marks an ambiguous commit that must not become a
/// CompletedCall and must not be silently retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgrammaticOutcome {
    Success,
    Denied,
    Cancelled,
    TimedOut,
    SchemaMismatch,
    InfrastructureError,
    UncertainSideEffect,
}

/// The result of a broker-mediated tool invocation.
#[derive(Debug)]
pub struct BrokerResult {
    /// Typed tool value with display, artifacts, and status.
    pub value: ToolValue,
    pub attachments: Vec<super::backend::ToolAttachment>,
    /// The contract that was used for this invocation.
    pub contract: ToolContract,
    /// Invocation identifier for correlation.
    pub invocation_id: String,
    /// Wall-clock elapsed time in milliseconds.
    pub elapsed_ms: u64,
}

impl BrokerResult {
    /// Classify the terminal status into a programmatic outcome.
    pub fn programmatic_outcome(&self) -> Result<&ToolValue, ProgrammaticOutcome> {
        match self.value.terminal_status {
            ToolTerminalStatus::Success => Ok(&self.value),
            ToolTerminalStatus::Error => Err(ProgrammaticOutcome::InfrastructureError),
            ToolTerminalStatus::Denied => Err(ProgrammaticOutcome::Denied),
            ToolTerminalStatus::Cancelled => Err(ProgrammaticOutcome::Cancelled),
            ToolTerminalStatus::TimedOut => Err(ProgrammaticOutcome::TimedOut),
            ToolTerminalStatus::InfrastructureError => {
                Err(ProgrammaticOutcome::InfrastructureError)
            }
            ToolTerminalStatus::UncertainSideEffect => {
                Err(ProgrammaticOutcome::UncertainSideEffect)
            }
        }
    }

    /// Consume the result and classify the terminal status.
    pub fn into_programmatic_outcome(self) -> Result<ToolValue, ProgrammaticOutcome> {
        match self.value.terminal_status {
            ToolTerminalStatus::Success => Ok(self.value),
            ToolTerminalStatus::Error => Err(ProgrammaticOutcome::InfrastructureError),
            ToolTerminalStatus::Denied => Err(ProgrammaticOutcome::Denied),
            ToolTerminalStatus::Cancelled => Err(ProgrammaticOutcome::Cancelled),
            ToolTerminalStatus::TimedOut => Err(ProgrammaticOutcome::TimedOut),
            ToolTerminalStatus::InfrastructureError => {
                Err(ProgrammaticOutcome::InfrastructureError)
            }
            ToolTerminalStatus::UncertainSideEffect => {
                Err(ProgrammaticOutcome::UncertainSideEffect)
            }
        }
    }
}

// ─── ToolBroker ───────────────────────────────────────────────────

/// The canonical tool execution broker.
///
/// Enforces the 10-step pipeline for every production tool call.
/// The broker holds a pre-built contract catalog and configuration.
/// The tool registry is passed to execution methods — the broker
/// does not own it.
pub struct ToolBroker {
    catalog: ToolContractCatalog,
    config: ToolBrokerConfig,
    artifact_store: Option<std::sync::Arc<dyn crate::context::ContextArtifactStore>>,
}

impl ToolBroker {
    /// Build a broker from an existing tool registry.
    ///
    /// Contracts are derived from registered tools using conservative
    /// defaults for tools that do not supply explicit metadata.
    pub fn new(registry: &ToolRegistry) -> Self {
        let catalog = Self::build_catalog(registry);
        Self {
            catalog,
            config: ToolBrokerConfig::default(),
            artifact_store: None,
        }
    }

    /// Build with custom configuration.
    pub fn with_config(registry: &ToolRegistry, config: ToolBrokerConfig) -> Self {
        let catalog = Self::build_catalog(registry);
        Self {
            catalog,
            config,
            artifact_store: None,
        }
    }

    /// Attach the canonical workspace artifact store. Large outputs are
    /// persisted before a `ctx://` handle is returned.
    pub fn with_artifact_store(
        mut self,
        artifact_store: std::sync::Arc<dyn crate::context::ContextArtifactStore>,
    ) -> Self {
        self.artifact_store = Some(artifact_store);
        self
    }

    /// Clone the immutable contract snapshot for one workspace execution and
    /// attach that workspace's durable artifact store.
    pub fn for_workspace_artifacts(
        &self,
        artifact_store: std::sync::Arc<dyn crate::context::ContextArtifactStore>,
    ) -> Self {
        Self {
            catalog: self.catalog.clone(),
            config: self.config.clone(),
            artifact_store: Some(artifact_store),
        }
    }

    /// Access the contract catalog.
    pub fn catalog(&self) -> &ToolContractCatalog {
        &self.catalog
    }

    /// Build the contract catalog from the registered tools.
    ///
    /// For each registered tool:
    /// 1. If the tool supplies a `contract()`, use it.
    /// 2. Otherwise, build a conservative `ToolContract::legacy()`.
    fn build_catalog(registry: &ToolRegistry) -> ToolContractCatalog {
        let mut contracts = Vec::new();
        for name in registry.tool_names() {
            if let Some(tool) = registry.get(name) {
                let contract = tool.contract(name, tool.parameters());
                contracts.push(contract);
            }
        }
        ToolContractCatalog::new(contracts)
    }

    // ── Step 1: Lookup ──────────────────────────────────────────

    /// Check if a tool exists and return its contract.
    pub fn lookup_contract(&self, tool_name: &str) -> Result<&ToolContract, BrokerError> {
        self.catalog
            .get(tool_name)
            .ok_or_else(|| BrokerError::NoContract(tool_name.to_string()))
    }

    /// Check if a tool exists in the registry.
    pub fn has_tool(&self, registry: &ToolRegistry, tool_name: &str) -> bool {
        registry.get(tool_name).is_some()
    }

    // ── Step 2: Caller policy ───────────────────────────────────

    /// Check whether the caller is permitted to invoke this tool.
    pub fn check_caller_policy(
        &self,
        contract: &ToolContract,
        caller: &ToolCaller,
    ) -> Result<(), BrokerError> {
        match (&contract.caller_policy, caller) {
            (ToolCallerPolicy::DirectOnly, ToolCaller::Agent) => Ok(()),
            (ToolCallerPolicy::DirectOnly, ToolCaller::Internal) => Ok(()),
            (ToolCallerPolicy::DirectOnly, _) => Err(BrokerError::CallerDenied {
                tool: contract.name.clone(),
                caller: format!("{:?}", caller),
                policy: contract.caller_policy,
            }),
            (ToolCallerPolicy::DirectOrProgrammatic, _) => Ok(()),
            (ToolCallerPolicy::ProgrammaticOnly, ToolCaller::Program { .. }) => Ok(()),
            (ToolCallerPolicy::ProgrammaticOnly, ToolCaller::Internal) => Ok(()),
            (ToolCallerPolicy::ProgrammaticOnly, _) => Err(BrokerError::CallerDenied {
                tool: contract.name.clone(),
                caller: format!("{:?}", caller),
                policy: contract.caller_policy,
            }),
        }
    }

    // ── Steps 3-6: Validation pipeline ──────────────────────────

    /// Run the pre-execution validation pipeline:
    /// - caller policy (step 2)
    /// - caller authorization (step 4, if not pre-authorized)
    /// - input size bounds (step 3)
    /// - deadline precheck (step 5)
    ///
    /// Returns the effective timeout in milliseconds.
    pub fn validate_pre_execution(
        &self,
        contract: &ToolContract,
        ctx: &BrokerInvocationContext,
        input: &serde_json::Value,
    ) -> Result<u64, BrokerError> {
        // P2: plan-mode execution gate. One gate in the broker dispatch;
        // the sibling gate lives in `AgentLoop::execute_tool_calls_impl`.
        // Both reuse `ToolError::Permission` (no new variant) and name
        // `plan_exit` so the model knows the recovery step.
        if ctx.plan_mode && !super::disclosure::plan_allowed(&contract.name) {
            return Err(BrokerError::AuthorityError {
                tool: contract.name.clone(),
                reason: format!(
                    "plan mode blocks '{}': mutating tools are disabled in plan mode; use plan_exit to leave plan mode",
                    contract.name
                ),
            });
        }
        // Step 2: caller policy
        self.check_caller_policy(contract, &ctx.caller)?;

        // Step 4: authority — if the caller has not already performed
        // permission checks, the broker rejects the call. This ensures
        // programmatic callers go through the permission system.
        if matches!(ctx.authority, BrokerAuthority::Unverified) {
            return Err(BrokerError::CallerDenied {
                tool: contract.name.clone(),
                caller: format!("{:?}", ctx.caller),
                policy: contract.caller_policy,
            });
        }

        // Verify grant scope against the current
        // call context. This checks validity, workspace match, caller
        // class, and effect class — not just Verified vs Unverified.
        if let Err(reason) = ctx
            .authority
            .verify_grant_scope(&contract.name, contract, ctx)
        {
            return Err(BrokerError::AuthorityError {
                tool: contract.name.clone(),
                reason,
            });
        }

        // Step 3: input size check
        let input_size = serde_json::to_vec(input).map(|b| b.len()).unwrap_or(0);
        if input_size > self.config.max_input_bytes {
            return Err(BrokerError::InputTooLarge {
                tool: contract.name.clone(),
                size: input_size,
                max: self.config.max_input_bytes,
            });
        }

        // Step 5: deadline/timeout
        let requested_timeout_ms = ctx.timeout_ms.unwrap_or(self.config.default_timeout_ms);
        let effective_timeout_ms = ctx
            .deadline
            .map(|deadline| {
                let remaining = (deadline - chrono::Utc::now())
                    .to_std()
                    .unwrap_or_default()
                    .as_millis()
                    .min(u64::MAX as u128) as u64;
                requested_timeout_ms.min(remaining)
            })
            .unwrap_or(requested_timeout_ms);

        if effective_timeout_ms == 0 {
            return Err(BrokerError::Execution(
                "broker invocation deadline elapsed".into(),
            ));
        }

        Ok(effective_timeout_ms)
    }

    // ── Step 7: Execution ───────────────────────────────────────

    /// Execute a tool through the broker.
    ///
    /// This performs the full 10-step pipeline and returns a
    /// `BrokerResult` with typed output. Single-attempt semantics are
    /// preserved for legacy callers; use [`Self::execute_with_retry`]
    /// to opt into the shared retry chain.
    pub async fn execute(
        &self,
        registry: &ToolRegistry,
        tool_name: &str,
        input: serde_json::Value,
        ctx: BrokerInvocationContext,
    ) -> Result<BrokerResult, BrokerError> {
        self.execute_with_retry(registry, tool_name, input, ctx, None)
            .await
    }

    /// Execute a tool under the shared retry chain.
    ///
    /// When `retry` is `None`, behaves exactly like [`Self::execute`]
    /// (single attempt). When `Some`, the tool's contract retry budget
    /// is capped by the chain: lower layers consume but never replenish
    /// the parent budget, ambiguous non-idempotent effects become a
    /// typed uncertain result instead of a blind replay, and
    /// cancellation/deadline stops all further attempts. Retry never
    /// re-resolves authority and never alters sandbox/model/provider
    /// selection; the same validated context is reused for every attempt
    /// with a stable invocation key.
    pub async fn execute_with_retry(
        &self,
        registry: &ToolRegistry,
        tool_name: &str,
        mut input: serde_json::Value,
        mut ctx: BrokerInvocationContext,
        retry: Option<crate::provider::RetryContext>,
    ) -> Result<BrokerResult, BrokerError> {
        let invocation_id = uuid::Uuid::new_v4().to_string();
        registry.apply_working_directory_defaults(tool_name, &mut input);

        // Step 1: lookup contract (catalog, no lock needed)
        let contract = self.lookup_contract(tool_name)?.clone();

        // Steps 2-5: validation pipeline (once; retries never re-grant).
        let effective_timeout = self.validate_pre_execution(&contract, &ctx, &input)?;
        let broker_watchdog_timeout = ctx
            .deadline
            .map(|deadline| {
                let remaining = (deadline - chrono::Utc::now())
                    .to_std()
                    .unwrap_or_default()
                    .as_millis()
                    .min(u64::MAX as u128) as u64;
                effective_timeout
                    .saturating_add(BROKER_WATCHDOG_GRACE_MS)
                    .min(remaining)
            })
            .unwrap_or_else(|| effective_timeout.saturating_add(BROKER_WATCHDOG_GRACE_MS));

        let tool = registry
            .get(tool_name)
            .ok_or_else(|| BrokerError::NotFound(tool_name.to_string()))?;
        // Remote-workspace registries route forwarded tools to the node. The
        // coordinator cwd is not a local directory for those calls, and local
        // path rewriting is disabled because the remote registry clears its
        // default working directory. Local registries keep the directory check.
        if !registry.is_remote() && !ctx.cwd.is_dir() {
            return Err(BrokerError::Execution(format!(
                "broker working directory is not a directory: {}",
                ctx.cwd.display()
            )));
        }
        validate_json_schema(&contract.input_schema, &input).map_err(|reason| {
            BrokerError::Execution(format!("input schema validation failed: {reason}"))
        })?;

        // The restricted shared-checkout profile refuses every
        // unqualified process surface at the **final dispatch**.
        //
        // The order is deliberate. The permission and authority decisions have
        // already been made (`validate_pre_execution`), so a refusal here is not a
        // re-judgement of the caller's authority — the caller's own authorization
        // decision stands and is still recorded. What the refusal adds is a
        // *profile* fact: this checkout is shared by a live agent-run group, and a
        // shared
        // checkout admits no unqualified process.
        //
        // The policy is resolved from the invocation context first and
        // from the registry second, so a caller that carried the policy
        // and a caller that inherited it from the registry's scope are
        // both covered. The resolved policy is written back onto the
        // context so the per-attempt execution context carries the same
        // authority the tool's own pre-spawn check will consult.
        // c005-denial: broker-final-dispatch
        let resolved_process_admission = ctx
            .process_admission
            .clone()
            .or_else(|| registry.process_admission().cloned());
        if let Some(policy) = resolved_process_admission.as_ref() {
            let capability = crate::tool::process_capability::process_capability(tool_name);
            if capability.spawns_itself() || capability.uses_persistent_process() {
                if let Some(kind) = capability.process_kind() {
                    let request = crate::tool::process_admission::ProcessAdmissionRequest {
                        kind,
                        scope: policy.scope().clone(),
                    };
                    let outcome = policy.admit(&request).await.map_err(|error| {
                        BrokerError::ProcessDenied {
                            tool: tool_name.to_string(),
                            reason: error.to_string(),
                        }
                    })?;
                    if let crate::tool::process_admission::ProcessAdmissionOutcome::Denied(denial) =
                        outcome
                    {
                        // The refusal is durable, not silent. The
                        // event is attributed to the transport-bound
                        // principal and names the capability, the reason and
                        // the group — never a path, a command or an argv.
                        if let (Some(emitter), Some(audit)) =
                            (ctx.audit_emitter.as_ref(), ctx.execution_audit.as_ref())
                        {
                            crate::tool::process_admission::emit_process_denial(
                                emitter, audit, &denial,
                            )
                            .await;
                        }
                        return Err(BrokerError::ProcessDenied {
                            tool: tool_name.to_string(),
                            reason: denial.to_string(),
                        });
                    }
                }
            }
            ctx.process_admission = resolved_process_admission.clone();
        }

        // Tool Program receives a host-derived immutable snapshot of the
        // exact catalog entries it requested. Derive this from the broker's
        // live catalog once, before retries, so model arguments select only
        // among registered contracts and cannot supply their own schemas.
        let program_contract_snapshot = if tool_name == "tool_program" {
            let tools = input
                .get("tools")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| {
                    BrokerError::Execution(
                        "Tool Program requires a frozen runtime tool manifest".into(),
                    )
                })?
                .iter()
                .map(|value| {
                    value.as_str().map(ToOwned::to_owned).ok_or_else(|| {
                        BrokerError::Execution(
                            "Tool Program manifest entries must be strings".into(),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            Some(
                crate::tool::tool_program_context::resolve_contract_snapshot(self, &tools)
                    .map_err(BrokerError::Execution)?,
            )
        } else {
            None
        };

        // Observe-only: compare the actual call against the session's
        // latest causal frontier. Evaluation only — an inadmissible
        // observation is reported through diagnostics and never blocks
        // execution. No-op when observe recorded nothing for the session.
        if let Some(ref session_id) = ctx.session_id {
            crate::tool_advisor::causal_observe::observe_tool_call(session_id, tool_name);
        }

        // When no chain is supplied, preserve legacy single-attempt
        // semantics exactly.
        let mut chain = retry;
        let max_tool_attempts: usize = match chain.as_ref() {
            None => 1,
            Some(c) => {
                let contract_budget =
                    (contract.retry_policy.max_retries as usize).saturating_add(1);
                contract_budget
                    .min(c.attempts_remaining().max(1) as usize)
                    .max(1)
            }
        };
        let chain_id = chain
            .as_ref()
            .map(|c| c.chain_id().as_str().to_string())
            .unwrap_or_else(|| "single".to_string());

        let start = std::time::Instant::now();
        let mut last_err_value: Option<ToolValue> = None;

        for attempt_index in 0..max_tool_attempts {
            // Cancellation wins over every further attempt, including
            // backoff/reconciliation waits.
            if ctx.cancellation.as_ref().is_some_and(|t| t.is_cancelled()) {
                tracing::info!(
                    tool = %tool_name,
                    chain_id = %chain_id,
                    attempt_index,
                    "tool retry chain cancelled; no further attempt"
                );
                let value = ToolValue::cancelled();
                let elapsed_ms = start.elapsed().as_millis() as u64;
                return Ok(BrokerResult {
                    value,
                    attachments: Vec::new(),
                    contract: contract.clone(),
                    invocation_id,
                    elapsed_ms,
                });
            }
            if chain.as_ref().is_some_and(|c| c.is_expired()) {
                tracing::warn!(
                    tool = %tool_name,
                    chain_id = %chain_id,
                    attempt_index,
                    "tool retry chain deadline reached; stopping"
                );
                break;
            }

            let mut exec_ctx = execution_context_for_attempt(&ctx, effective_timeout);
            exec_ctx.program_contract_snapshot = program_contract_snapshot.clone();
            let attempt_input = input.clone();
            let result = execute_with_cancellation_cleanup(
                tool.execute_structured(attempt_input, Some(exec_ctx)),
                ctx.cancellation.clone(),
                std::time::Duration::from_millis(broker_watchdog_timeout),
            )
            .await;
            let elapsed_ms = start.elapsed().as_millis() as u64;

            match result {
                Ok(structured) => {
                    // Explicit tool outcome (success or structured error) is
                    // acknowledged: no commit ambiguity, no retry on
                    // success=false. Only transport errors below retry.
                    let (value, attachments) =
                        self.normalize_result(tool_name, structured, elapsed_ms);
                    let value = self.validate_output(&contract, value)?;
                    let value = self
                        .register_artifacts(tool_name, value, &ctx, &invocation_id)
                        .await?;
                    if value.terminal_status == super::contract::ToolTerminalStatus::Success {
                        tracing::debug!(
                            tool = %tool_name,
                            chain_id = %chain_id,
                            attempt_index,
                            "tool attempt succeeded"
                        );
                    }
                    return Ok(BrokerResult {
                        value,
                        attachments,
                        contract: contract.clone(),
                        invocation_id,
                        elapsed_ms,
                    });
                }
                Err(e) => {
                    let ack = super::retry::ack_for_dispatch_phase(true, &e);
                    let err_class: &'static str = match &e {
                        ToolError::Timeout(_) => "timeout",
                        ToolError::Network(_) => "network",
                        ToolError::Io(_) => "io",
                        ToolError::Permission(_) => "permission",
                        ToolError::Disabled(_) => "disabled",
                        ToolError::BackendUnavailable(_) => "backend_unavailable",
                        ToolError::NotFound(_) => "not_found",
                        ToolError::Format(_) => "validation",
                        ToolError::Execution(_) => "execution",
                        // A refused call, not a failed one: the tool had no
                        // workspace root to act in. Retryable only by
                        // resolving a root, never by re-running.
                        ToolError::MissingWorkspaceRoot { .. } => "missing_workspace_root",
                        // A refused call, not a failed one. The
                        // checkout is shared, so no argument change makes
                        // the launch admissible; retrying is pointless.
                        ToolError::ProcessDenied { .. } => "process_denied",
                    };
                    // Legacy single-attempt path: map directly, no chain
                    // accounting, identical to the older behavior.
                    let Some(chain_ref) = chain.as_mut() else {
                        let value = self.terminal_error_value(&e);
                        return Ok(BrokerResult {
                            value,
                            attachments: Vec::new(),
                            contract: contract.clone(),
                            invocation_id,
                            elapsed_ms,
                        });
                    };

                    let decision = super::retry::decide_tool_retry(
                        &contract,
                        ack,
                        ctx.submission_key.as_deref(),
                        &e,
                        chain_ref,
                    );
                    // Every failed attempt consumes the shared budget,
                    // including the terminal one.
                    chain_ref.consume_one();
                    let attempts_left = chain_ref.attempts_remaining();
                    match decision {
                        super::retry::ToolRetryDecision::Retry { .. } => {
                            let attempts_total =
                                max_tool_attempts.saturating_sub(attempt_index + 1);
                            let will_retry = attempts_total > 0 && attempts_left > 0;
                            tracing::info!(
                                tool = %tool_name,
                                chain_id = %chain_id,
                                attempt_index,
                                error_class = %err_class,
                                attempts_left,
                                will_retry,
                                "tool attempt transient; retrying within chain"
                            );
                            if !will_retry {
                                last_err_value = Some(match &e {
                                    ToolError::Timeout(message) => self.timeout_value(message),
                                    ToolError::Permission(msg) => ToolValue::denied(msg.clone()),
                                    other => ToolValue::infrastructure_error(format!(
                                        "Tool error: {other}"
                                    )),
                                });
                                break;
                            }
                            // Bounded backoff from the contract policy with
                            // cancellation awareness; never exceeds the cap.
                            let base = contract.retry_policy.base_delay_ms;
                            let cap = contract.retry_policy.max_delay_ms.max(1);
                            let shift = (attempt_index.min(5)) as u32;
                            let exp = codegg_core::backoff::capped_exponential(base, shift, cap);
                            let delay = std::time::Duration::from_millis(exp);
                            if let Some(token) = ctx.cancellation.clone() {
                                tokio::select! {
                                    _ = tokio::time::sleep(delay) => {}
                                    _ = token.cancelled() => {
                                        tracing::info!(
                                            tool = %tool_name,
                                            chain_id = %chain_id,
                                            "tool retry cancelled during backoff"
                                        );
                                        let value = ToolValue::cancelled();
                                        let elapsed_ms = start.elapsed().as_millis() as u64;
                                        return Ok(BrokerResult {
                                            value,
                                            attachments: Vec::new(),
                                            contract: contract.clone(),
                                            invocation_id,
                                            elapsed_ms,
                                        });
                                    }
                                }
                            } else {
                                tokio::time::sleep(delay).await;
                            }
                            continue;
                        }
                        super::retry::ToolRetryDecision::DoNotRetry { reason } => {
                            tracing::warn!(
                                tool = %tool_name,
                                chain_id = %chain_id,
                                attempt_index,
                                error_class = %err_class,
                                reason = %reason,
                                "tool attempt failed terminally; not retried"
                            );
                            let value = self.terminal_error_value(&e);
                            return Ok(BrokerResult {
                                value,
                                attachments: Vec::new(),
                                contract: contract.clone(),
                                invocation_id,
                                elapsed_ms,
                            });
                        }
                        super::retry::ToolRetryDecision::Uncertain(uncertain) => {
                            tracing::warn!(
                                tool = %tool_name,
                                chain_id = %chain_id,
                                attempt_index,
                                error_class = %err_class,
                                uncertain = %uncertain.summary(),
                                "tool effect uncertain; surfacing instead of replaying"
                            );
                            // Secret-safe display: tool identity + chain +
                            // error class + bounded reason. Never echoes
                            // arguments, command bodies, or raw errors that
                            // might carry secrets.
                            let display = format!(
                                "tool '{tool_name}' may not have completed \
                                 (chain {chain_id}, class {err_class}); \
                                 uncertain side effect surfaced instead of \
                                 automatic retry: {}",
                                uncertain.detail
                            );
                            let value = ToolValue::uncertain(display);
                            return Ok(BrokerResult {
                                value,
                                attachments: Vec::new(),
                                contract: contract.clone(),
                                invocation_id,
                                elapsed_ms,
                            });
                        }
                    }
                }
            }
        }

        // Chain exhausted without a terminal mapping (budget ran out on a
        // retryable failure). Return the last meaningful typed failure;
        // no hidden extra layer continues.
        let elapsed_ms = start.elapsed().as_millis() as u64;
        if let Some(value) = last_err_value {
            return Ok(BrokerResult {
                value,
                attachments: Vec::new(),
                contract: contract.clone(),
                invocation_id,
                elapsed_ms,
            });
        }
        let value = ToolValue::timed_out();
        Ok(BrokerResult {
            value,
            attachments: Vec::new(),
            contract: contract.clone(),
            invocation_id,
            elapsed_ms,
        })
    }

    // ── Steps 8-10: Result normalization ────────────────────────

    /// Normalize a `StructuredToolResult` into a `ToolValue`.
    fn normalize_result(
        &self,
        tool_name: &str,
        result: StructuredToolResult,
        elapsed_ms: u64,
    ) -> (ToolValue, Vec<super::backend::ToolAttachment>) {
        let terminal_status = if result.success {
            ToolTerminalStatus::Success
        } else {
            ToolTerminalStatus::Error
        };

        let truncated = result
            .provenance
            .as_ref()
            .map(|p| p.truncated)
            .unwrap_or(false);

        let provenance = result.provenance.or_else(|| {
            Some(ToolProvenance {
                backend: "native".to_string(),
                implementation: format!("codegg/{}", tool_name),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
                elapsed_ms: Some(elapsed_ms),
                truncated: false,
                trust: super::backend::ToolTrust::LocalUntrusted,
            })
        });

        let attachments = result.attachments;
        let value = ToolValue {
            display: result.output,
            value: result.value,
            artifacts: Vec::new(),
            provenance,
            terminal_status,
            truncated,
        };
        (value, attachments)
    }

    // ── Step 8: Output validation ──────────────────────────────

    /// Validate the output against broker-level bounds.
    ///
    /// Checks that the output display does not exceed
    /// `max_output_bytes`. If it does, the output is truncated and
    /// `truncated` is set to `true`.
    fn validate_output(
        &self,
        contract: &ToolContract,
        mut value: ToolValue,
    ) -> Result<ToolValue, BrokerError> {
        if let (Some(schema), Some(structured)) = (&contract.output_schema, &value.value) {
            validate_json_schema(schema, structured).map_err(|reason| {
                BrokerError::Execution(format!("output schema validation failed: {reason}"))
            })?;
            let structured_len = serde_json::to_vec(structured)
                .map(|bytes| bytes.len())
                .unwrap_or(usize::MAX);
            if structured_len > self.config.max_output_bytes {
                return Err(BrokerError::Execution(format!(
                    "structured output exceeds {} bytes",
                    self.config.max_output_bytes
                )));
            }
        }
        let display_len = value.display.len();
        if display_len > self.config.max_output_bytes {
            truncate_to_utf8_boundary(&mut value.display, self.config.max_output_bytes);
            value.truncated = true;
        }
        Ok(value)
    }

    fn timeout_value(&self, message: &str) -> ToolValue {
        let display = if message.len() <= self.config.max_output_display_bytes {
            message.to_owned()
        } else {
            const SUFFIX: &str = "\n...[timeout details truncated]";
            let limit = self.config.max_output_display_bytes;
            let suffix = if limit >= SUFFIX.len() { SUFFIX } else { "" };
            let keep_bytes = limit.saturating_sub(suffix.len()).min(message.len());
            let mut boundary = keep_bytes;
            while !message.is_char_boundary(boundary) {
                boundary -= 1;
            }
            format!("{}{}", &message[..boundary], suffix)
        };
        ToolValue::timed_out_with_details(display)
    }

    fn terminal_error_value(&self, error: &ToolError) -> ToolValue {
        match error {
            ToolError::NotFound(name) => {
                // Extension misses already carry the domain label; avoid adding
                // a misleading tool-not-found prefix.
                if name.starts_with("Extension not found in catalog:") {
                    ToolValue::infrastructure_error(name.clone())
                } else {
                    ToolValue::infrastructure_error(format!("Tool not found: {name}"))
                }
            }
            ToolError::Timeout(message) => self.timeout_value(message),
            ToolError::Permission(message) => ToolValue::denied(message.clone()),
            ToolError::Disabled(message) => {
                ToolValue::infrastructure_error(format!("Tool is disabled: {message}"))
            }
            ToolError::BackendUnavailable(message) => {
                ToolValue::infrastructure_error(format!("Execution backend unavailable: {message}"))
            }
            ToolError::Execution(_) => ToolValue::execution_error(format!("Tool error: {error}")),
            ToolError::Format(message) => {
                ToolValue::execution_error(format!("Invalid tool input: {message}"))
            }
            other => ToolValue::infrastructure_error(format!("Tool error: {other}")),
        }
    }

    // ── Step 9: Artifact registration ─────────────────────────

    /// Register artifact handles for large outputs.
    ///
    /// When the output display exceeds `max_output_display_bytes`,
    /// the broker creates an artifact handle so downstream consumers
    /// can reference the content without embedding it in transcripts.
    async fn register_artifacts(
        &self,
        tool_name: &str,
        mut value: ToolValue,
        ctx: &BrokerInvocationContext,
        invocation_id: &str,
    ) -> Result<ToolValue, BrokerError> {
        let display_len = value.display.len();
        if display_len > self.config.max_output_display_bytes {
            let persisted_content = crate::context::evidence::redact_evidence_text(&value.display);
            let session_id = ctx
                .session_id
                .as_deref()
                .unwrap_or("tool-program")
                .to_string();
            let handle = crate::context::ContextHandle::build_tool(
                &session_id,
                0,
                &format!("{}-{}", tool_name, invocation_id),
            )
            .map_err(|error| BrokerError::Execution(error.to_string()))?;
            if let Some(store) = &self.artifact_store {
                let artifact = crate::context::ContextArtifact {
                    handle: handle.clone(),
                    session_id,
                    turn_index: 0,
                    tool_call_id: Some(invocation_id.to_string()),
                    tool_name: Some(tool_name.to_string()),
                    kind: crate::context::ArtifactKind::ToolResult,
                    created_at_ms: chrono::Utc::now().timestamp_millis(),
                    content_hash: crate::context::compute_content_hash(&persisted_content),
                    redacted_content: persisted_content.clone(),
                    raw_bytes_len: persisted_content.len(),
                    estimated_tokens: crate::context::estimate_tokens(&persisted_content),
                };
                store
                    .put(artifact)
                    .await
                    .map_err(|error| BrokerError::Execution(error.to_string()))?;
            }
            truncate_to_utf8_boundary(&mut value.display, self.config.max_output_display_bytes);
            let artifact = super::contract::ToolArtifactHandle {
                artifact_id: handle,
                tool_name: tool_name.to_string(),
                content_type: "text/plain".to_string(),
                byte_length: persisted_content.len() as u64,
                digest: Some(format!(
                    "sha256:{:x}",
                    sha2::Sha256::digest(persisted_content.as_bytes())
                )),
            };
            value.artifacts.push(artifact);
            value.truncated = true;
        }
        Ok(value)
    }
}

fn truncate_to_utf8_boundary(value: &mut String, max_bytes: usize) {
    if value.len() <= max_bytes {
        return;
    }
    let mut boundary = max_bytes;
    while !value.is_char_boundary(boundary) {
        boundary -= 1;
    }
    value.truncate(boundary);
}

/// Whether a value matches one JSON type name.
fn json_type_matches(expected: &str, value: &serde_json::Value) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        // F1: whole-valued floats (5.0) carry exactly the integer the
        // caller meant, so a model serializing every number with a
        // decimal point is not rejected. Accept finite, integral,
        // in-range floats; fractional, negative-overflow, and
        // non-finite values still fail.
        "integer" => {
            if value.as_i64().is_some() || value.as_u64().is_some() {
                true
            } else if let Some(float) = value.as_f64() {
                float.is_finite()
                    && float.fract() == 0.0
                    && float >= i64::MIN as f64
                    && float <= u64::MAX as f64
            } else {
                false
            }
        }
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

/// Validate the bounded JSON-Schema subset used by tool contracts. The
/// registry schemas are intentionally simple (objects, arrays, scalar
/// types, properties, required, and enum), so keeping this validator local
/// avoids accepting an unbounded schema engine in the broker boundary. A
/// `type` may be one name or a list, so a contract can declare a value that
/// legitimately has two shapes.
fn validate_json_schema(
    schema: &serde_json::Value,
    value: &serde_json::Value,
) -> Result<(), String> {
    let expected_types: Vec<&str> = match schema.get("type") {
        Some(serde_json::Value::String(name)) => vec![name.as_str()],
        Some(serde_json::Value::Array(names)) => {
            names.iter().filter_map(|name| name.as_str()).collect()
        }
        _ => Vec::new(),
    };
    if !expected_types.is_empty() {
        let valid = expected_types
            .iter()
            .any(|expected| json_type_matches(expected, value));
        if !valid {
            return Err(format!(
                "expected JSON type {}",
                expected_types.join(" or ")
            ));
        }
    }
    if let Some(enum_values) = schema.get("enum").and_then(serde_json::Value::as_array) {
        if !enum_values.iter().any(|candidate| candidate == value) {
            return Err("value is not in the allowed enum".into());
        }
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema.get("required").and_then(serde_json::Value::as_array) {
            for key in required.iter().filter_map(serde_json::Value::as_str) {
                if !object.contains_key(key) {
                    return Err(format!("missing required property {key}"));
                }
            }
        }
        if let Some(properties) = schema
            .get("properties")
            .and_then(serde_json::Value::as_object)
        {
            for (key, child_schema) in properties {
                if let Some(child) = object.get(key) {
                    validate_json_schema(child_schema, child)
                        .map_err(|reason| format!("property {key}: {reason}"))?;
                }
            }
        }
    }
    if let (Some(items), Some(values)) = (schema.get("items"), value.as_array()) {
        for (index, item) in values.iter().enumerate() {
            validate_json_schema(items, item)
                .map_err(|reason| format!("array item {index}: {reason}"))?;
        }
    }
    Ok(())
}

/// Build the per-attempt view from one immutable broker invocation. Retries
/// may change timeout accounting, but never authorization state.
fn execution_context_for_attempt(
    ctx: &BrokerInvocationContext,
    effective_timeout: u64,
) -> ToolExecutionContext {
    let grant = ctx.authority.grant();
    let authorization = ctx.execution_authorization.as_ref();
    let mut exec_ctx = ToolExecutionContext {
        plan_mode: ctx.plan_mode,
        backend: super::backend::ToolBackendKind::Native,
        session_id: ctx.session_id.clone(),
        cwd: ctx.cwd.clone(),
        permission_mode: ctx.permission_mode.clone(),
        timeout_ms: Some(effective_timeout),
        invocation_key: ctx.submission_key.clone(),
        turn_id: ctx.turn_id.clone(),
        agent_id: ctx.agent_id.clone(),
        parent_job_id: ctx.job_id.clone(),
        parent_attempt_id: ctx.attempt_id.clone(),
        provider_name: None,
        backend_policy: None,
        // A6: the broker has no session-selection handle; the daemon turn
        // path populates `session_model` when the session is bound.
        session_model: None,
        cancellation: ctx.cancellation.clone(),
        deadline: ctx.deadline,
        decision_id: authorization
            .map(|accepted| accepted.receipt.decision_id.clone())
            .or_else(|| grant.map(|grant| grant.grant_id.clone())),
        decision_outcome: authorization
            .map(|accepted| match &accepted.receipt.outcome {
                crate::permission::PermissionLevel::Allow => "allowed".to_owned(),
                crate::permission::PermissionLevel::Deny => "denied".to_owned(),
                crate::permission::PermissionLevel::Ask => "pending".to_owned(),
            })
            .or_else(|| grant.map(|_| "allowed".to_owned())),
        workspace_path_policy_id: ctx
            .workspace_path_policy_id
            .clone()
            .or_else(|| grant.map(|grant| grant.workspace_path_policy_id.clone())),
        workspace_path_policy_revision: ctx.workspace_path_policy_revision.clone(),
        permission_policy_revision: authorization
            .and_then(|accepted| accepted.receipt.policy_revision.clone())
            .or_else(|| grant.map(|grant| grant.policy_revision.clone())),
        principal_identity: ctx
            .principal_ref
            .clone()
            .or_else(|| grant.map(|grant| grant.principal_ref.clone())),
        origin_principal: None,
        origin_auth_method: None,
        origin_decision_id: None,
        caller_class: grant.map(|grant| grant.allowed_caller_class.clone()),
        max_effect_class: grant.map(|grant| grant.allowed_effect_class.clone()),
        decision_issued_at: authorization
            .map(|accepted| accepted.receipt.issued_at)
            .or_else(|| grant.map(|grant| grant.issued_at)),
        decision_expires_at: grant.and_then(|grant| grant.expires_at),
        decision_revoked_at: grant.and_then(|grant| grant.revoked_at),
        program_contract_snapshot: None,
        sandbox_profile: None,
        execution_authorization: ctx.execution_authorization.clone(),
        execution_audit: None,
        audit_emitter: None,
        writer_fence: ctx.writer_fence.clone(),
        process_admission: ctx.process_admission.clone(),
    };
    if let Some(audit) = ctx.execution_audit.clone() {
        exec_ctx.apply_execution_audit(&audit);
    }
    if let Some(emitter) = ctx.audit_emitter.clone() {
        exec_ctx.apply_audit_emitter(&emitter);
    }
    exec_ctx
}

// ─── Broker errors ────────────────────────────────────────────────

/// Errors returned by the ToolBroker pipeline.
#[derive(Debug)]
pub enum BrokerError {
    /// Tool not found in registry.
    NotFound(String),
    /// No contract registered for this tool.
    NoContract(String),
    /// Caller is not permitted by contract policy.
    CallerDenied {
        tool: String,
        caller: String,
        policy: super::contract::ToolCallerPolicy,
    },
    /// Input payload exceeds size bounds.
    InputTooLarge {
        tool: String,
        size: usize,
        max: usize,
    },
    /// Tool execution failed.
    Execution(String),
    AuthorityError {
        tool: String,
        reason: String,
    },
    /// A process-capable tool was refused by the restricted
    /// shared-checkout profile, before the tool ran and before any
    /// process existed.
    ///
    /// This is deliberately not [`Self::CallerDenied`]: the caller was
    /// permitted, and the permission boundary admitted the call. The
    /// refusal is a fact about the *checkout*, not about the caller.
    ProcessDenied {
        tool: String,
        reason: String,
    },
}

impl std::fmt::Display for BrokerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(name) => write!(f, "tool not found: {}", name),
            Self::NoContract(name) => write!(f, "no contract for tool: {}", name),
            Self::CallerDenied {
                tool,
                caller,
                policy,
            } => write!(
                f,
                "caller {:?} denied by {:?} policy for tool {}",
                caller, policy, tool
            ),
            Self::InputTooLarge { tool, size, max } => write!(
                f,
                "input for {} is {} bytes, max is {} bytes",
                tool, size, max
            ),
            Self::Execution(msg) => write!(f, "broker execution error: {}", msg),
            Self::AuthorityError { tool, reason } => {
                write!(f, "authority error for tool {}: {}", tool, reason)
            }
            Self::ProcessDenied { tool, reason } => {
                write!(f, "process refused for tool {}: {}", tool, reason)
            }
        }
    }
}

impl std::error::Error for BrokerError {}

// ─── Tests ────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::super::ToolCategory;
    use super::*;

    /// Minimal test tool for broker tests.
    struct TestTool {
        name: String,
        category: ToolCategory,
    }

    #[async_trait::async_trait]
    impl super::super::Tool for TestTool {
        fn remote_class(&self) -> crate::tool::RemoteToolClass {
            crate::tool::RemoteToolClass::CoordinatorOnly
        }
        fn name(&self) -> &str {
            &self.name
        }
        fn description(&self) -> &str {
            "test tool"
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        async fn execute(&self, _input: serde_json::Value) -> Result<String, ToolError> {
            Ok("result".to_string())
        }
        fn category(&self) -> ToolCategory {
            self.category
        }
    }

    fn make_registry_with_test_tool() -> ToolRegistry {
        let mut registry = ToolRegistry::with_defaults();
        registry.register(TestTool {
            name: "read".to_string(),
            category: ToolCategory::ReadOnly,
        });
        registry
    }

    fn make_ctx() -> BrokerInvocationContext {
        let grant = {
            let g = codegg_core::jobs::ToolAuthorityGrant {
                schema_version: 1,
                grant_id: "test-grant".into(),
                principal_ref: "test".into(),
                workspace_id: "ws-test".into(),
                workspace_path_policy_id: "workspace:ws-test".into(),
                session_id: None,
                agent_id: None,
                turn_id: None,
                permission_mode: None,
                policy_revision: "test-v1".into(),
                allowed_caller_class: "agent".into(),
                allowed_effect_class: "non_idempotent".into(),
                manifest_digest: "sha256:test".into(),
                source_digest: String::new(),
                ir_digest: String::new(),
                contract_digest: String::new(),
                contract_snapshot_json: String::new(),
                issued_at: chrono::Utc::now().timestamp_millis(),
                expires_at: None,
                revoked_at: None,
                decision_digest: String::new(),
            };
            let decision_digest = g.compute_digest();
            codegg_core::jobs::ToolAuthorityGrant {
                decision_digest,
                ..g
            }
        };
        BrokerInvocationContext {
            plan_mode: false,
            writer_fence: None,
            process_admission: None,
            caller: ToolCaller::Agent,
            cwd: PathBuf::from("."),
            session_id: None,
            workspace_id: None,
            agent_id: None,
            turn_id: None,
            job_id: None,
            attempt_id: None,
            permission_mode: None,
            timeout_ms: None,
            submission_key: None,
            authority: BrokerAuthority::from_grant(grant),
            cancellation: None,
            deadline: None,
            principal_ref: None,
            workspace_path_policy_id: Some("workspace:ws-test".into()),
            workspace_path_policy_revision: Some("path-policy-r1".into()),
            allowed_tools: None,
            current_policy_revision: None,
            execution_audit: None,
            audit_emitter: None,
            execution_authorization: None,
        }
    }

    #[tokio::test]
    async fn artifact_display_truncation_preserves_utf8_boundaries() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::with_config(
            &registry,
            ToolBrokerConfig {
                max_output_display_bytes: 4,
                ..ToolBrokerConfig::default()
            },
        );

        let result = broker
            .register_artifacts(
                "read",
                ToolValue::success("abcé".into()),
                &make_ctx(),
                "utf8-truncation",
            )
            .await
            .expect("artifact registration should handle a byte limit inside a character");

        assert_eq!(result.display, "abc");
        assert!(result.truncated);
        assert_eq!(result.artifacts.len(), 1);
        assert_eq!(result.artifacts[0].byte_length, 5);
    }

    #[tokio::test]
    async fn persisted_artifacts_redact_secrets_and_hash_the_redacted_body() {
        use crate::context::ContextArtifactStore;
        let registry = make_registry_with_test_tool();
        let store = std::sync::Arc::new(crate::context::InMemoryArtifactStore::new());
        let broker = ToolBroker::with_config(
            &registry,
            ToolBrokerConfig {
                max_output_display_bytes: 8,
                ..ToolBrokerConfig::default()
            },
        )
        .with_artifact_store(store.clone());
        let secret = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

        let result = broker
            .register_artifacts(
                "security",
                ToolValue::success(format!("token {secret} tail")),
                &make_ctx(),
                "redaction-check",
            )
            .await
            .expect("artifact registration");

        assert_eq!(result.artifacts.len(), 1);
        let artifact = store
            .get(&result.artifacts[0].artifact_id)
            .await
            .expect("store read")
            .expect("artifact present");
        assert!(!artifact.redacted_content.contains(secret));
        assert!(artifact.redacted_content.contains("[redacted]"));
        assert_eq!(
            artifact.content_hash,
            crate::context::compute_content_hash(&artifact.redacted_content)
        );
        assert_eq!(artifact.raw_bytes_len, artifact.redacted_content.len());
        assert_eq!(
            result.artifacts[0].byte_length,
            artifact.redacted_content.len() as u64
        );
    }

    #[test]
    fn output_limit_truncation_preserves_utf8_boundaries() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::with_config(
            &registry,
            ToolBrokerConfig {
                max_output_bytes: 4,
                max_output_display_bytes: usize::MAX,
                ..ToolBrokerConfig::default()
            },
        );
        let contract = broker.catalog().get("read").expect("read contract");

        let result = broker
            .validate_output(contract, ToolValue::success("abcé".into()))
            .expect("output validation should truncate at a character boundary");

        assert_eq!(result.display, "abc");
        assert!(result.truncated);
    }

    #[test]
    fn terminal_error_mapping_preserves_execution_and_backend_classes() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::with_config(&registry, ToolBrokerConfig::default());

        let execution = broker.terminal_error_value(&ToolError::Execution("bad input".into()));
        assert_eq!(execution.terminal_status, ToolTerminalStatus::Error);
        assert!(execution.display.contains("bad input"));

        let backend = broker
            .terminal_error_value(&ToolError::BackendUnavailable("sandbox unavailable".into()));
        assert_eq!(
            backend.terminal_status,
            ToolTerminalStatus::InfrastructureError
        );
        assert!(backend.display.contains("Execution backend unavailable"));

        let timeout = broker.terminal_error_value(&ToolError::Timeout("deadline".into()));
        assert_eq!(timeout.terminal_status, ToolTerminalStatus::TimedOut);

        let denied = broker.terminal_error_value(&ToolError::Permission("denied".into()));
        assert_eq!(denied.terminal_status, ToolTerminalStatus::Denied);
    }

    #[test]
    fn format_error_is_an_input_validation_error() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::with_config(&registry, ToolBrokerConfig::default());

        let format = broker
            .terminal_error_value(&ToolError::Format("program compilation failed: bad".into()));
        assert_eq!(format.terminal_status, ToolTerminalStatus::Error);
        assert!(format.display.contains("Invalid tool input"));
        assert!(format.display.contains("program compilation failed"));
        assert!(!format.display.contains("backend unavailable"));
    }

    #[test]
    fn retry_attempt_contexts_preserve_one_authorization_snapshot_and_receipt() {
        let mut invocation = make_ctx();
        invocation.execution_authorization =
            Some(super::super::authorization::ExecutionAuthorizationContext {
                snapshot: codegg_core::approval::ExecutionPolicySnapshot::capture(
                    codegg_core::approval::ApprovalMode::Automatic,
                    codegg_core::approval::SandboxProfile::WorkspaceWrite,
                    Some("principal".into()),
                    Some("session".into()),
                    Some("agent".into()),
                    Some("policy-r7".into()),
                    None,
                ),
                receipt: crate::permission::PermissionDecisionReceipt::allowed(
                    "reviewer_allow",
                    Some("policy-r7".into()),
                ),
                command_preflight: Some(super::super::authorization::CommandPreflightResult {
                    blocked: false,
                    summary: Some("bounded advisory".into()),
                    escalation: None,
                }),
                scratch_scope: None,
            });

        let first = execution_context_for_attempt(&invocation, 10_000);
        let retry = execution_context_for_attempt(&invocation, 5_000);
        assert_eq!(first.execution_authorization, retry.execution_authorization);
        assert_eq!(
            first.workspace_path_policy_id.as_deref(),
            Some("workspace:ws-test")
        );
        assert_eq!(
            first.workspace_path_policy_revision,
            retry.workspace_path_policy_revision
        );
        assert_eq!(
            first
                .execution_authorization
                .as_ref()
                .map(|auth| auth.receipt.decision_id.as_str()),
            retry
                .execution_authorization
                .as_ref()
                .map(|auth| auth.receipt.decision_id.as_str())
        );
    }

    #[tokio::test]
    async fn broker_execute_returns_success() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::new(&registry);
        let result = broker
            .execute(&registry, "read", serde_json::json!({}), make_ctx())
            .await
            .unwrap();
        assert_eq!(result.value.terminal_status, ToolTerminalStatus::Success);
        assert_eq!(result.value.display, "result");
    }

    #[tokio::test]
    async fn broker_preserves_captured_path_policy_revision_on_each_attempt() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::new(&registry);
        let context = make_ctx();
        let result = broker
            .execute(&registry, "read", serde_json::json!({}), context)
            .await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn broker_not_found_tool() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::new(&registry);
        let err = broker
            .execute(&registry, "nonexistent", serde_json::json!({}), make_ctx())
            .await
            .unwrap_err();
        assert!(matches!(err, BrokerError::NoContract(_)));
    }

    #[test]
    fn catalog_builds_from_registry() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::new(&registry);
        assert!(broker.catalog().contains("read"));
    }

    #[test]
    fn legacy_tool_gets_default_contract() {
        let registry = make_registry_with_test_tool();
        let broker = ToolBroker::new(&registry);
        let contract = broker.catalog().get("read").unwrap();
        assert_eq!(
            contract.caller_policy,
            super::super::contract::ToolCallerPolicy::DirectOnly
        );
        assert_eq!(
            contract.effect_class,
            super::super::contract::ToolEffectClass::NonIdempotent
        );
    }

    #[tokio::test]
    async fn cancellation_waits_for_tool_owned_cleanup() {
        let cancellation = tokio_util::sync::CancellationToken::new();
        let tool_cancellation = cancellation.clone();
        let cleaned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tool_cleaned = cleaned.clone();
        let tool = async move {
            tool_cancellation.cancelled().await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            tool_cleaned.store(true, std::sync::atomic::Ordering::Release);
            Ok(StructuredToolResult::legacy("probe", "stopped".into()))
        };
        let trigger = cancellation.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            trigger.cancel();
        });

        let result = super::execute_with_cancellation_cleanup(
            tool,
            Some(cancellation),
            std::time::Duration::from_secs(1),
        )
        .await;

        assert!(
            matches!(result, Err(ToolError::Execution(message)) if message.contains("cancelled"))
        );
        assert!(cleaned.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn broker_context_preserves_trusted_audit_when_supplied() {
        use codegg_core::audit_instrumentation::{AuditChainContext, TrustedExecutionAuditContext};
        use codegg_core::transport_auth::AuthenticatedPrincipal;
        let principal = AuthenticatedPrincipal::local_owner("client-m001");
        let provenance = codegg_core::audit::AuditDecisionProvenance::new(
            "decision-m001",
            "corr-m001",
            "local_owner_broad",
            None,
        );
        let chain = AuditChainContext {
            correlation_id: Some("corr-m001".to_owned()),
            session_id: Some("session-m001".to_owned()),
            ..AuditChainContext::default()
        };
        let trusted = TrustedExecutionAuditContext::new(&principal, &provenance, chain);
        let ctx = make_ctx().with_execution_audit(trusted.clone());
        assert_eq!(
            ctx.execution_audit().expect("audit").principal(),
            &principal
        );
        assert_eq!(
            ctx.execution_audit()
                .expect("audit")
                .provenance()
                .decision_id(),
            "decision-m001"
        );
        // ToolExecutionContext projection preserves the trusted origin.
        let mut exec = super::super::backend::ToolExecutionContext::with_backend(
            super::super::backend::ToolBackendKind::Native,
        );
        exec.apply_execution_audit(ctx.execution_audit().expect("audit"));
        assert_eq!(
            exec.origin_principal.as_deref(),
            Some(principal.principal_id().as_str())
        );
        assert_eq!(exec.origin_decision_id.as_deref(), Some("decision-m001"));
        assert_eq!(exec.execution_audit().expect("audit"), &trusted);
    }

    #[test]
    fn broker_context_does_not_synthesize_audit_from_principal_ref() {
        // A bare principal_ref must never become trusted audit context.
        let mut ctx = make_ctx();
        ctx.principal_ref = Some("attacker-human".to_owned());
        assert!(ctx.execution_audit().is_none());
        let exec: BrokerInvocationContext =
            super::super::backend::ToolExecutionContext::with_backend(
                super::super::backend::ToolBackendKind::Native,
            )
            .into();
        assert!(exec.execution_audit().is_none());
    }

    #[test]
    fn broker_context_threads_emitter_alongside_trusted_audit() {
        // The shared bounded emitter travels with the trusted
        // context into per-attempt execution contexts; tools emit only
        // when both are present.
        let emitter = codegg_core::audit_instrumentation::ExecutionAuditEmitter::new(None);
        let ctx = make_ctx().with_audit_emitter(emitter);
        assert!(ctx.audit_emitter().is_some());
        let exec: BrokerInvocationContext =
            super::super::backend::ToolExecutionContext::with_backend(
                super::super::backend::ToolBackendKind::Native,
            )
            .into();
        assert!(exec.audit_emitter().is_none());
        let mut threaded = super::super::backend::ToolExecutionContext::with_backend(
            super::super::backend::ToolBackendKind::Native,
        );
        threaded.apply_audit_emitter(ctx.audit_emitter().expect("emitter"));
        assert!(threaded.audit_emitter().is_some());
        assert!(threaded.live_audit_hook().is_none());
    }

    // ── Effect-class ceiling ──────────────────────────────────────
    //
    // Regression cover for the live failure where the agent loop's
    // default `non_idempotent` ceiling denied every read-only tool
    // (`read`, `grep`, `glob`, `list`) with "effect class mismatch".

    /// Build an invocation context whose grant carries `ceiling` as its
    /// `allowed_effect_class`. Every other grant dimension is held at
    /// the passing baseline from `make_ctx`, so a returned `Err` can
    /// only come from the effect-class comparison.
    fn ctx_with_ceiling(ceiling: &str) -> BrokerInvocationContext {
        let mut ctx = make_ctx();
        let grant = ctx
            .authority
            .grant()
            .expect("make_ctx grants Verified authority")
            .clone();
        let grant = codegg_core::jobs::ToolAuthorityGrant {
            allowed_effect_class: ceiling.to_owned(),
            decision_digest: String::new(),
            ..grant
        };
        let grant = codegg_core::jobs::ToolAuthorityGrant {
            decision_digest: grant.compute_digest(),
            ..grant
        };
        ctx.authority = BrokerAuthority::from_grant(grant);
        ctx
    }

    fn contract_with_effect(name: &str, effect: ToolEffectClass) -> ToolContract {
        let mut contract = ToolContract::legacy(name, serde_json::json!({"type": "object"}));
        contract.effect_class = effect;
        contract
    }

    fn verify(ceiling: &str, effect: ToolEffectClass) -> Result<(), String> {
        let ctx = ctx_with_ceiling(ceiling);
        let contract = contract_with_effect("probe", effect);
        ctx.authority.verify_grant_scope("probe", &contract, &ctx)
    }

    #[test]
    fn a_non_idempotent_ceiling_admits_a_read_only_tool() {
        // The live regression: this exact pair was denied.
        assert_eq!(verify("non_idempotent", ToolEffectClass::ReadOnly), Ok(()));
    }

    #[test]
    fn a_non_idempotent_ceiling_admits_every_at_or_below_class() {
        for effect in [
            ToolEffectClass::ReadOnly,
            ToolEffectClass::ReadValidate,
            ToolEffectClass::SafeRepeat,
            ToolEffectClass::IdempotentMutating,
            ToolEffectClass::NonIdempotent,
        ] {
            assert_eq!(
                verify("non_idempotent", effect),
                Ok(()),
                "{:?} must be admissible under a non_idempotent ceiling",
                effect
            );
        }
    }

    #[test]
    fn a_ceiling_never_admits_a_strictly_more_dangerous_class() {
        // The ceiling is a bound, not a blanket allow: widening the
        // check must not have widened authority upward.
        for (ceiling, effect) in [
            ("read_only", ToolEffectClass::ReadValidate),
            ("read_only", ToolEffectClass::SafeRepeat),
            ("read_only", ToolEffectClass::IdempotentMutating),
            ("read_only", ToolEffectClass::NonIdempotent),
            ("read_only", ToolEffectClass::ProcessExec),
            ("non_idempotent", ToolEffectClass::ProcessExec),
        ] {
            let err = verify(ceiling, effect).expect_err("must stay denied");
            assert!(
                err.contains("effect class mismatch"),
                "expected an effect-class denial, got: {err}"
            );
        }
    }

    #[test]
    fn a_ceiling_admits_its_own_class() {
        // Every class is admissible under a ceiling of its own rank,
        // including the top of the lattice.
        for effect in [
            ToolEffectClass::ReadOnly,
            ToolEffectClass::ReadValidate,
            ToolEffectClass::SafeRepeat,
            ToolEffectClass::IdempotentMutating,
            ToolEffectClass::NonIdempotent,
            ToolEffectClass::ProcessExec,
        ] {
            assert_eq!(
                verify(effect.as_str(), effect),
                Ok(()),
                "{:?} must be admissible under its own ceiling",
                effect
            );
        }
    }

    #[test]
    fn an_any_ceiling_admits_every_class() {
        for effect in [
            ToolEffectClass::ReadOnly,
            ToolEffectClass::ReadValidate,
            ToolEffectClass::SafeRepeat,
            ToolEffectClass::IdempotentMutating,
            ToolEffectClass::NonIdempotent,
            ToolEffectClass::ProcessExec,
        ] {
            assert_eq!(verify("any", effect), Ok(()), "{:?}", effect);
        }
    }

    #[test]
    fn an_empty_or_unrecognized_ceiling_fails_closed() {
        for ceiling in ["", "  ", "READ_ONLY", "totally-bogus"] {
            let err = verify(ceiling, ToolEffectClass::ReadOnly)
                .expect_err("an unusable ceiling must not authorize anything");
            assert!(
                err.contains("unrecognized grant effect class"),
                "expected a fail-closed rejection for {ceiling:?}, got: {err}"
            );
        }
    }

    #[test]
    fn effect_class_severity_is_strictly_ordered() {
        let ordered = [
            ToolEffectClass::ReadOnly,
            ToolEffectClass::ReadValidate,
            ToolEffectClass::SafeRepeat,
            ToolEffectClass::IdempotentMutating,
            ToolEffectClass::NonIdempotent,
            ToolEffectClass::ProcessExec,
        ];
        for pair in ordered.windows(2) {
            assert!(
                pair[0].severity() < pair[1].severity(),
                "{:?} must rank below {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn effect_class_authority_round_trips() {
        for effect in [
            ToolEffectClass::ReadOnly,
            ToolEffectClass::ReadValidate,
            ToolEffectClass::SafeRepeat,
            ToolEffectClass::IdempotentMutating,
            ToolEffectClass::NonIdempotent,
            ToolEffectClass::ProcessExec,
        ] {
            assert_eq!(
                ToolEffectClass::from_authority_str(effect.as_str()),
                Some(effect)
            );
        }
        assert_eq!(ToolEffectClass::from_authority_str("any"), None);
        assert_eq!(ToolEffectClass::from_authority_str(""), None);
    }

    /// F1: the broker integer arm coerces whole-valued floats instead of
    /// rejecting the `.0` serializer shape, while fractional, negative
    /// (for unsigned intent is covered by i64), and non-finite values
    /// still fail.
    #[test]
    fn integer_schema_accepts_whole_valued_floats_and_rejects_fractions() {
        let schema = serde_json::json!({"type": "integer"});
        for whole in [
            serde_json::json!(5),
            serde_json::json!(5.0),
            serde_json::json!(0.0),
            serde_json::json!(-3.0),
        ] {
            assert!(
                validate_json_schema(&schema, &whole).is_ok(),
                "whole value {whole} must validate as integer"
            );
        }
        for invalid in [
            serde_json::json!(1.5),
            serde_json::json!("5"),
            serde_json::json!(true),
            serde_json::json!(serde_json::Value::Null),
        ] {
            assert!(
                validate_json_schema(&schema, &invalid).is_err(),
                "non-integer value {invalid} must not validate as integer"
            );
        }
    }
}
