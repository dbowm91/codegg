//! Remote execution binding carried through daemon turns and delegated
//! subagents. The binding names one workspace, its remote host/root text, and
//! the live node attachment carrying the node tool metadata and connection.
//!
//! Only host/root identity and the attachment are carried. No remote root is
//! ever converted to a local `PathBuf`; local coordinator scratch roots used
//! for template tool construction stay separate.

use std::path::PathBuf;
use std::sync::Arc;

use chrono::Utc;
use codegg_core::workspace::{
    ExecutionContext, RemoteHostRef, TargetRoot, WorkspaceId, WorkspaceRecord, WorkspaceTarget,
};
use codegg_core::workspace_services::WorkspacePathPolicy;
use tokio_util::sync::CancellationToken;

use crate::core::remote_hosts::{RemoteHostSupervisor, RemoteWorkspaceAttachError};
use crate::tool::remote::{RemoteAttachment, RemoteRegistryError};
use crate::tool::ToolRegistry;

/// Typed refusal for resolving a remote execution binding at turn admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteExecutionResolveError {
    Attach(RemoteWorkspaceAttachError),
    HostMismatch { expected: String, attached: String },
    RootMismatch { expected: String, attached: String },
}

impl RemoteExecutionResolveError {
    /// Stable error code for a `CoreResponse::Error` refusal.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Attach(error) => match error {
                RemoteWorkspaceAttachError::HostNotFound => "remote_host_not_found",
                RemoteWorkspaceAttachError::HostDisconnected => "remote_host_disconnected",
                RemoteWorkspaceAttachError::HostUnavailable => "remote_hosts_unavailable",
                RemoteWorkspaceAttachError::PathEscape => "remote_path_escape",
                RemoteWorkspaceAttachError::WorkspaceUnavailable => {
                    "remote_workspace_root_unavailable"
                }
                RemoteWorkspaceAttachError::InvalidResponse => {
                    "remote_workspace_attach_invalid_response"
                }
                RemoteWorkspaceAttachError::Failed(_) => "remote_workspace_attach_failed",
            },
            Self::HostMismatch { .. } => "remote_workspace_attach_invalid_response",
            Self::RootMismatch { .. } => "remote_workspace_root_mismatch",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Attach(error) => match error {
                RemoteWorkspaceAttachError::HostNotFound => "remote host not found".to_string(),
                RemoteWorkspaceAttachError::HostDisconnected => {
                    "remote host is not connected".to_string()
                }
                RemoteWorkspaceAttachError::HostUnavailable => {
                    "remote host operations are unavailable".to_string()
                }
                RemoteWorkspaceAttachError::PathEscape => {
                    "the remote host refused the target path as an escape".to_string()
                }
                RemoteWorkspaceAttachError::WorkspaceUnavailable => {
                    "the remote host could not attach the requested workspace root".to_string()
                }
                RemoteWorkspaceAttachError::InvalidResponse => {
                    "the remote host returned an invalid workspace attach response".to_string()
                }
                RemoteWorkspaceAttachError::Failed(code) => {
                    format!("remote workspace attach failed: {}", code.as_str())
                }
            },
            Self::HostMismatch { expected, attached } => format!(
                "remote host identity changed between registration and attach (expected {expected}, attached {attached})"
            ),
            Self::RootMismatch { expected, attached } => format!(
                "remote workspace root changed between registration and attach (expected {expected}, attached {attached})"
            ),
        }
    }
}

impl std::fmt::Display for RemoteExecutionResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for RemoteExecutionResolveError {}

/// The coordinator-side binding for one remote workspace execution.
#[derive(Clone)]
pub struct RemoteExecutionBinding {
    pub workspace_id: WorkspaceId,
    pub host: RemoteHostRef,
    pub root: TargetRoot,
    pub attachment: Arc<RemoteAttachment>,
}

impl std::fmt::Debug for RemoteExecutionBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteExecutionBinding")
            .field("workspace_id", &self.workspace_id)
            .field("host", &self.host)
            .field("root", &self.root)
            .field("tool_count", &self.attachment.tool_count)
            .finish()
    }
}

impl RemoteExecutionBinding {
    /// Build a binding from an attachment returned by the host supervisor,
    /// refusing an attachment whose identity does not match the workspace.
    pub fn from_attachment(
        workspace_id: WorkspaceId,
        host: RemoteHostRef,
        root: TargetRoot,
        attachment: RemoteAttachment,
    ) -> Result<Self, RemoteExecutionResolveError> {
        if attachment.host_id != host.as_str() {
            return Err(RemoteExecutionResolveError::HostMismatch {
                expected: host.as_str().to_owned(),
                attached: attachment.host_id,
            });
        }
        if attachment.canonical_root != root {
            return Err(RemoteExecutionResolveError::RootMismatch {
                expected: root.as_str().to_owned(),
                attached: attachment.canonical_root.as_str().to_owned(),
            });
        }
        Ok(Self {
            workspace_id,
            host,
            root,
            attachment: Arc::new(attachment),
        })
    }

    /// Resolve and attach a remote workspace through the live host
    /// supervisor. Returns `None` for a local workspace. Re-attaching at turn
    /// admission ensures the binding always carries the current connection
    /// and node tool metadata rather than a stale cached attachment.
    pub async fn resolve(
        supervisor: &RemoteHostSupervisor,
        workspace: &WorkspaceRecord,
    ) -> Result<Option<Arc<Self>>, RemoteExecutionResolveError> {
        let Some((host, root)) = workspace.target.remote_parts() else {
            return Ok(None);
        };
        let attachment = supervisor
            .attach_workspace(host, root)
            .await
            .map_err(RemoteExecutionResolveError::Attach)?;
        Ok(Some(Arc::new(Self::from_attachment(
            workspace.id.clone(),
            host.clone(),
            root.clone(),
            attachment,
        )?)))
    }

    pub fn validate_execution(&self, execution: &ExecutionContext) -> Result<(), String> {
        if execution.workspace_id != self.workspace_id {
            return Err(
                "remote execution binding workspace does not match the turn workspace".into(),
            );
        }
        match execution.target.remote_parts() {
            Some((host, root)) if host == &self.host && root == &self.root => {}
            _ => {
                return Err(
                    "remote execution binding does not match the turn execution target".into(),
                )
            }
        }
        if !execution.workspace_root.as_os_str().is_empty() {
            return Err("remote execution must not carry a local workspace root".into());
        }
        Ok(())
    }

    /// Path policy for a delegated child or loop binding this remote target.
    pub fn workspace_path_policy(&self) -> Arc<WorkspacePathPolicy> {
        WorkspacePathPolicy::for_remote(self.host.clone(), self.root.clone())
    }

    /// Convert a locally constructed coordinator tool registry into a remote
    /// proxy registry bound to this attachment.
    pub fn remote_registry(
        &self,
        registry: ToolRegistry,
    ) -> Result<ToolRegistry, RemoteRegistryError> {
        registry.into_remote_registry(&self.attachment)
    }
}

/// Build a local coordinator template execution context used only to construct
/// coordinator-side tools before conversion into a remote proxy registry. The
/// template record shares the remote workspace identity but is rooted at a
/// private local scratch directory; it is never used as the turn execution.
pub fn coordinator_template_execution(
    workspace_id: &WorkspaceId,
    session_id: &str,
    template_root: PathBuf,
    cancellation: CancellationToken,
) -> Arc<ExecutionContext> {
    let now = Utc::now();
    let record = WorkspaceRecord {
        id: workspace_id.clone(),
        canonical_root: template_root,
        target: WorkspaceTarget::Local,
        display_name: "remote coordinator template".to_owned(),
        created_at: now,
        last_opened_at: now,
        archived_at: None,
    };
    ExecutionContext::new(Arc::new(record), Some(session_id.to_owned()), cancellation)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use async_trait::async_trait;
    use codegg_node_protocol::{AttachResult, IsolationFacts, IsolationProfile};
    use serde_json::Value;

    use super::*;
    use crate::remote::{NodeClientError, RemoteFailureCode, RemoteNodeConnection};

    struct UnreachableConnection;

    #[async_trait]
    impl RemoteNodeConnection for UnreachableConnection {
        async fn request(
            &self,
            _method: &str,
            _params: Value,
            _timeout: Duration,
        ) -> Result<Value, NodeClientError> {
            Err(NodeClientError::Closed(RemoteFailureCode::TransportFailure))
        }

        async fn wait_closed(&self) -> RemoteFailureCode {
            RemoteFailureCode::TransportFailure
        }

        async fn shutdown(&self) {}
    }

    fn remote_workspace(
        id: &WorkspaceId,
        host: &RemoteHostRef,
        root: &TargetRoot,
    ) -> Arc<WorkspaceRecord> {
        let now = Utc::now();
        Arc::new(WorkspaceRecord {
            id: id.clone(),
            canonical_root: PathBuf::new(),
            target: WorkspaceTarget::Ssh {
                host: host.clone(),
                root: root.clone(),
            },
            display_name: "project".to_owned(),
            created_at: now,
            last_opened_at: now,
            archived_at: None,
        })
    }

    fn attach_result(canonical_root: &str) -> AttachResult {
        AttachResult {
            canonical_root: canonical_root.to_owned(),
            working_directory: canonical_root.to_owned(),
            tool_count: 0,
            requested_isolation: IsolationProfile::WorkspaceWrite,
            obtained_isolation: IsolationFacts {
                backend: "none".to_owned(),
                abi: None,
                guarantees: Vec::new(),
                limits: Vec::new(),
            },
            tools: Vec::new(),
        }
    }

    fn binding_for(
        workspace_id: &WorkspaceId,
        expected_host: &RemoteHostRef,
        expected_root: &TargetRoot,
        attached_host: &str,
        attached_root: &str,
    ) -> Result<RemoteExecutionBinding, RemoteExecutionResolveError> {
        let connection: Arc<dyn RemoteNodeConnection> = Arc::new(UnreachableConnection);
        let attachment = RemoteAttachment::from_attach_result(
            attached_host,
            connection,
            attach_result(attached_root),
        )
        .expect("attachment metadata");
        RemoteExecutionBinding::from_attachment(
            workspace_id.clone(),
            expected_host.clone(),
            expected_root.clone(),
            attachment,
        )
    }

    #[test]
    fn from_attachment_refuses_identity_mismatch_with_typed_codes() {
        let workspace_id = WorkspaceId::new();
        let host = RemoteHostRef::parse("rh_expected").expect("host ref");
        let root = TargetRoot::new("/srv/project").expect("root");

        let host_error =
            binding_for(&workspace_id, &host, &root, "rh_other", "/srv/project").unwrap_err();
        assert_eq!(
            host_error,
            RemoteExecutionResolveError::HostMismatch {
                expected: "rh_expected".to_owned(),
                attached: "rh_other".to_owned(),
            }
        );
        assert_eq!(
            host_error.code(),
            "remote_workspace_attach_invalid_response"
        );
        assert!(host_error.message().contains("rh_expected"));
        assert!(host_error.message().contains("rh_other"));

        let root_error =
            binding_for(&workspace_id, &host, &root, "rh_expected", "/srv/other").unwrap_err();
        assert_eq!(
            root_error,
            RemoteExecutionResolveError::RootMismatch {
                expected: "/srv/project".to_owned(),
                attached: "/srv/other".to_owned(),
            }
        );
        assert_eq!(root_error.code(), "remote_workspace_root_mismatch");
        assert!(root_error.message().contains("/srv/project"));
        assert!(root_error.message().contains("/srv/other"));
    }

    #[test]
    fn validate_execution_binds_the_exact_remote_target_and_forbids_local_root() {
        let workspace_id = WorkspaceId::new();
        let host = RemoteHostRef::parse("rh_expected").expect("host ref");
        let root = TargetRoot::new("/srv/project").expect("root");
        let binding = binding_for(&workspace_id, &host, &root, "rh_expected", "/srv/project")
            .expect("matching binding");
        let execution = ExecutionContext::new(
            remote_workspace(&workspace_id, &host, &root),
            Some("session-remote".to_owned()),
            CancellationToken::new(),
        );
        assert!(
            binding.validate_execution(&execution).is_ok(),
            "matching remote execution must validate"
        );
        assert!(execution.workspace_root.as_os_str().is_empty());
        assert_eq!(
            execution
                .remote_working_directory
                .as_ref()
                .map(TargetRoot::as_str),
            Some("/srv/project")
        );

        let foreign_workspace = binding_for(
            &WorkspaceId::new(),
            &host,
            &root,
            "rh_expected",
            "/srv/project",
        )
        .expect("binding");
        assert!(foreign_workspace
            .validate_execution(&execution)
            .unwrap_err()
            .contains("workspace does not match"));

        let other_root = TargetRoot::new("/srv/other").expect("root");
        let foreign_target = binding_for(
            &workspace_id,
            &host,
            &other_root,
            "rh_expected",
            "/srv/other",
        )
        .expect("binding");
        assert!(foreign_target
            .validate_execution(&execution)
            .unwrap_err()
            .contains("does not match the turn execution target"));

        let mut local_root = Arc::try_unwrap(execution).expect("sole execution owner");
        local_root.workspace_root = PathBuf::from("/tmp/local-root");
        assert!(binding
            .validate_execution(&local_root)
            .unwrap_err()
            .contains("must not carry a local workspace root"));
    }

    #[test]
    fn workspace_path_policy_carries_remote_text_and_empty_local_fields() {
        let workspace_id = WorkspaceId::new();
        let host = RemoteHostRef::parse("rh_expected").expect("host ref");
        let root = TargetRoot::new("/srv/project").expect("root");
        let binding = binding_for(&workspace_id, &host, &root, "rh_expected", "/srv/project")
            .expect("binding");
        let policy = binding.workspace_path_policy();
        assert!(policy.canonical_root.as_os_str().is_empty());
        assert!(policy.allowed_read_roots.is_empty());
        assert!(policy.allowed_write_roots.is_empty());
        let remote = policy.remote.as_ref().expect("remote policy");
        assert_eq!(remote.host, host);
        assert_eq!(remote.root, root);
        assert_eq!(remote.allowed_read_roots.as_ref(), &[root.clone()]);
        assert_eq!(remote.allowed_write_roots.as_ref(), &[root]);

        let template_root = PathBuf::from("/tmp/coordinator-template");
        let template = coordinator_template_execution(
            &workspace_id,
            "remote-session",
            template_root.clone(),
            CancellationToken::new(),
        );
        assert_eq!(template.target, WorkspaceTarget::Local);
        assert_eq!(template.workspace_root, template_root);
        assert!(binding
            .validate_execution(&template)
            .unwrap_err()
            .contains("does not match the turn execution target"));
    }
}
