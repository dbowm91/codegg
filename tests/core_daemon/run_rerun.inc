//! ADR-0093 daemon authority and identity checks for `CoreRequest::RunRerun`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use codegg::core::daemon::CoreDaemon;
use codegg::core::new_request;
use codegg::core::runtime_deps::CoreRuntimeDeps;
use codegg::protocol::core::{CoreRequest, CoreResponse, SessionOrigin};
use codegg_core::authorization::{operation_descriptor, Capability, ScopeKind};
use codegg_core::error::RunStoreError;
use codegg_core::identity::ProjectId;
use codegg_core::jobs::{IdempotencyClass, JobId, JobKind, JobPayload, JobStoreQuery, RetryPolicy};
use codegg_core::project_catalog::{ProjectCatalog, RegisterLocalProject};
use codegg_core::run_store::{
    ArtifactChunk, ArtifactId, ArtifactInput, ArtifactRef, BackendRecord, ByteRange,
    RerunDescriptor, RiskRecord, RunCompletion, RunDraft, RunHandle, RunId, RunInvocation, RunKind,
    RunManifest, RunOwnership, RunQuery, RunStatus, RunStore, RunSummary,
};
use codegg_core::session::{CreateSession, SessionStore};
use codegg_core::team::{PrincipalKind, ProjectRole, TeamStore};
use codegg_core::transport_auth::PersonalTokenStore;
use codegg_core::workspace::{
    SqliteWorkspaceStore, WorkspaceId, WorkspaceRecord, WorkspaceRegistry,
};
use codegg_core::workspace_services::{
    ProductionWorkspaceServicesFactory, WorkspaceServicePolicy, WorkspaceServiceRegistry,
    WorkspaceServices, WorkspaceServicesFactory,
};
use codegg_git::AuditSafeArgv;
use sqlx::SqlitePool;

const SAFE_ARGV: &[&str] = &["node", "--version"];

struct HookState {
    get_run_calls: AtomicUsize,
    delete_session_on_get: Mutex<Option<String>>,
}

impl HookState {
    fn new() -> Self {
        Self {
            get_run_calls: AtomicUsize::new(0),
            delete_session_on_get: Mutex::new(None),
        }
    }

    fn calls(&self) -> usize {
        self.get_run_calls.load(Ordering::SeqCst)
    }
}

/// Forwards to the filesystem store while recording every `get_run` call and
/// optionally soft-deleting a session at a precise point in the request.
struct HookedRunStore {
    inner: Arc<dyn RunStore>,
    pool: SqlitePool,
    state: Arc<HookState>,
}

#[async_trait::async_trait]
impl RunStore for HookedRunStore {
    async fn begin_run(&self, draft: RunDraft) -> Result<RunHandle, RunStoreError> {
        self.inner.begin_run(draft).await
    }

    async fn write_artifact(
        &self,
        run: &RunHandle,
        artifact: ArtifactInput,
    ) -> Result<ArtifactRef, RunStoreError> {
        self.inner.write_artifact(run, artifact).await
    }

    async fn complete_run(
        &self,
        run: RunHandle,
        completion: RunCompletion,
    ) -> Result<RunManifest, RunStoreError> {
        self.inner.complete_run(run, completion).await
    }

    async fn get_run(&self, id: &RunId) -> Result<Option<RunManifest>, RunStoreError> {
        self.state.get_run_calls.fetch_add(1, Ordering::SeqCst);
        let to_delete = self
            .state
            .delete_session_on_get
            .lock()
            .expect("hook lock")
            .take();
        if let Some(session_id) = to_delete {
            let now = Utc::now().timestamp_millis();
            sqlx::query("UPDATE session SET time_deleted = ?, time_updated = ? WHERE id = ?")
                .bind(now)
                .bind(now)
                .bind(&session_id)
                .execute(&self.pool)
                .await
                .expect("hook deletes the locator session");
        }
        self.inner.get_run(id).await
    }

    async fn read_artifact(
        &self,
        id: &ArtifactId,
        range: Option<ByteRange>,
    ) -> Result<ArtifactChunk, RunStoreError> {
        self.inner.read_artifact(id, range).await
    }

    async fn list_runs(&self, query: RunQuery) -> Result<Vec<RunSummary>, RunStoreError> {
        self.inner.list_runs(query).await
    }
}

struct HookedFactory {
    pool: SqlitePool,
    state: Arc<HookState>,
}

impl WorkspaceServicesFactory for HookedFactory {
    fn build(&self, workspace: Arc<WorkspaceRecord>) -> Result<Arc<WorkspaceServices>, String> {
        let base = ProductionWorkspaceServicesFactory.build(workspace)?;
        let run_store: Arc<dyn RunStore> = Arc::new(HookedRunStore {
            inner: Arc::clone(&base.run_store),
            pool: self.pool.clone(),
            state: Arc::clone(&self.state),
        });
        Ok(WorkspaceServices::new(
            Arc::clone(&base.workspace),
            Arc::clone(&base.config_snapshot),
            run_store,
            Arc::clone(&base.path_policy),
            Arc::clone(&base.locks),
        ))
    }
}

struct Fixture {
    daemon: CoreDaemon,
    pool: SqlitePool,
    state: Arc<HookState>,
    workspace_id: WorkspaceId,
    workspace_root: PathBuf,
    project_id: ProjectId,
    _root: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let pool = super::common::pool::isolated_pool().await;
        let state = Arc::new(HookState::new());
        let workspaces =
            WorkspaceRegistry::new_for_tests(Arc::new(SqliteWorkspaceStore::new(pool.clone())));
        let registry = WorkspaceServiceRegistry::new(
            workspaces,
            Arc::new(HookedFactory {
                pool: pool.clone(),
                state: Arc::clone(&state),
            }),
            WorkspaceServicePolicy::default(),
        );
        let deps =
            CoreRuntimeDeps::new(Some(pool.clone()), None, None).with_workspace_services(registry);
        let daemon = CoreDaemon::with_deps(deps);
        let root = tempfile::tempdir().expect("temp workspace");
        let workspace = daemon
            .workspaces
            .get_or_register(root.path())
            .await
            .expect("register workspace");
        let project = ProjectCatalog::new(pool.clone())
            .register_local_project(
                RegisterLocalProject {
                    display_name: "rerun fixture".to_string(),
                    description: None,
                    tags: Vec::new(),
                    primary_repository_id: None,
                },
                &workspace.id,
                "run_rerun_test",
            )
            .await
            .expect("register project");
        Self {
            daemon,
            pool,
            state,
            workspace_id: workspace.id.clone(),
            workspace_root: workspace.canonical_root.clone(),
            project_id: project.project_id,
            _root: root,
        }
    }

    async fn seed_session(&self, title: &str) -> String {
        self.seed_session_in(
            &self.project_id,
            &self.workspace_id,
            &self.workspace_root,
            title,
        )
        .await
    }

    async fn seed_session_in(
        &self,
        project_id: &ProjectId,
        workspace_id: &WorkspaceId,
        directory: &Path,
        title: &str,
    ) -> String {
        SessionStore::new(self.pool.clone())
            .create_with_binding(
                CreateSession {
                    project_id: project_id.as_str().to_string(),
                    directory: directory.to_string_lossy().into_owned(),
                    title: Some(title.to_string()),
                    workspace_id: Some(workspace_id.as_str().to_string()),
                    ..Default::default()
                },
                project_id,
                workspace_id,
                "run_rerun_test",
                SessionOrigin::Explicit,
            )
            .await
            .expect("create bound session")
            .id
    }

    async fn add_other_project_workspace(
        &self,
    ) -> (tempfile::TempDir, PathBuf, WorkspaceId, ProjectId) {
        let root = tempfile::tempdir().expect("second workspace");
        let workspace = self
            .daemon
            .workspaces
            .get_or_register(root.path())
            .await
            .expect("register second workspace");
        let project = ProjectCatalog::new(self.pool.clone())
            .register_local_project(
                RegisterLocalProject {
                    display_name: "rerun other".to_string(),
                    description: None,
                    tags: Vec::new(),
                    primary_repository_id: None,
                },
                &workspace.id,
                "run_rerun_other",
            )
            .await
            .expect("register second project");
        (
            root,
            workspace.canonical_root.clone(),
            workspace.id.clone(),
            project.project_id,
        )
    }

    async fn seed_run(&self, session_id: Option<&str>, argv: &[&str], status: RunStatus) -> String {
        let lease = self
            .daemon
            .workspace_services
            .acquire(&self.workspace_id)
            .await
            .expect("workspace lease");
        let store = lease.run_store();
        let argv_owned: Vec<String> = argv.iter().map(|token| (*token).to_string()).collect();
        let handle = store
            .begin_run(RunDraft {
                kind: RunKind::Test,
                invocation: RunInvocation {
                    command: argv_owned.join(" "),
                    argv: Some(argv_owned.clone()),
                    script_hash: None,
                },
                session_id: session_id.map(str::to_owned),
                parent_run_id: None,
                workspace_root: self.workspace_root.clone(),
                cwd: self.workspace_root.clone(),
                backend: BackendRecord {
                    family: "test_runner".to_string(),
                    detail: None,
                },
                risk: RiskRecord {
                    level: "low".to_string(),
                    has_subprocess: true,
                    has_git_mutation: false,
                    has_destructive_mutation: false,
                },
                planned_backend: None,
                actual_backend: None,
                ownership: RunOwnership::DelegatedBackend,
                asset_provenance: None,
            })
            .await
            .expect("begin run");
        let manifest = store
            .complete_run(
                handle,
                RunCompletion {
                    status,
                    completed_at: Utc::now(),
                    permissions: Vec::new(),
                    sandbox: None,
                    projection: None,
                    changes: Vec::new(),
                    rerun: Some(RerunDescriptor {
                        argv: Some(AuditSafeArgv::from_argv(argv_owned)),
                        script_source_ref: None,
                        backend_family: "test_runner".to_string(),
                        cwd: self.workspace_root.clone(),
                        workspace_root: self.workspace_root.clone(),
                        mode: Some("auto".to_string()),
                        config_profile: None,
                        parent_run_id: None,
                    }),
                    actual_backend: None,
                    fallback: None,
                    remote_resources: None,
                },
            )
            .await
            .expect("complete run");
        manifest.run_id.as_str().to_string()
    }

    fn rerun_request(&self, session_id: Option<&str>, parent_run_id: &str) -> CoreRequest {
        CoreRequest::RunRerun {
            workspace_id: self.workspace_id.as_str().to_string(),
            parent_run_id: parent_run_id.to_string(),
            session_id: session_id.map(str::to_owned),
        }
    }

    async fn call(&self, request: CoreRequest) -> CoreResponse {
        Box::pin(self.daemon.handle_request(new_request(
            format!("req-{}", uuid::Uuid::new_v4()),
            request,
        )))
        .await
        .expect("daemon request")
    }

    async fn call_as(&self, client_id: &str, request: CoreRequest) -> CoreResponse {
        Box::pin(self.daemon.handle_request_for_client(
            new_request(format!("req-{}", uuid::Uuid::new_v4()), request),
            client_id,
        ))
        .await
        .expect("daemon client request")
    }

    async fn job_count(&self) -> usize {
        self.daemon
            .deps
            .job_store
            .list_jobs(JobStoreQuery {
                workspace_id: Some(self.workspace_id.clone()),
                ..Default::default()
            })
            .await
            .expect("list jobs")
            .len()
    }

    async fn assert_rerun_child(
        &self,
        child_job_id: &str,
        parent_run_id: &str,
        expected_session: &str,
        expected_argv: &[&str],
    ) {
        let record = self
            .daemon
            .deps
            .job_store
            .get_job(&JobId::new_unchecked(child_job_id.to_string()))
            .await
            .expect("get child job")
            .expect("child job exists");
        assert_eq!(record.workspace_id, self.workspace_id);
        assert_eq!(record.kind, JobKind::Test);
        assert_eq!(record.session_id.as_deref(), Some(expected_session));
        assert_eq!(record.relation_kind.as_deref(), Some("rerun"));
        assert_eq!(record.idempotency, IdempotencyClass::SafeRepeat);
        assert_eq!(record.retry_policy, RetryPolicy::no_retry());
        match record.payload {
            JobPayload::Test {
                argv,
                parent_run_id: parent,
                ..
            } => {
                assert_eq!(
                    parent,
                    Some(RunId::new_unchecked(parent_run_id.to_string()))
                );
                let expected: Vec<String> = expected_argv
                    .iter()
                    .map(|token| (*token).to_string())
                    .collect();
                assert_eq!(argv, expected);
            }
            other => panic!("unexpected rerun child payload: {other:?}"),
        }
    }

    fn assert_runtime_bound(&self, session_id: &str) {
        let runtime = self
            .daemon
            .sessions
            .get(session_id)
            .expect("session runtime is bound");
        assert_eq!(runtime.workspace_id, self.workspace_id);
        assert_eq!(runtime.project_id, self.project_id.as_str());
    }

    async fn register_viewer(&self, client_id: &str) {
        let team = TeamStore::new(self.pool.clone());
        let tokens = PersonalTokenStore::with_team(team.pool().clone(), team.clone());
        let record = team
            .create_principal(PrincipalKind::Human, "rerun viewer")
            .await
            .expect("create viewer principal");
        team.create_membership(&self.project_id, &record.id, ProjectRole::Viewer)
            .await
            .expect("add viewer membership");
        let (plaintext, _) = tokens
            .create_personal_token(&record.id, "rerun-device", None)
            .await
            .expect("mint viewer token");
        let principal = tokens
            .verify_for_client(&plaintext, client_id)
            .await
            .expect("verify viewer token");
        self.daemon.clients.register_with_principal(
            client_id.to_string(),
            "rerun viewer".to_string(),
            None,
            principal,
        );
    }
}

fn assert_authority_refusal(response: &CoreResponse) {
    match response {
        CoreResponse::Error { code, message } => {
            assert_eq!(code, "ineligible_authority_changed");
            assert_eq!(
                message,
                "rerun session is unavailable or does not match the selected workspace"
            );
        }
        other => panic!("expected authority refusal, got {other:?}"),
    }
}

fn accepted_child(response: &CoreResponse, workspace_id: &str, parent_run_id: &str) -> String {
    match response {
        CoreResponse::RunRerunAccepted {
            workspace_id: got_workspace,
            parent_run_id: got_parent,
            child_job_id,
        } => {
            assert_eq!(got_workspace, workspace_id);
            assert_eq!(got_parent, parent_run_id);
            assert!(!child_job_id.is_empty());
            child_job_id.clone()
        }
        other => panic!("expected accepted rerun, got {other:?}"),
    }
}

fn assert_response_hides(response: &CoreResponse, needle: &str) {
    let rendered = format!("{response:?}");
    assert!(
        !rendered.contains(needle),
        "response leaked identity {needle}: {rendered}"
    );
}

#[test]
fn run_rerun_operation_descriptor_stays_session_scoped_agent_invoke() {
    let request = CoreRequest::RunRerun {
        workspace_id: "workspace-1".to_string(),
        parent_run_id: "parent-1".to_string(),
        session_id: Some("session-1".to_string()),
    };
    let descriptor = operation_descriptor(&request);
    assert_eq!(descriptor.operation, "run_rerun");
    assert_eq!(descriptor.scope_kind, ScopeKind::ViaSession);
    assert_eq!(descriptor.capability, Some(Capability::AgentInvoke));
}

#[tokio::test(flavor = "current_thread")]
async fn locator_authorized_rerun_binds_locator_and_submits_safe_child() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let parent = fixture.seed_run(None, SAFE_ARGV, RunStatus::Complete).await;

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    let child_id = accepted_child(&response, fixture.workspace_id.as_str(), &parent);
    fixture
        .assert_rerun_child(&child_id, &parent, &locator, SAFE_ARGV)
        .await;
    fixture.assert_runtime_bound(&locator);
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 1);
}

#[tokio::test(flavor = "current_thread")]
async fn recorded_source_session_takes_precedence_over_locator() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let source = fixture.seed_session("source").await;
    assert_ne!(source, locator);
    let parent = fixture
        .seed_run(Some(&source), SAFE_ARGV, RunStatus::Complete)
        .await;

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    let child_id = accepted_child(&response, fixture.workspace_id.as_str(), &parent);
    fixture
        .assert_rerun_child(&child_id, &parent, &source, SAFE_ARGV)
        .await;
    fixture.assert_runtime_bound(&source);
    assert_eq!(fixture.state.calls(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn deleted_recorded_source_refuses_without_child_or_identity_leak() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let source = fixture.seed_session("source").await;
    let parent = fixture
        .seed_run(Some(&source), SAFE_ARGV, RunStatus::Complete)
        .await;
    SessionStore::new(fixture.pool.clone())
        .delete(&source)
        .await
        .expect("soft-delete source session");

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_response_hides(&response, &source);
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn recorded_source_bound_to_other_workspace_refuses_without_child() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let (_root, canonical, other_workspace, other_project) =
        fixture.add_other_project_workspace().await;
    let source = fixture
        .seed_session_in(&other_project, &other_workspace, &canonical, "other source")
        .await;
    let parent = fixture
        .seed_run(Some(&source), SAFE_ARGV, RunStatus::Complete)
        .await;

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_response_hides(&response, &source);
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn unresolved_recorded_source_binding_refuses_without_child() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let source = fixture.seed_session("source").await;
    let parent = fixture
        .seed_run(Some(&source), SAFE_ARGV, RunStatus::Complete)
        .await;
    sqlx::query("UPDATE session_project_binding SET status = 'unresolved' WHERE session_id = ?")
        .bind(&source)
        .execute(&fixture.pool)
        .await
        .expect("mark source binding unresolved");

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn deleted_locator_refuses_before_manifest_lookup() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let parent = fixture.seed_run(None, SAFE_ARGV, RunStatus::Complete).await;
    SessionStore::new(fixture.pool.clone())
        .delete(&locator)
        .await
        .expect("soft-delete locator session");

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_eq!(fixture.state.calls(), 0);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn locator_bound_to_other_workspace_refuses_before_manifest_lookup() {
    let fixture = Fixture::new().await;
    let (_root, canonical, other_workspace, other_project) =
        fixture.add_other_project_workspace().await;
    let other_locator = fixture
        .seed_session_in(
            &other_project,
            &other_workspace,
            &canonical,
            "other locator",
        )
        .await;
    let parent = fixture.seed_run(None, SAFE_ARGV, RunStatus::Complete).await;

    let response = fixture
        .call(fixture.rerun_request(Some(&other_locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_eq!(fixture.state.calls(), 0);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn unresolved_workspace_binding_refuses_before_manifest_lookup() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let parent = fixture.seed_run(None, SAFE_ARGV, RunStatus::Complete).await;
    sqlx::query(
        "UPDATE workspace_project_binding SET status = 'unresolved' WHERE workspace_id = ?",
    )
    .bind(fixture.workspace_id.as_str())
    .execute(&fixture.pool)
    .await
    .expect("mark workspace binding unresolved");

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_eq!(fixture.state.calls(), 0);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn missing_or_empty_locator_refuses_without_manifest_lookup() {
    let fixture = Fixture::new().await;
    let parent = fixture.seed_run(None, SAFE_ARGV, RunStatus::Complete).await;

    let missing = fixture.call(fixture.rerun_request(None, &parent)).await;
    let empty = fixture.call(fixture.rerun_request(Some(""), &parent)).await;
    assert_authority_refusal(&missing);
    assert_authority_refusal(&empty);
    assert_eq!(fixture.state.calls(), 0);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn secret_dependent_history_refuses_secret_reacquisition_required() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let parent = fixture
        .seed_run(
            Some(&locator),
            &["cargo", "test", "https://redacted@example.test/repo"],
            RunStatus::Complete,
        )
        .await;

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    match &response {
        CoreResponse::Error { code, .. } => {
            assert_eq!(code, "ineligible_secret_reacquisition_required");
        }
        other => panic!("expected secret refusal, got {other:?}"),
    }
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn locator_deleted_after_manifest_read_refuses_before_submission() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let parent = fixture.seed_run(None, SAFE_ARGV, RunStatus::Complete).await;
    *fixture
        .state
        .delete_session_on_get
        .lock()
        .expect("hook lock") = Some(locator.clone());

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn empty_recorded_source_refuses_closed() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let parent = fixture
        .seed_run(Some(""), SAFE_ARGV, RunStatus::Complete)
        .await;

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    assert_authority_refusal(&response);
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn missing_parent_run_refuses_missing_spec_after_authority_checks() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;

    let response = fixture
        .call(fixture.rerun_request(Some(&locator), "unknown-parent-run"))
        .await;
    match &response {
        CoreResponse::Error { code, message } => {
            assert_eq!(code, "ineligible_missing_spec");
            assert!(message.contains("historical run not found"));
        }
        other => panic!("expected missing spec refusal, got {other:?}"),
    }
    assert_eq!(fixture.state.calls(), 1);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn viewer_denial_precedes_manifest_read_and_does_not_leak_run_identity() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let parent = fixture.seed_run(None, SAFE_ARGV, RunStatus::Complete).await;
    fixture.register_viewer("rerun-viewer-client").await;
    let missing_id = "missing-parent-run-xyz";

    let existing = fixture
        .call_as(
            "rerun-viewer-client",
            fixture.rerun_request(Some(&locator), &parent),
        )
        .await;
    let missing = fixture
        .call_as(
            "rerun-viewer-client",
            fixture.rerun_request(Some(&locator), missing_id),
        )
        .await;

    let expected_message = format!(
        "not authorized for {} on run_rerun",
        Capability::AgentInvoke.as_str()
    );
    for response in [&existing, &missing] {
        match response {
            CoreResponse::Error { code, message } => {
                assert_eq!(code, "authorization_denied");
                assert_eq!(message, &expected_message);
            }
            other => panic!("expected authorization denial, got {other:?}"),
        }
    }
    assert_eq!(format!("{existing:?}"), format!("{missing:?}"));
    assert_response_hides(&existing, &parent);
    assert_response_hides(&missing, missing_id);
    assert_eq!(fixture.state.calls(), 0);
    assert_eq!(fixture.job_count().await, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn protocol_responses_omit_recorded_source_session_identity() {
    let fixture = Fixture::new().await;
    let locator = fixture.seed_session("locator").await;
    let source = fixture.seed_session("recorded source").await;
    let parent = fixture
        .seed_run(Some(&source), SAFE_ARGV, RunStatus::Complete)
        .await;

    let listed = fixture
        .call(CoreRequest::RunList {
            workspace_id: fixture.workspace_id.as_str().to_string(),
            query: codegg::protocol::dto::RunQueryDto {
                kinds: vec!["test".to_string()],
                statuses: Vec::new(),
                limit: 10,
                since_ms: None,
                until_ms: None,
            },
        })
        .await;
    let listed_json = serde_json::to_string(&listed).expect("serialize RunList response");
    assert!(
        listed_json.contains(&parent),
        "the seeded parent run is listed: {listed_json}"
    );
    assert!(
        !listed_json.contains(&source),
        "RunList returned the recorded source session id: {listed_json}"
    );
    assert!(
        !listed_json.contains("session_id"),
        "RunList carries a session id field: {listed_json}"
    );

    let accepted = fixture
        .call(fixture.rerun_request(Some(&locator), &parent))
        .await;
    let child_job_id = accepted_child(&accepted, fixture.workspace_id.as_str(), &parent);
    let accepted_json = serde_json::to_string(&accepted).expect("serialize rerun response");
    assert!(
        accepted_json.contains(&child_job_id),
        "the accepted response names the child job: {accepted_json}"
    );
    assert!(
        !accepted_json.contains(&source),
        "RunRerunAccepted returned the recorded source session id: {accepted_json}"
    );
    assert!(
        !accepted_json.contains(&locator),
        "RunRerunAccepted returned the locator session id: {accepted_json}"
    );
    assert!(
        !accepted_json.contains("session_id"),
        "RunRerunAccepted carries a session id field: {accepted_json}"
    );
}
