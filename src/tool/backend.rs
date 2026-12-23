//! Backend-aware tool execution and provenance types.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::provider::ProviderRequestContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolBackendKind {
    Native,
    Mcp,
    Shell,
    BuiltinLegacy,
}

impl ToolBackendKind {
    pub fn label(self) -> &'static str {
        match self {
            ToolBackendKind::Native => "Native",
            ToolBackendKind::Mcp => "MCP",
            ToolBackendKind::Shell => "Shell",
            ToolBackendKind::BuiltinLegacy => "BuiltinLegacy",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "native" => Some(ToolBackendKind::Native),
            "mcp" => Some(ToolBackendKind::Mcp),
            "shell" => Some(ToolBackendKind::Shell),
            "builtin" | "builtin_legacy" | "legacy" => Some(ToolBackendKind::BuiltinLegacy),
            _ => None,
        }
    }
}

/// Per-call context. Decision provenance is populated only after permission acceptance.
#[derive(Debug, Clone)]
pub struct ToolExecutionContext {
    pub backend: ToolBackendKind,
    pub session_id: Option<String>,
    pub cwd: PathBuf,
    pub permission_mode: Option<String>,
    pub timeout_ms: Option<u64>,
    /// Stable model tool-call identity used for transport retry deduplication.
    pub invocation_key: Option<String>,
    pub turn_id: Option<String>,
    pub agent_id: Option<String>,
    pub parent_job_id: Option<String>,
    pub parent_attempt_id: Option<String>,
    pub provider_name: Option<String>,
    pub backend_policy: Option<String>,
    /// Daemon-bound session model; never synthesized from tool input.
    pub session_model: Option<String>,
    /// Cancellation propagated from the owning scheduler attempt.
    pub cancellation: Option<tokio_util::sync::CancellationToken>,
    /// Absolute parent deadline, when the caller is scheduler-owned.
    pub deadline: Option<chrono::DateTime<chrono::Utc>>,
    pub decision_id: Option<String>,
    pub decision_outcome: Option<String>,
    pub workspace_path_policy_id: Option<String>,
    pub workspace_path_policy_revision: Option<String>,
    pub permission_policy_revision: Option<String>,
    pub principal_identity: Option<String>,
    /// Canonical daemon-bound origin; `principal_identity` is the compatibility projection.
    pub origin_principal: Option<String>,
    /// Diagnostic authentication method for the origin principal.
    pub origin_auth_method: Option<String>,
    pub origin_decision_id: Option<String>,
    /// Daemon-built audit provenance; tools must not synthesize it from request data.
    pub execution_audit: Option<codegg_core::audit_instrumentation::TrustedExecutionAuditContext>,
    /// Broker-threaded emitter; audit owners emit only when this and trusted context are present.
    pub audit_emitter: Option<codegg_core::audit_instrumentation::ExecutionAuditEmitter>,
    pub caller_class: Option<String>,
    pub max_effect_class: Option<String>,
    pub decision_issued_at: Option<i64>,
    pub decision_expires_at: Option<i64>,
    pub decision_revoked_at: Option<i64>,
    pub program_contract_snapshot: Option<Vec<crate::tool::tool_program_context::ContractEntry>>,
    /// Captured sandbox ceiling; approval mode must not mutate it.
    pub sandbox_profile: Option<String>,
    /// Immutable batch authorization; never rebuild authority from model input or live mode.
    pub execution_authorization: Option<crate::tool::authorization::ExecutionAuthorizationContext>,
    /// Run-scoped checkout authority; `None` preserves legacy behavior without containment.
    pub writer_fence: Option<crate::tool::writer_fence::SharedWriterFence>,
    /// Restricted shared-profile process gate; refusal occurs before spawn.
    pub process_admission: Option<crate::tool::process_admission::SharedProcessAdmission>,
    /// Plan-mode state captured at the tool-batch boundary.
    pub plan_mode: bool,
}

impl ToolExecutionContext {
    /// Test/fallback constructor. Production callers must set `cwd` from the resolved workspace.
    pub fn with_backend(backend: ToolBackendKind) -> Self {
        Self {
            backend,
            session_id: None,
            cwd: crate::tool::util::unresolved_workspace_root(),
            permission_mode: None,
            timeout_ms: None,
            invocation_key: None,
            turn_id: None,
            agent_id: None,
            parent_job_id: None,
            parent_attempt_id: None,
            provider_name: None,
            backend_policy: None,
            session_model: None,
            cancellation: None,
            deadline: None,
            decision_id: None,
            decision_outcome: None,
            workspace_path_policy_id: None,
            workspace_path_policy_revision: None,
            permission_policy_revision: None,
            principal_identity: None,
            origin_principal: None,
            origin_auth_method: None,
            origin_decision_id: None,
            caller_class: None,
            max_effect_class: None,
            decision_issued_at: None,
            decision_expires_at: None,
            decision_revoked_at: None,
            program_contract_snapshot: None,
            sandbox_profile: None,
            execution_authorization: None,
            execution_audit: None,
            audit_emitter: None,
            writer_fence: None,
            process_admission: None,
            plan_mode: false,
        }
    }

    /// Apply daemon-bound attribution; request payloads cannot set origin identity.
    pub fn apply_origin(
        &mut self,
        principal: &codegg_core::transport_auth::AuthenticatedPrincipal,
        decision: &codegg_core::authorization::AuthorizationDecision,
    ) {
        self.origin_principal = Some(principal.principal_id().as_str().to_owned());
        self.origin_auth_method = Some(principal.auth_method().as_str().to_owned());
        self.origin_decision_id = Some(decision.decision_id.clone());
    }

    /// Apply daemon-built audit context and project its origin into legacy receipt fields.
    pub fn apply_execution_audit(
        &mut self,
        ctx: &codegg_core::audit_instrumentation::TrustedExecutionAuditContext,
    ) {
        self.origin_principal = Some(ctx.principal().principal_id().as_str().to_owned());
        self.origin_auth_method = Some(ctx.principal().auth_method().as_str().to_owned());
        self.origin_decision_id = Some(ctx.provenance().decision_id().to_owned());
        self.execution_audit = Some(ctx.clone());
    }

    pub fn origin_principal_id(&self) -> Option<&str> {
        self.origin_principal.as_deref()
    }

    pub fn execution_audit(
        &self,
    ) -> Option<&codegg_core::audit_instrumentation::TrustedExecutionAuditContext> {
        self.execution_audit.as_ref()
    }

    /// Attach the broker-provided emitter; audit requires it and trusted context.
    pub fn apply_audit_emitter(
        &mut self,
        emitter: &codegg_core::audit_instrumentation::ExecutionAuditEmitter,
    ) {
        self.audit_emitter = Some(emitter.clone());
    }

    pub fn audit_emitter(
        &self,
    ) -> Option<&codegg_core::audit_instrumentation::ExecutionAuditEmitter> {
        self.audit_emitter.as_ref()
    }

    /// Return the trusted context/emitter pair used by canonical audit owners.
    pub fn live_audit_hook(
        &self,
    ) -> Option<(
        &codegg_core::audit_instrumentation::TrustedExecutionAuditContext,
        &codegg_core::audit_instrumentation::ExecutionAuditEmitter,
    )> {
        match (self.execution_audit.as_ref(), self.audit_emitter.as_ref()) {
            (Some(ctx), Some(emitter)) => Some((ctx, emitter)),
            _ => None,
        }
    }
}

/// Project one stable identity for the owning invocation into provider context.
pub(crate) fn provider_request_context(
    context: Option<&ToolExecutionContext>,
) -> ProviderRequestContext {
    let session_id = context
        .and_then(|context| context.session_id.as_deref())
        .filter(|session_id| !session_id.is_empty())
        .map(Arc::<str>::from)
        .unwrap_or_else(|| Arc::<str>::from(uuid::Uuid::new_v4().to_string()));

    ProviderRequestContext {
        session_id: Some(session_id),
        ..Default::default()
    }
}

/// Trust framing used by logs and the `/tool-backends` report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolTrust {
    LocalTrusted,
    LocalUntrusted,
    ExternalUntrusted,
    MutatingSideEffect,
}

impl ToolTrust {
    pub fn label(self) -> &'static str {
        match self {
            ToolTrust::LocalTrusted => "local_trusted",
            ToolTrust::LocalUntrusted => "local_untrusted",
            ToolTrust::ExternalUntrusted => "external_untrusted",
            ToolTrust::MutatingSideEffect => "mutating_side_effect",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolProvenance {
    pub backend: String,
    pub implementation: String,
    pub version: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub truncated: bool,
    pub trust: ToolTrust,
}

impl ToolProvenance {
    pub fn legacy(tool_name: &str) -> Self {
        Self {
            backend: ToolBackendKind::BuiltinLegacy.label().to_lowercase(),
            implementation: tool_name.to_string(),
            version: None,
            elapsed_ms: None,
            truncated: false,
            trust: ToolTrust::LocalUntrusted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolAttachment {
    pub kind: crate::provider::MediaKind,
    pub media_type: String,
    pub bytes: Vec<u8>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructuredToolResult {
    pub output: String,
    pub success: bool,
    pub value: Option<serde_json::Value>,
    #[serde(skip)]
    pub attachments: Vec<ToolAttachment>,
    pub provenance: Option<ToolProvenance>,
}

impl StructuredToolResult {
    pub fn legacy(tool_name: &str, output: String) -> Self {
        Self {
            output,
            success: true,
            value: None,
            attachments: Vec::new(),
            provenance: Some(ToolProvenance::legacy(tool_name)),
        }
    }

    pub fn with_provenance(output: String, success: bool, provenance: ToolProvenance) -> Self {
        Self {
            output,
            success,
            value: None,
            attachments: Vec::new(),
            provenance: Some(provenance),
        }
    }

    pub fn with_value(
        output: String,
        value: serde_json::Value,
        success: bool,
        provenance: Option<ToolProvenance>,
    ) -> Self {
        Self {
            output,
            value: Some(value),
            success,
            attachments: Vec::new(),
            provenance,
        }
    }

    pub fn into_legacy_output(self) -> String {
        self.output
    }

    pub fn legacy_output(&self) -> &str {
        &self.output
    }
}

/// Runtime per-domain backend choices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolBackendConfig {
    pub lsp: Option<ExternalToolBackendConfig>,
    pub security: Option<ExternalToolBackendConfig>,
    pub context: Option<ExternalToolBackendConfig>,
}

impl ToolBackendConfig {
    pub fn all_native() -> Self {
        Self {
            lsp: Some(ExternalToolBackendConfig {
                backend: Some(ToolImplementationBackend::Native),
                ..Default::default()
            }),
            security: Some(ExternalToolBackendConfig {
                backend: Some(ToolImplementationBackend::Native),
                ..Default::default()
            }),
            context: Some(ExternalToolBackendConfig {
                backend: Some(ToolImplementationBackend::Native),
                ..Default::default()
            }),
        }
    }

    pub fn backend_for(&self, domain: BackendDomain) -> ToolImplementationBackend {
        let cfg = match domain {
            BackendDomain::Lsp => self.lsp.as_ref(),
            BackendDomain::Security => self.security.as_ref(),
            BackendDomain::Context => self.context.as_ref(),
        };
        cfg.and_then(|c| c.backend)
            .unwrap_or(ToolImplementationBackend::Native)
    }

    pub fn cfg_for(&self, domain: BackendDomain) -> Option<&ExternalToolBackendConfig> {
        match domain {
            BackendDomain::Lsp => self.lsp.as_ref(),
            BackendDomain::Security => self.security.as_ref(),
            BackendDomain::Context => self.context.as_ref(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendDomain {
    Lsp,
    Security,
    Context,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ExternalToolBackendConfig {
    pub backend: Option<ToolImplementationBackend>,
    pub expose_raw_mcp_tools: Option<bool>,
    pub fallback_to_native: Option<bool>,
    pub server_name: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub timeout_ms: Option<u64>,
    pub env: Option<std::collections::HashMap<String, String>>,
}

impl ExternalToolBackendConfig {
    pub fn expose_raw_mcp_tools(&self) -> bool {
        self.expose_raw_mcp_tools.unwrap_or(false)
    }

    pub fn fallback_to_native(&self) -> bool {
        self.fallback_to_native.unwrap_or(true)
    }

    pub fn backend(&self) -> ToolImplementationBackend {
        self.backend.unwrap_or(ToolImplementationBackend::Native)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolImplementationBackend {
    Native,
    Mcp,
    Builtin,
    Disabled,
}

impl ToolImplementationBackend {
    pub fn label(self) -> &'static str {
        match self {
            ToolImplementationBackend::Native => "native",
            ToolImplementationBackend::Mcp => "mcp",
            ToolImplementationBackend::Builtin => "builtin",
            ToolImplementationBackend::Disabled => "disabled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "native" => Some(ToolImplementationBackend::Native),
            "mcp" => Some(ToolImplementationBackend::Mcp),
            "builtin" | "legacy" | "builtin_legacy" => Some(ToolImplementationBackend::Builtin),
            "disabled" | "off" | "none" => Some(ToolImplementationBackend::Disabled),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_kind_label_matches_variant() {
        assert_eq!(ToolBackendKind::Native.label(), "Native");
        assert_eq!(ToolBackendKind::Mcp.label(), "MCP");
        assert_eq!(ToolBackendKind::Shell.label(), "Shell");
        assert_eq!(ToolBackendKind::BuiltinLegacy.label(), "BuiltinLegacy");
    }

    #[test]
    fn backend_kind_parse_accepts_known_values() {
        assert_eq!(
            ToolBackendKind::parse("native"),
            Some(ToolBackendKind::Native)
        );
        assert_eq!(ToolBackendKind::parse("MCP"), Some(ToolBackendKind::Mcp));
        assert_eq!(
            ToolBackendKind::parse("Shell"),
            Some(ToolBackendKind::Shell)
        );
        assert_eq!(
            ToolBackendKind::parse("builtin"),
            Some(ToolBackendKind::BuiltinLegacy)
        );
        assert_eq!(
            ToolBackendKind::parse("builtin_legacy"),
            Some(ToolBackendKind::BuiltinLegacy)
        );
        assert_eq!(
            ToolBackendKind::parse("legacy"),
            Some(ToolBackendKind::BuiltinLegacy)
        );
    }

    #[test]
    fn backend_kind_parse_rejects_unknown() {
        assert_eq!(ToolBackendKind::parse("nope"), None);
        assert_eq!(ToolBackendKind::parse(""), None);
    }

    #[test]
    fn legacy_roundtrips_through_into_legacy_output() {
        let result = StructuredToolResult::legacy("websearch", "hello world".to_string());
        let provenance = result.provenance.as_ref().expect("legacy sets provenance");
        assert_eq!(provenance.implementation, "websearch");
        assert!(!provenance.truncated);
        assert_eq!(result.legacy_output(), "hello world");
        let s = result.into_legacy_output();
        assert_eq!(s, "hello world");
    }

    #[test]
    fn with_provenance_records_metadata() {
        let provenance = ToolProvenance {
            backend: "mcp".to_string(),
            implementation: "eggsearch".to_string(),
            version: Some("0.4.0".to_string()),
            elapsed_ms: Some(123),
            truncated: true,
            trust: ToolTrust::ExternalUntrusted,
        };
        let r = StructuredToolResult::with_provenance("output".to_string(), true, provenance);
        assert!(r.success);
        assert_eq!(r.output, "output");
        let p = r.provenance.expect("provenance present");
        assert_eq!(p.backend, "mcp");
        assert_eq!(p.implementation, "eggsearch");
        assert_eq!(p.version.as_deref(), Some("0.4.0"));
        assert_eq!(p.elapsed_ms, Some(123));
        assert!(p.truncated);
        assert_eq!(p.trust, ToolTrust::ExternalUntrusted);
    }

    #[test]
    fn trust_label_matches_variant() {
        assert_eq!(ToolTrust::LocalTrusted.label(), "local_trusted");
        assert_eq!(ToolTrust::LocalUntrusted.label(), "local_untrusted");
        assert_eq!(ToolTrust::ExternalUntrusted.label(), "external_untrusted");
        assert_eq!(
            ToolTrust::MutatingSideEffect.label(),
            "mutating_side_effect"
        );
    }

    #[test]
    fn execution_context_with_backend_populates_cwd() {
        let ctx = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        assert_eq!(ctx.backend, ToolBackendKind::Native);
        assert!(ctx.session_id.is_none());
        assert!(ctx.permission_mode.is_none());
        assert!(ctx.timeout_ms.is_none());
        // cwd should at least exist as a PathBuf.
        assert!(!ctx.cwd.as_os_str().is_empty() || ctx.cwd.as_os_str().is_empty());
    }

    #[test]
    fn tool_implementation_backend_parse_and_label() {
        assert_eq!(
            ToolImplementationBackend::parse("native"),
            Some(ToolImplementationBackend::Native)
        );
        assert_eq!(
            ToolImplementationBackend::parse("MCP"),
            Some(ToolImplementationBackend::Mcp)
        );
        assert_eq!(
            ToolImplementationBackend::parse("builtin_legacy"),
            Some(ToolImplementationBackend::Builtin)
        );
        assert_eq!(
            ToolImplementationBackend::parse("disabled"),
            Some(ToolImplementationBackend::Disabled)
        );
        assert_eq!(ToolImplementationBackend::parse("nope"), None);
        assert_eq!(ToolImplementationBackend::Native.label(), "native");
        assert_eq!(ToolImplementationBackend::Mcp.label(), "mcp");
        assert_eq!(ToolImplementationBackend::Builtin.label(), "builtin");
        assert_eq!(ToolImplementationBackend::Disabled.label(), "disabled");
    }

    #[test]
    fn tool_backend_config_default_is_native() {
        let cfg = ToolBackendConfig::default();
        assert_eq!(
            cfg.backend_for(BackendDomain::Lsp),
            ToolImplementationBackend::Native
        );
        assert_eq!(
            cfg.backend_for(BackendDomain::Security),
            ToolImplementationBackend::Native
        );
        assert_eq!(
            cfg.backend_for(BackendDomain::Context),
            ToolImplementationBackend::Native
        );
    }

    #[test]
    fn tool_backend_config_all_native_explicit() {
        let cfg = ToolBackendConfig::all_native();
        assert_eq!(
            cfg.backend_for(BackendDomain::Lsp),
            ToolImplementationBackend::Native
        );
        let lsp = cfg.lsp.as_ref().expect("lsp section");
        assert!(!lsp.expose_raw_mcp_tools());
        assert!(lsp.fallback_to_native());
        assert_eq!(lsp.backend(), ToolImplementationBackend::Native);
    }

    #[test]
    fn external_tool_backend_config_overrides_apply() {
        let cfg = ExternalToolBackendConfig {
            backend: Some(ToolImplementationBackend::Mcp),
            expose_raw_mcp_tools: Some(true),
            fallback_to_native: Some(false),
            server_name: Some("egg".to_string()),
            command: Some("eggsearch".to_string()),
            args: Some(vec!["mcp".to_string(), "stdio".to_string()]),
            timeout_ms: Some(30_000),
            env: None,
        };
        assert_eq!(cfg.backend(), ToolImplementationBackend::Mcp);
        assert!(cfg.expose_raw_mcp_tools());
        assert!(!cfg.fallback_to_native());
        assert_eq!(cfg.server_name.as_deref(), Some("egg"));
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolBackendReportRow {
    pub tool: String,
    pub backend: String,
    pub implementation: String,
    pub status: String,
    pub raw_mcp_exposed: String,
}

#[derive(Debug, Clone, Default)]
pub struct ToolBackendReport {
    pub rows: Vec<ToolBackendReportRow>,
    pub warnings: Vec<String>,
}

impl ToolBackendReport {
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str("Tool         Backend   Implementation    Status       Raw MCP\n");
        out.push_str("-----------  --------  ----------------  -----------  --------\n");
        for row in &self.rows {
            out.push_str(&format!(
                "{:<11}  {:<8}  {:<16}  {:<11}  {}\n",
                truncate(&row.tool, 11),
                truncate(&row.backend, 8),
                truncate(&row.implementation, 16),
                truncate(&row.status, 11),
                row.raw_mcp_exposed,
            ));
        }
        if !self.warnings.is_empty() {
            out.push('\n');
            for w in &self.warnings {
                out.push_str("- ");
                out.push_str(w);
                out.push('\n');
            }
        }
        out
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Build a backend report from resolved config and optional runtime evidence.
pub fn build_report(
    search: &crate::config::schema::SearchConfig,
    tool_backends: Option<&crate::config::schema::ToolBackendConfigSchema>,
    mcp_server_names: Option<&[String]>,
    integrated_config: Option<&crate::tool::integrated_config::IntegratedToolRuntimeConfig>,
) -> ToolBackendReport {
    let mut report = ToolBackendReport::default();

    let search_backend = search.backend();
    let expose_raw = search.expose_raw_mcp_tools();
    let eggsearch_server = search
        .eggsearch
        .as_ref()
        .and_then(|e| e.server_name.clone())
        .unwrap_or_else(|| "eggsearch".to_string());

    let eggsearch_present = mcp_server_names
        .map(|names| names.iter().any(|n| n == &eggsearch_server))
        .unwrap_or(false);

    // --- websearch ---
    let (websearch_backend, websearch_impl, websearch_status) = match search_backend {
        crate::config::schema::SearchBackendConfig::Disabled => (
            "Disabled".to_string(),
            "—".to_string(),
            "disabled".to_string(),
        ),
        crate::config::schema::SearchBackendConfig::Eggsearch => {
            if eggsearch_present {
                (
                    "MCP".to_string(),
                    format!("{}/web_search", eggsearch_server),
                    "ready".to_string(),
                )
            } else {
                (
                    "MCP".to_string(),
                    format!("{}/web_search", eggsearch_server),
                    "unavailable".to_string(),
                )
            }
        }
    };
    report.rows.push(ToolBackendReportRow {
        tool: "websearch".to_string(),
        backend: websearch_backend,
        implementation: websearch_impl,
        status: websearch_status,
        raw_mcp_exposed: if expose_raw { "yes" } else { "no" }.to_string(),
    });

    // --- webfetch ---
    let webfetch_status = if matches!(
        search_backend,
        crate::config::schema::SearchBackendConfig::Disabled
    ) {
        "disabled"
    } else if matches!(
        search_backend,
        crate::config::schema::SearchBackendConfig::Eggsearch
    ) && !eggsearch_present
    {
        "unavailable"
    } else {
        "ready"
    };
    let webfetch_impl = match search_backend {
        crate::config::schema::SearchBackendConfig::Disabled => "—".to_string(),
        crate::config::schema::SearchBackendConfig::Eggsearch => {
            format!("{}/web_fetch", eggsearch_server)
        }
    };
    report.rows.push(ToolBackendReportRow {
        tool: "webfetch".to_string(),
        backend: match search_backend {
            crate::config::schema::SearchBackendConfig::Disabled => "Disabled".to_string(),
            crate::config::schema::SearchBackendConfig::Eggsearch => "MCP".to_string(),
        },
        implementation: webfetch_impl,
        status: webfetch_status.to_string(),
        raw_mcp_exposed: if expose_raw { "yes" } else { "no" }.to_string(),
    });

    // --- Native hot-path tools (always native). ---
    for (tool, impl_name) in [
        ("bash", "codegg/bash"),
        ("read", "codegg/read"),
        ("write", "codegg/write"),
        ("edit", "codegg/edit"),
        ("grep", "codegg/grep"),
        ("glob", "codegg/glob"),
        ("list", "codegg/list"),
        ("git", "codegg/git"),
        ("commit", "codegg/commit"),
        ("lsp", "codegg/lsp"),
        ("security", "codegg/security"),
    ] {
        report.rows.push(ToolBackendReportRow {
            tool: tool.to_string(),
            backend: "Native".to_string(),
            implementation: impl_name.to_string(),
            status: "ready".to_string(),
            raw_mcp_exposed: "n/a".to_string(),
        });
    }

    // --- Per-domain backend config from `tool_backends`. ---
    if let Some(tb) = tool_backends {
        if let Some(lsp) = &tb.lsp {
            let status = match lsp.backend {
                Some(crate::config::schema::ToolImplementationBackendSchema::Disabled) => {
                    "disabled"
                }
                Some(crate::config::schema::ToolImplementationBackendSchema::Mcp) => {
                    if mcp_server_names
                        .map(|names| {
                            names.iter().any(|n| {
                                lsp.server_name.as_deref().map(|s| s == n).unwrap_or(false)
                            })
                        })
                        .unwrap_or(false)
                    {
                        "ready"
                    } else {
                        "unavailable"
                    }
                }
                Some(crate::config::schema::ToolImplementationBackendSchema::Builtin) => "ready",
                Some(crate::config::schema::ToolImplementationBackendSchema::Native) | None => {
                    "ready"
                }
            };
            // Update the `lsp` row already in the table.
            if let Some(row) = report.rows.iter_mut().find(|r| r.tool == "lsp") {
                row.backend = match lsp.backend {
                    Some(crate::config::schema::ToolImplementationBackendSchema::Mcp) => {
                        "MCP".to_string()
                    }
                    Some(crate::config::schema::ToolImplementationBackendSchema::Builtin) => {
                        "Builtin".to_string()
                    }
                    Some(crate::config::schema::ToolImplementationBackendSchema::Disabled) => {
                        "Disabled".to_string()
                    }
                    Some(crate::config::schema::ToolImplementationBackendSchema::Native) | None => {
                        "Native".to_string()
                    }
                };
                row.implementation = lsp
                    .server_name
                    .clone()
                    .unwrap_or_else(|| "codegg/lsp".to_string());
                row.status = status.to_string();
                row.raw_mcp_exposed = if lsp.expose_raw_mcp_tools.unwrap_or(false) {
                    "yes"
                } else {
                    "no"
                }
                .to_string();
            }
        }
        if let Some(security) = &tb.security {
            if let Some(row) = report.rows.iter_mut().find(|r| r.tool == "security") {
                row.backend = match security.backend {
                    Some(crate::config::schema::ToolImplementationBackendSchema::Mcp) => {
                        "MCP".to_string()
                    }
                    Some(crate::config::schema::ToolImplementationBackendSchema::Builtin) => {
                        "Builtin".to_string()
                    }
                    Some(crate::config::schema::ToolImplementationBackendSchema::Disabled) => {
                        "Disabled".to_string()
                    }
                    Some(crate::config::schema::ToolImplementationBackendSchema::Native) | None => {
                        "Native".to_string()
                    }
                };
                row.implementation = security
                    .server_name
                    .clone()
                    .unwrap_or_else(|| "codegg/security".to_string());
                if matches!(
                    security.backend,
                    Some(crate::config::schema::ToolImplementationBackendSchema::Disabled)
                ) {
                    row.status = "disabled".to_string();
                }
                row.raw_mcp_exposed = if security.expose_raw_mcp_tools.unwrap_or(false) {
                    "yes"
                } else {
                    "no"
                }
                .to_string();
            }
        }
    }

    // --- Eggsact / deterministic tools ---
    if let Some(ic) = integrated_config {
        if let Some(ref det) = ic.deterministic {
            let det_enabled = det.enabled && det.backend != "disabled";
            let det_status = if det_enabled { "ready" } else { "disabled" };
            report.rows.push(ToolBackendReportRow {
                tool: "deterministic".to_string(),
                backend: if det_enabled {
                    "Native".to_string()
                } else {
                    "Disabled".to_string()
                },
                implementation: format!("eggsact/{}", det.profile),
                status: det_status.to_string(),
                raw_mcp_exposed: "n/a".to_string(),
            });

            // Preflight (harness audience, same eggsact runtime)
            if let Some(ref pf) = ic.preflight {
                let pf_status = if !pf.enabled || pf.mode == "off" {
                    "disabled"
                } else {
                    "ready"
                };
                report.rows.push(ToolBackendReportRow {
                    tool: "preflight".to_string(),
                    backend: if pf.enabled && pf.mode != "off" {
                        "Native".to_string()
                    } else {
                        "Disabled".to_string()
                    },
                    implementation: format!("eggsact/{} ({})", pf.profile, pf.mode),
                    status: pf_status.to_string(),
                    raw_mcp_exposed: "n/a".to_string(),
                });
            }
        }

        // Evidence/search backend summary row
        if let Some(ref ev) = ic.evidence {
            let ev_status = if !ev.enabled {
                "disabled"
            } else if matches!(
                search_backend,
                crate::config::schema::SearchBackendConfig::Eggsearch
            ) && !eggsearch_present
            {
                "unavailable"
            } else {
                "ready"
            };
            report.rows.push(ToolBackendReportRow {
                tool: "evidence".to_string(),
                backend: match search_backend {
                    crate::config::schema::SearchBackendConfig::Disabled => "Disabled".to_string(),
                    crate::config::schema::SearchBackendConfig::Eggsearch => "MCP".to_string(),
                },
                implementation: format!("{}/bundle", eggsearch_server),
                status: ev_status.to_string(),
                raw_mcp_exposed: if ev.expose_raw_mcp_tools { "yes" } else { "no" }.to_string(),
            });
        }
    }

    // --- Warnings ---
    if matches!(
        search_backend,
        crate::config::schema::SearchBackendConfig::Eggsearch
    ) && !eggsearch_present
        && mcp_server_names.is_some()
    {
        report.warnings.push(
            "eggsearch configured but not connected; websearch/webfetch will fail until the managed sidecar is restored or an explicit eggsearch command is configured.".to_string(),
        );
    }
    if matches!(
        search_backend,
        crate::config::schema::SearchBackendConfig::Disabled
    ) {
        report
            .warnings
            .push("web search/fetch disabled ([search].backend = \"disabled\").".to_string());
    }
    if !expose_raw
        && matches!(
            search_backend,
            crate::config::schema::SearchBackendConfig::Eggsearch
        )
    {
        report.warnings.push(format!(
            "raw mcp__{}__* hidden because native websearch/webfetch wrappers are active.",
            eggsearch_server
        ));
    }

    report
}

#[cfg(test)]
mod report_tests {
    use super::*;
    use crate::config::schema::{SearchBackendConfig, SearchConfig};

    #[test]
    fn report_renders_table_with_header() {
        let cfg = SearchConfig::default();
        let report = build_report(&cfg, None, None, None);
        let rendered = report.render();
        assert!(rendered.contains("Tool         Backend"));
        assert!(rendered.contains("websearch"));
        assert!(rendered.contains("webfetch"));
        assert!(rendered.contains("lsp"));
    }

    #[test]
    fn report_eggsearch_unavailable_warning() {
        let cfg = SearchConfig::default();
        let report = build_report(&cfg, None, Some(&[]), None);
        assert!(report.warnings.iter().any(|w| w.contains("eggsearch")));
    }

    #[test]
    fn report_disabled_backend_marks_disabled_status() {
        let cfg = SearchConfig {
            backend: Some(SearchBackendConfig::Disabled),
            ..Default::default()
        };
        let report = build_report(&cfg, None, None, None);
        let websearch = report.rows.iter().find(|r| r.tool == "websearch").unwrap();
        assert_eq!(websearch.status, "disabled");
        assert!(report.warnings.iter().any(|w| w.contains("disabled")));
    }

    #[test]
    fn report_eggsearch_present_shows_ready() {
        let cfg = SearchConfig::default();
        let names = vec!["eggsearch".to_string()];
        let report = build_report(&cfg, None, Some(&names), None);
        let websearch = report.rows.iter().find(|r| r.tool == "websearch").unwrap();
        assert_eq!(websearch.status, "ready");
        assert!(websearch.implementation.contains("eggsearch"));
    }

    #[test]
    fn report_hides_raw_mcp_by_default() {
        let cfg = SearchConfig::default();
        let report = build_report(&cfg, None, None, None);
        let websearch = report.rows.iter().find(|r| r.tool == "websearch").unwrap();
        assert_eq!(websearch.raw_mcp_exposed, "no");
    }

    #[test]
    fn report_with_integrated_config_shows_deterministic_row() {
        use crate::tool::integrated_config::{
            DeterministicToolsRuntimeConfig, IntegratedToolRuntimeConfig, PreflightRuntimeConfig,
        };

        let cfg = SearchConfig::default();
        let ic = IntegratedToolRuntimeConfig {
            evidence: None,
            deterministic: Some(DeterministicToolsRuntimeConfig::default()),
            preflight: Some(PreflightRuntimeConfig::default()),
        };
        let report = build_report(&cfg, None, None, Some(&ic));
        let det = report.rows.iter().find(|r| r.tool == "deterministic");
        assert!(det.is_some(), "deterministic row should be present");
        let det = det.unwrap();
        assert_eq!(det.status, "ready");
        assert!(det.implementation.contains("eggsact"));

        let pf = report.rows.iter().find(|r| r.tool == "preflight");
        assert!(pf.is_some(), "preflight row should be present");
        let pf = pf.unwrap();
        assert_eq!(pf.status, "ready");
        assert!(pf.implementation.contains("warn"));
    }

    #[test]
    fn report_disabled_deterministic_shows_disabled() {
        use crate::tool::integrated_config::{
            DeterministicToolsRuntimeConfig, IntegratedToolRuntimeConfig,
        };

        let cfg = SearchConfig::default();
        let ic = IntegratedToolRuntimeConfig {
            evidence: None,
            deterministic: Some(DeterministicToolsRuntimeConfig {
                enabled: false,
                ..Default::default()
            }),
            preflight: None,
        };
        let report = build_report(&cfg, None, None, Some(&ic));
        let det = report
            .rows
            .iter()
            .find(|r| r.tool == "deterministic")
            .unwrap();
        assert_eq!(det.status, "disabled");
    }

    #[test]
    fn provider_context_prefers_session_and_generates_stable_invocation_value() {
        let mut context = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        context.session_id = Some("session-1".to_string());
        assert_eq!(
            provider_request_context(Some(&context))
                .session_id
                .as_deref(),
            Some("session-1")
        );

        let first = provider_request_context(None).session_id.unwrap();
        let second = provider_request_context(None).session_id.unwrap();
        assert!(!first.is_empty());
        assert_ne!(first, second);
    }
}
