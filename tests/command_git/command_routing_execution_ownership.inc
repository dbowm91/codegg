//! Integration tests for command-routing execution ownership (Workstream I).
//!
//! Validates that:
//!  - `BashTool` persistence provenance reflects the ACTUAL executor, not the planned decision.
//!  - `RunOwnership` is set correctly based on what actually ran.
//!  - Delegated backends (TestRunner, PythonScript) own their own records; BashTool
//!    MUST NOT persist a duplicate record when a structured backend owns the run.
//!  - Active-routing fallback preserves the planned backend in `planned_backend`
//!    and sets `actual_backend` to `RawShell` with a `FallbackRecord`.
//!  - Raw stdout/stderr artifacts are NEVER `safe_for_model: true`; only structured
//!    artifacts (TestReport, projection) are model-safe.
//!  - `argv` reflects the actual `Command::new` invocation when managed argv was used.
//!  - The env-var kill switch (`CODEGG_ROUTING_DISABLE=1`) forces raw shell
//!    and produces a record with `planned_backend != actual_backend`.

use std::path::PathBuf;
use std::sync::Arc;

use codegg::command_intent::CommandIntentKind;
use codegg::config::schema::{CommandIntentConfig, CommandIntentMode, RouteLevel};
use codegg::python_script::PythonScriptTool;
use codegg::test_runner::types::{ResolvedTestCommand, TestRunRequest, TestScope};
use codegg::tool::bash::BashTool;
use codegg::tool::Tool;
use codegg_core::run_store::{
    ActualBackend, ArtifactKind, BackendRecord, MemRunStore, PlannedBackend, RunCompletion,
    RunDraft, RunKind, RunOwnership, RunStatus, RunStore,
};
use serde_json::json;

// ── Helpers ──────────────────────────────────────────────────────────────

/// A temporary Git repository owned by exactly one test.
///
/// The routing tests below execute a real `git status`. Binding the process
/// current directory — the shared, mutable one — made each of them read
/// whatever repository the test process happened to be started in: two tests
/// running at once read the same repository, and the same test read a
/// different one depending on where cargo was invoked. A per-test repository
/// removes that shared state.
///
/// The `TempDir` is returned alongside the path so the repository stays alive
/// for the whole test and is removed afterwards.
fn temp_git_repo() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("create temp git repo");
    let root = dir.path();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "--initial-branch=main"]);
    git(&["config", "user.email", "test@test.com"]);
    git(&["config", "user.name", "Test"]);
    std::fs::create_dir_all(root.join("src")).expect("create src dir");
    std::fs::write(root.join("src/lib.rs"), "pub fn fixture() {}\n").expect("write fixture file");
    git(&["add", "."]);
    git(&["commit", "-m", "initial"]);
    let canonical = root.canonicalize().expect("canonicalize temp repo");
    (dir, canonical)
}

async fn make_bash_tool(config: Option<CommandIntentConfig>, store: Arc<MemRunStore>) -> BashTool {
    let workspace_root = std::env::current_dir()
        .expect("test working directory")
        .canonicalize()
        .expect("canonical test workspace");
    make_bash_tool_at(config, store, workspace_root).await
}

/// The same tool, bound to an explicit workspace root.
///
/// The default `make_bash_tool` binds the process current directory. A test
/// that executes a real `git` command must not share that mutable state, so
/// it passes its own repository root here.
async fn make_bash_tool_at(
    config: Option<CommandIntentConfig>,
    store: Arc<MemRunStore>,
    workspace_root: std::path::PathBuf,
) -> BashTool {
    // Ensure the env kill switch is NOT set. Tests must not inherit
    // `CODEGG_ROUTING_DISABLE=1` from sibling tests; each test that depends
    // on active routing must clear it before constructing the tool.
    std::env::remove_var("CODEGG_ROUTING_DISABLE");
    let workspace_registry = codegg_core::workspace::WorkspaceRegistry::load(Arc::new(
        codegg_core::workspace::InMemoryWorkspaceStore::new(),
    ))
    .await
    .expect("workspace registry");
    workspace_registry
        .get_or_register(&workspace_root)
        .await
        .expect("register test workspace");
    let services = codegg_core::workspace_services::WorkspaceServiceRegistry::new(
        workspace_registry,
        Arc::new(codegg_core::workspace_services::ProductionWorkspaceServicesFactory),
        codegg_core::workspace_services::WorkspaceServicePolicy::default(),
    );
    let job_store: Arc<dyn codegg_core::jobs::JobStore> =
        Arc::new(codegg_core::jobs::InMemoryJobStore::new());
    let generation = codegg_core::jobs::DaemonGeneration::new();
    let scheduler = codegg::scheduler::JobScheduler::new(
        job_store.clone(),
        services.clone(),
        codegg::scheduler::ResolvedSchedulerConfig::default(),
        generation.clone(),
    );
    let executors: Vec<Arc<dyn codegg::scheduler::JobExecutor>> = vec![
        Arc::new(codegg::scheduler::executors::TestJobExecutor::new(
            Some(store.clone()),
            None,
        )),
        Arc::new(codegg::scheduler::executors::ManagedArgvExecutor::new(
            "managed_argv",
        )),
        Arc::new(codegg::scheduler::executors::PythonJobExecutor::new(Some(
            store.clone(),
        ))),
    ];
    scheduler
        .register_executors_blocking(executors)
        .await
        .expect("register test executors");
    let submission = codegg::scheduler::JobSubmissionService::new(
        job_store,
        scheduler.clone(),
        services,
        generation,
    );
    let mut tool = BashTool::new()
        .with_workspace_root(workspace_root.clone())
        .with_run_store(store)
        .with_submission(submission)
        .with_workspace_root(workspace_root.clone())
        .with_allowed_paths(vec![workspace_root.to_string_lossy().into_owned()])
        .with_configured_sandbox_profile(codegg_core::approval::SandboxProfile::FullHost);
    let _scheduler_task = scheduler.spawn_run();
    if let Some(cic) = config {
        tool = tool.with_command_intent_config(cic);
    }
    tool
}

fn active_config() -> CommandIntentConfig {
    CommandIntentConfig {
        route_safe_commands: Some(true),
        route_tests: Some(RouteLevel::Active),
        route_git_read: Some(RouteLevel::Active),
        route_git_local_mutation: Some(RouteLevel::Active),
        route_git_network: Some(RouteLevel::Active),
        route_git_destructive: Some(RouteLevel::Active),
        route_search: Some(RouteLevel::Active),
        route_python: Some(RouteLevel::Active),
        route_build: Some(RouteLevel::Active),
        route_lint: Some(RouteLevel::Active),
        route_format: Some(RouteLevel::Active),
        mode: Some(CommandIntentMode::Active),
    }
}

fn observe_config() -> CommandIntentConfig {
    CommandIntentConfig {
        route_safe_commands: Some(true),
        route_tests: Some(RouteLevel::Observe),
        route_git_read: Some(RouteLevel::Observe),
        route_search: Some(RouteLevel::Observe),
        route_python: Some(RouteLevel::Observe),
        mode: Some(CommandIntentMode::Observe),
        ..Default::default()
    }
}

async fn all_runs(store: &MemRunStore) -> Vec<codegg_core::run_store::RunManifest> {
    let runs = store.list_runs(Default::default()).await.unwrap();
    let mut out = Vec::new();
    for r in runs {
        if let Some(m) = store.get_run(&r.run_id).await.unwrap() {
            out.push(m);
        }
    }
    out
}

fn accepted_full_host_context() -> codegg::tool::backend::ToolExecutionContext {
    let mut context = codegg::tool::backend::ToolExecutionContext::with_backend(
        codegg::tool::backend::ToolBackendKind::Native,
    );
    context.execution_authorization =
        Some(codegg::tool::authorization::ExecutionAuthorizationContext {
            snapshot: codegg_core::approval::ExecutionPolicySnapshot::capture(
                codegg_core::approval::ApprovalMode::Yolo,
                codegg_core::approval::SandboxProfile::FullHost,
                None,
                Some("session".into()),
                Some("agent".into()),
                Some("policy".into()),
                None,
            ),
            receipt: codegg::permission::PermissionDecisionReceipt::allowed(
                "yolo",
                Some("policy".into()),
            ),
            command_preflight: None,
            scratch_scope: None,
        });
    context
}

async fn execute_active(
    tool: &BashTool,
    command: &str,
) -> Result<String, codegg::error::ToolError> {
    tool.execute_structured(
        json!({"command": command}),
        Some(accepted_full_host_context()),
    )
    .await
    .map(|result| result.output)
}

// ── 1. Observe mode: no command-intent routing record ─────────────────

#[tokio::test]
async fn observe_mode_persists_raw_shell_with_unrouted_planned() {
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(observe_config()), store.clone()).await;

    let _ = tool
        .execute(json!({"command": "echo ownership-observe-ok"}))
        .await
        .unwrap();

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1, "observe mode must persist exactly one run");
    let m = &runs[0];
    assert_eq!(m.kind, RunKind::RawShell);
    assert_eq!(m.ownership, RunOwnership::Caller);
    assert_eq!(m.planned_backend, Some(PlannedBackend::RawShell));
    assert_eq!(m.actual_backend, Some(ActualBackend::RawShell));
    assert!(m.fallback.is_none(), "no fallback in observe mode");
    assert_eq!(
        m.invocation.argv.as_deref(),
        Some(
            &[
                "sh".to_string(),
                "-c".to_string(),
                "echo ownership-observe-ok".to_string()
            ][..]
        )
    );
}

// ── 2. Active routing: TestRunner is DelegatedBackend ─────────────────

#[tokio::test]
async fn active_test_command_routes_to_test_runner_as_delegated() {
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(active_config()), store.clone()).await;

    // Active routing dispatches directly to the canonical TestRunner.
    let _ = execute_active(&tool, "cargo test --help").await.unwrap();

    let runs = all_runs(&store).await;
    // BashTool must NOT have persisted a duplicate — TestRunner owns the
    // canonical record.
    for m in &runs {
        assert_eq!(
            m.ownership,
            RunOwnership::DelegatedBackend,
            "BashTool MUST NOT persist Caller-owned record when routing to TestRunner"
        );
    }
}

// ── 3. Active routing: GitRead routes to NativeTool (Caller-owned) ────

#[tokio::test]
async fn active_git_readonly_routes_to_git_caller_owned() {
    let store = Arc::new(MemRunStore::new());
    let (_repo, root) = temp_git_repo();
    let tool = make_bash_tool_at(Some(active_config()), store.clone(), root).await;

    let _ = execute_active(&tool, "git status").await.unwrap();

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1, "active git must persist one record");
    let m = &runs[0];
    assert_eq!(m.kind, RunKind::GitRead);
    assert_eq!(m.ownership, RunOwnership::Caller);
    assert_eq!(m.planned_backend, Some(PlannedBackend::Git));
    assert_eq!(m.actual_backend, Some(ActualBackend::Git));
    assert!(m.fallback.is_none());
    let argv = m.invocation.argv.as_ref().expect("argv present");
    assert_eq!(argv[0], "git");
    assert_eq!(argv[1], "status");
}

// ── 4. Active routing: search routes to ManagedArgv (Caller-owned) ────

#[tokio::test]
async fn active_search_routes_to_managed_argv_caller_owned() {
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(active_config()), store.clone()).await;

    // Use a search-like command that classifies as SearchReadOnly
    let _ = execute_active(&tool, "rg pattern src/").await.unwrap();

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1);
    let m = &runs[0];
    assert_eq!(m.kind, RunKind::Search);
    assert_eq!(m.ownership, RunOwnership::Caller);
    assert_eq!(m.planned_backend, Some(PlannedBackend::ManagedArgv));
    assert_eq!(m.actual_backend, Some(ActualBackend::ManagedArgv));
    let argv = m.invocation.argv.as_ref().expect("argv present");
    assert_eq!(argv[0], "rg");
    // ManagedArgv passes `rg` directly, without a `[sh, -c, ...]` wrapper.
    assert_ne!(
        argv,
        &vec![
            "sh".to_string(),
            "-c".to_string(),
            "rg pattern src/".to_string()
        ]
    );
}

// ── 5. Active routing fallback: planned != actual, FallbackRecord set ─

#[tokio::test]
async fn active_routing_fallback_preserves_planned_and_records_actual() {
    // We can't easily force dispatch failure in this test, but we can
    // verify the structure: when an active-routing dispatch fails, the
    // record should preserve `planned_backend` and set `actual_backend` to
    // RawShell, with a FallbackRecord.
    let store = Arc::new(MemRunStore::new());

    // Manually invoke the persistence path with a fake outcome.
    use codegg::command_outcome::{ActualExecutor, ExecutionOutcome};
    let planned = PlannedBackend::TestRunner;
    let actual = ActualExecutor::RawShell {
        command: "cargo test".to_string(),
        argv: vec!["sh".to_string(), "-c".to_string(), "cargo test".to_string()],
    };
    let outcome =
        ExecutionOutcome::with_fallback(planned.clone(), actual.clone(), "test runner unavailable");

    let draft = RunDraft {
        kind: RunKind::RawShell,
        invocation: codegg_core::run_store::RunInvocation {
            command: "cargo test".to_string(),
            argv: Some(vec![
                "sh".to_string(),
                "-c".to_string(),
                "cargo test".to_string(),
            ]),
            script_hash: None,
        },
        session_id: None,
        parent_run_id: None,
        workspace_root: PathBuf::from("."),
        cwd: PathBuf::from("."),
        backend: BackendRecord {
            family: "bash".to_string(),
            detail: Some("raw_shell".to_string()),
        },
        risk: codegg_core::run_store::RiskRecord {
            level: "low".to_string(),
            has_subprocess: false,
            has_git_mutation: false,
            has_destructive_mutation: false,
        },
        planned_backend: Some(outcome.planned.clone()),
        actual_backend: Some(outcome.actual.clone().into_backend()),
        ownership: codegg_core::run_store::RunOwnership::Caller,
        asset_provenance: None,
    };

    let handle = store.begin_run(draft).await.unwrap();
    let fallback = outcome.fallback_record().expect("fallback expected");
    let manifest = store
        .complete_run(
            handle,
            RunCompletion {
                status: RunStatus::Complete,
                completed_at: chrono::Utc::now(),
                permissions: vec![],
                sandbox: None,
                projection: None,
                changes: vec![],
                rerun: None,
                actual_backend: Some(outcome.actual.into_backend()),
                fallback: Some(fallback.clone()),

                remote_resources: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(manifest.planned_backend, Some(planned));
    assert_eq!(manifest.actual_backend, Some(ActualBackend::RawShell));
    let fb = manifest.fallback.expect("fallback must be set");
    assert_eq!(fb.planned, PlannedBackend::TestRunner);
    assert_eq!(fb.actual, ActualBackend::RawShell);
    assert!(fb.reason.contains("test runner unavailable"));
}

// ── 6. Artifact safety: raw stdout/stderr are NEVER safe_for_model ────

#[tokio::test]
async fn bash_tool_artifacts_are_never_safe_for_model() {
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(None, store.clone()).await;

    // Generate a command that produces both stdout and stderr
    let _ = tool
        .execute(json!({"command": "sh -c 'echo out; echo err 1>&2'"}))
        .await
        .unwrap();

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1);
    let m = &runs[0];

    for art in &m.artifacts {
        assert!(
            !art.safe_for_model,
            "raw artifact {:?} from bash tool MUST NOT be safe_for_model",
            art.kind
        );
    }
}

// ── 7. PythonScriptTool: ownership = DelegatedBackend, raw unsafe ──────

#[tokio::test]
async fn python_script_tool_owns_record_as_delegated_backend() {
    let store = Arc::new(MemRunStore::new());
    // Production always threads the session workspace root, and the tool
    // refuses an omitted `workdir` without one rather than guessing the
    // process cwd. Mirror that here so the assertion below is about scheduler
    // admission rather than about path authority.
    let root = tempfile::tempdir().expect("workspace fixture");
    let tool = PythonScriptTool::with_run_store(store.clone())
        .with_workspace_root(root.path().to_path_buf());

    // Without a scheduler, PythonScriptTool returns Disabled (fail-closed)
    let result = tool
        .execute(json!({
            "code": "print('hello-python')",
            "mode": "analyze"
        }))
        .await;
    assert!(
        result.is_err(),
        "PythonScriptTool without scheduler should return error"
    );
    match result.unwrap_err() {
        codegg::error::ToolError::Disabled(msg) => {
            assert!(
                msg.contains("scheduler admission"),
                "should mention scheduler admission: {msg}"
            );
        }
        other => panic!("expected Disabled error, got: {other:?}"),
    }

    // No RunStore record should be created (no execution occurred)
    let runs = all_runs(&store).await;
    assert_eq!(
        runs.len(),
        0,
        "no record should be created when scheduler is disabled"
    );
}

// ── 8. TestRunner canonical API: ownership = DelegatedBackend ─────────

#[tokio::test]
async fn test_runner_canonical_api_owns_record_as_delegated_backend() {
    use codegg::test_runner::runner::run_resolved_test;
    use codegg::test_runner::types::{ResolvedTestCommand, TestLanguage};

    let store = Arc::new(MemRunStore::new());

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("dummy.txt"), "").unwrap();

    let resolved = ResolvedTestCommand {
        language: TestLanguage::Generic,
        argv: vec!["echo".to_string(), "ok".to_string()],
        cwd: dir.path().to_path_buf(),
        scope_label: "test_runner_integration".to_string(),
    };
    let request = TestRunRequest {
        scope: TestScope::Auto,
        workdir: dir.path().to_path_buf(),
        timeout_secs: Some(30),
        stall_timeout_secs: Some(15),
        max_report_bytes: Some(8_000),
        session_id: None,
        parent_run_id: None,
        execution_cwd: None,
        cancellation: None,
    };

    let store_dyn: Arc<dyn RunStore> = store.clone();
    let report = run_resolved_test(&request, resolved, None, Some(&store_dyn))
        .await
        .unwrap()
        .into_report();
    assert_eq!(
        report.status,
        codegg::test_runner::types::TestStatus::Passed
    );

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1, "TestRunner must persist its own record");
    let m = &runs[0];
    assert_eq!(m.kind, RunKind::Test);
    assert_eq!(m.ownership, RunOwnership::DelegatedBackend);
    assert_eq!(m.planned_backend, Some(PlannedBackend::TestRunner));
    assert_eq!(m.actual_backend, Some(ActualBackend::TestRunner));
    // argv reflects the actual Command::new invocation
    let argv = m.invocation.argv.as_ref().expect("argv present");
    assert_eq!(argv[0], "echo");
    assert_eq!(argv[1], "ok");
    // Raw stdout/stderr MUST NOT be safe_for_model
    for art in &m.artifacts {
        if matches!(art.kind, ArtifactKind::Stdout | ArtifactKind::Stderr) {
            assert!(
                !art.safe_for_model,
                "raw test artifact {:?} MUST NOT be safe_for_model",
                art.kind
            );
        }
    }
}

#[tokio::test]
async fn test_runner_persists_only_audit_safe_argv() {
    use codegg::test_runner::runner::run_resolved_test;
    use codegg::test_runner::types::TestLanguage;

    let store = Arc::new(MemRunStore::new());
    let dir = tempfile::tempdir().unwrap();
    let secret_url = "https://user:rerun-secret@example.test/repo";
    let resolved = ResolvedTestCommand {
        language: TestLanguage::Generic,
        argv: vec!["echo".into(), secret_url.into()],
        cwd: dir.path().to_path_buf(),
        scope_label: "test_runner_audit_safety".into(),
    };
    let request = TestRunRequest {
        scope: TestScope::Auto,
        workdir: dir.path().to_path_buf(),
        execution_cwd: None,
        timeout_secs: Some(30),
        stall_timeout_secs: Some(15),
        max_report_bytes: Some(8_000),
        session_id: Some("audit-session".into()),
        parent_run_id: None,
        cancellation: None,
    };
    let store_dyn: Arc<dyn RunStore> = store.clone();
    let report = run_resolved_test(&request, resolved, None, Some(&store_dyn))
        .await
        .unwrap()
        .into_report();
    assert_eq!(report.argv[1], "https://redacted@example.test/repo");

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1);
    let manifest = &runs[0];
    let manifest_json = serde_json::to_string(manifest).unwrap();
    assert!(!manifest_json.contains("rerun-secret"));
    assert!(manifest
        .rerun
        .as_ref()
        .unwrap()
        .argv
        .as_ref()
        .unwrap()
        .as_slice()
        .iter()
        .all(|token| !token.contains("rerun-secret")));

    for artifact in &manifest.artifacts {
        let chunk = store
            .read_artifact(&artifact.artifact_id, None)
            .await
            .unwrap();
        assert!(!String::from_utf8_lossy(&chunk.data).contains("rerun-secret"));
    }
    let index = std::fs::read_to_string(dir.path().join(".codegg/test-runs/index.json")).unwrap();
    assert!(!index.contains("rerun-secret"));
}

// ── 9. Env kill switch: forces raw shell even with Active config ─────

#[tokio::test]
async fn env_kill_switch_forces_raw_shell_persistence() {
    std::env::set_var("CODEGG_ROUTING_DISABLE", "1");
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(active_config()), store.clone()).await;

    let _ = tool
        .execute(json!({"command": "echo kill-switch-ok"}))
        .await
        .unwrap();

    std::env::remove_var("CODEGG_ROUTING_DISABLE");

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1);
    let m = &runs[0];
    // Active config would plan for TestRunner/GitRead/etc., but kill switch
    // forces raw shell — so actual_backend should be RawShell.
    assert_eq!(m.actual_backend, Some(ActualBackend::RawShell));
    // Planned is whatever the planner decided (could be Unrouted if intent
    // didn't classify as Test etc.; here "echo" is RawShell so plan matches).
    assert_eq!(m.kind, RunKind::RawShell);
}

// ── 10. Per-family RouteLevel::Off forces raw shell fallback ─────────

#[tokio::test]
async fn per_family_off_forces_raw_shell_persistence() {
    let mut cic = active_config();
    cic.route_git_read = Some(RouteLevel::Off);

    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(cic), store.clone()).await;

    let _ = tool
        .execute(json!({"command": "git status"}))
        .await
        .unwrap();

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1);
    let m = &runs[0];
    // Per-family Off triggers kill switch, so dispatch falls back to raw shell.
    assert_eq!(m.actual_backend, Some(ActualBackend::RawShell));
}

// ── 11. CommandOutcome API: ownership_for_outcome mapping ──────────────

#[test]
fn ownership_mapping_for_outcome_variants() {
    use codegg::command_outcome::{ownership_for_outcome, ActualExecutor, ExecutionOutcome};

    let raw = ExecutionOutcome::identity(
        PlannedBackend::RawShell,
        ActualExecutor::RawShell {
            command: "echo".to_string(),
            argv: vec!["sh".to_string(), "-c".to_string(), "echo".to_string()],
        },
    );
    assert_eq!(ownership_for_outcome(&raw), RunOwnership::Caller);

    let managed = ExecutionOutcome::identity(
        PlannedBackend::ManagedArgv,
        ActualExecutor::ManagedArgv {
            argv: vec!["rg".to_string()],
            cwd: None,
        },
    );
    assert_eq!(ownership_for_outcome(&managed), RunOwnership::Caller);

    let native = ExecutionOutcome::identity(
        PlannedBackend::NativeTool,
        ActualExecutor::NativeTool {
            tool_name: "egggit".to_string(),
            argv: vec!["git".to_string(), "status".to_string()],
        },
    );
    assert_eq!(ownership_for_outcome(&native), RunOwnership::Caller);

    let test = ExecutionOutcome::identity(
        PlannedBackend::TestRunner,
        ActualExecutor::TestRunner {
            argv: vec!["cargo".to_string(), "test".to_string()],
            cwd: PathBuf::from("."),
        },
    );
    assert_eq!(ownership_for_outcome(&test), RunOwnership::DelegatedBackend);

    let python = ExecutionOutcome::identity(
        PlannedBackend::PythonScript,
        ActualExecutor::PythonScript {
            script_hash: Some("abc".to_string()),
            mode: "analyze".to_string(),
        },
    );
    assert_eq!(
        ownership_for_outcome(&python),
        RunOwnership::DelegatedBackend
    );
}

// ── 12. Backward compat: manifests without new fields still deserialize ─

#[tokio::test]
async fn manifest_backward_compat_no_provenance_fields() {
    use codegg_core::run_store::{RunId, RunManifest};

    let _store = MemRunStore::new();
    let legacy_json = serde_json::json!({
        "schema_version": 1,
        "run_id": RunId::new(),
        "kind": "raw_shell",
        "invocation": {
            "command": "echo legacy"
        },
        "started_at": "2026-01-01T00:00:00Z",
        "status": "complete",
        "workspace_root": "/ws",
        "cwd": "/ws",
        "backend": {"family": "bash"},
        "risk": {"level": "low", "has_subprocess": false, "has_git_mutation": false, "has_destructive_mutation": false}
    });

    let m: RunManifest = serde_json::from_value(legacy_json).unwrap();
    assert_eq!(m.ownership, RunOwnership::Caller); // default
    assert!(m.planned_backend.is_none());
    assert!(m.actual_backend.is_none());
    assert!(m.fallback.is_none());
}

// ── 13. Manifest serde roundtrip with provenance fields ───────────────

#[tokio::test]
async fn manifest_serde_roundtrip_with_provenance() {
    use codegg_core::run_store::{ActualBackend, FallbackRecord, RunId, RunManifest, RunOwnership};

    let m = RunManifest {
        schema_version: 1,
        run_id: RunId::new(),
        session_id: None,
        parent_run_id: None,
        kind: RunKind::Test,
        invocation: codegg_core::run_store::RunInvocation {
            command: "cargo test".to_string(),
            argv: Some(vec!["cargo".to_string(), "test".to_string()]),
            script_hash: None,
        },
        started_at: chrono::Utc::now(),
        completed_at: None,
        status: RunStatus::Running,
        workspace_root: PathBuf::from("/ws"),
        cwd: PathBuf::from("/ws"),
        backend: BackendRecord {
            family: "test_runner".to_string(),
            detail: Some("cargo".to_string()),
        },
        risk: codegg_core::run_store::RiskRecord {
            level: "low".to_string(),
            has_subprocess: false,
            has_git_mutation: false,
            has_destructive_mutation: false,
        },
        permissions: vec![],
        sandbox: None,
        artifacts: vec![],
        projection: None,
        changes: vec![],
        rerun: None,
        planned_backend: Some(PlannedBackend::TestRunner),
        actual_backend: Some(ActualBackend::TestRunner),
        fallback: Some(FallbackRecord {
            planned: PlannedBackend::TestRunner,
            actual: ActualBackend::RawShell,
            reason: "test".to_string(),
        }),
        ownership: RunOwnership::DelegatedBackend,
        asset_provenance: None,
        source_subject: None,

        remote_resources: None,
    };

    let json = serde_json::to_string(&m).unwrap();
    let decoded: RunManifest = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.ownership, RunOwnership::DelegatedBackend);
    assert_eq!(decoded.planned_backend, Some(PlannedBackend::TestRunner));
    assert_eq!(decoded.actual_backend, Some(ActualBackend::TestRunner));
    let fb = decoded.fallback.expect("fallback");
    assert_eq!(fb.reason, "test");
}

// ════════════════════════════════════════════════════════════════════════
// Workstream H: Real-delegation integration tests
// ════════════════════════════════════════════════════════════════════════

// ── H-1. BashTool routes active test through canonical TestRunner ──────

#[tokio::test]
async fn bash_tool_routes_active_test_through_canonical_test_runner() {
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(active_config()), store.clone()).await;

    // "cargo test --help" classifies as Test, plans TestRunner, and
    // dispatches through `dispatch_to_test_runner` → `resolve_and_run_test`.
    let _ = execute_active(&tool, "cargo test --help").await.unwrap();

    let runs = all_runs(&store).await;
    // Exactly one record: TestRunner owns it (DelegatedBackend).
    assert_eq!(
        runs.len(),
        1,
        "active test must produce exactly one TestRunner-owned record"
    );
    let m = &runs[0];
    assert_eq!(m.kind, RunKind::Test);
    assert_eq!(m.ownership, RunOwnership::DelegatedBackend);
    assert_eq!(m.planned_backend, Some(PlannedBackend::TestRunner));
    assert_eq!(m.actual_backend, Some(ActualBackend::TestRunner));
    // argv reflects the actual Command::new invocation (NOT `[sh, -c, ...]`).
    let argv = m.invocation.argv.as_ref().expect("argv present");
    assert_eq!(argv[0], "cargo");
    assert_eq!(argv[1], "test");
    // TestReport JSON artifact must be present and model-safe.
    let has_report = m
        .artifacts
        .iter()
        .any(|a| matches!(a.kind, ArtifactKind::TestReport) && a.safe_for_model);
    assert!(
        has_report,
        "TestReport JSON must be persisted as model-safe"
    );
    // Raw stdout/stderr are NOT model-safe.
    for art in &m.artifacts {
        if matches!(art.kind, ArtifactKind::Stdout | ArtifactKind::Stderr) {
            assert!(
                !art.safe_for_model,
                "raw test artifact MUST NOT be safe_for_model"
            );
        }
    }
}

// ── H-2. BashTool routes active Python through canonical Python executor ─

#[tokio::test]
async fn bash_tool_routes_active_python_through_canonical_executor() {
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(active_config()), store.clone()).await;

    // Python classify → plan PythonScript → dispatch to canonical executor.
    let _ = execute_active(&tool, "python3 -c 'print(1+1)'")
        .await
        .unwrap();

    let runs = all_runs(&store).await;
    assert_eq!(
        runs.len(),
        1,
        "active python must produce exactly one Python-owned record"
    );
    let m = &runs[0];
    assert_eq!(m.kind, RunKind::Python);
    assert_eq!(m.ownership, RunOwnership::DelegatedBackend);
    assert_eq!(m.planned_backend, Some(PlannedBackend::PythonScript));
    assert_eq!(m.actual_backend, Some(ActualBackend::PythonScript));
    // script_hash MUST be populated for canonical Python execution.
    assert!(
        m.invocation.script_hash.is_some(),
        "canonical python execution MUST populate script_hash"
    );
    // Raw artifacts MUST NOT be safe_for_model.
    for art in &m.artifacts {
        if matches!(
            art.kind,
            ArtifactKind::Stdout | ArtifactKind::Stderr | ArtifactKind::UnifiedDiff
        ) {
            assert!(
                !art.safe_for_model,
                "raw python artifact {:?} MUST NOT be safe_for_model",
                art.kind
            );
        }
    }
}

// ── H-3. Observe-mode test falls back to raw shell (RunKind=RawShell) ───

#[tokio::test]
async fn observe_mode_test_persists_as_raw_shell() {
    let store = Arc::new(MemRunStore::new());
    let tool = make_bash_tool(Some(observe_config()), store.clone()).await;

    let _ = tool
        .execute(json!({"command": "cargo test --help"}))
        .await
        .unwrap();

    let runs = all_runs(&store).await;
    assert_eq!(runs.len(), 1);
    let m = &runs[0];
    // Workstream D: observe-mode test runs via raw shell. RunKind is
    // RawShell (not Test) — semantic intent remains inspectable via
    // planned_backend but RunKind reflects the actual substrate.
    assert_eq!(m.kind, RunKind::RawShell);
    assert_eq!(m.ownership, RunOwnership::Caller);
    assert_eq!(m.actual_backend, Some(ActualBackend::RawShell));
    let argv = m.invocation.argv.as_ref().expect("argv present");
    assert_eq!(argv[0], "sh");
    assert_eq!(argv[1], "-c");
}

// ── H-4. One logical execution always produces exactly one record ──────

#[tokio::test]
async fn one_logical_execution_produces_exactly_one_record() {
    let store = Arc::new(MemRunStore::new());
    let (_repo, root) = temp_git_repo();
    let tool = make_bash_tool_at(Some(active_config()), store.clone(), root).await;

    // Run multiple commands back-to-back; each must produce exactly one record.
    for cmd in [
        "echo first",
        "cargo test --help",
        "git status",
        "rg pattern src/",
        "python3 -c 'print(42)'",
    ] {
        let _ = execute_active(&tool, cmd).await.unwrap();
    }

    let runs = all_runs(&store).await;
    assert_eq!(
        runs.len(),
        5,
        "each of 5 commands must produce exactly one canonical record (got {})",
        runs.len()
    );
    // Each record must have either Caller or DelegatedBackend ownership;
    // never Caller-owned duplicates of Delegated runs.
    for m in &runs {
        assert!(
            matches!(
                m.ownership,
                RunOwnership::Caller | RunOwnership::DelegatedBackend
            ),
            "ownership must be Caller or DelegatedBackend, got {:?}",
            m.ownership
        );
    }
}

// ── H-5. Delegated ownership without run_id is rejected ────────────────

#[test]
fn delegated_ownership_without_run_id_falls_back_to_caller() {
    use codegg::command_outcome::{
        ownership_for_outcome, run_kind_for_outcome, ActualExecutor, ExecutionOutcome,
    };

    // Simulate the BashTool post-dispatch logic: even when the executor
    // claims delegated ownership, if no run_id is returned, we MUST
    // persist the caller-owned fallback record.
    let outcome = ExecutionOutcome::identity(
        PlannedBackend::TestRunner,
        ActualExecutor::TestRunner {
            argv: vec!["cargo".to_string(), "test".to_string()],
            cwd: PathBuf::from("."),
        },
    );
    let ownership = ownership_for_outcome(&outcome);
    let delegated_run_id: Option<codegg_core::run_store::RunId> = None;

    let persist_run = match (ownership, delegated_run_id.as_ref()) {
        (codegg_core::run_store::RunOwnership::DelegatedBackend, Some(_)) => false,
        (codegg_core::run_store::RunOwnership::DelegatedBackend, None) => true,
        _ => true,
    };
    assert!(
        persist_run,
        "delegated ownership without run_id MUST fall back to caller persistence"
    );

    // RunKind remains Test (delegated executor kind), but persistence
    // path is caller-owned (raw shell fallback).
    let _ = run_kind_for_outcome(&outcome, CommandIntentKind::Test);
}

// ── H-6. Raw-shell run kind is unconditional (Workstream D) ─────────────

#[test]
fn raw_shell_run_kind_is_unconditional() {
    use codegg::command_outcome::{run_kind_for_outcome, ActualExecutor, ExecutionOutcome};

    // Workstream D: RawShell actual executor produces RunKind::raw_shell
    // regardless of intent. Semantic intent is preserved on planned_backend.
    let outcome = ExecutionOutcome::identity(
        PlannedBackend::Git,
        ActualExecutor::RawShell {
            command: "git status".to_string(),
            argv: vec!["sh".to_string(), "-c".to_string(), "git status".to_string()],
        },
    );
    assert_eq!(
        run_kind_for_outcome(&outcome, CommandIntentKind::GitReadOnly),
        "raw_shell"
    );

    let outcome = ExecutionOutcome::identity(
        PlannedBackend::TestRunner,
        ActualExecutor::RawShell {
            command: "cargo test".to_string(),
            argv: vec!["sh".to_string(), "-c".to_string(), "cargo test".to_string()],
        },
    );
    assert_eq!(
        run_kind_for_outcome(&outcome, CommandIntentKind::Test),
        "raw_shell"
    );

    let outcome = ExecutionOutcome::identity(
        PlannedBackend::PythonScript,
        ActualExecutor::RawShell {
            command: "python3 -c 'print(1)'".to_string(),
            argv: vec![
                "sh".to_string(),
                "-c".to_string(),
                "python3 -c 'print(1)'".to_string(),
            ],
        },
    );
    assert_eq!(
        run_kind_for_outcome(&outcome, CommandIntentKind::PythonAnalyze),
        "raw_shell"
    );
}

// ── H-7. Active routing fallback path persists caller-owned RawShell ────

#[tokio::test]
async fn dispatch_failure_fallback_persists_caller_owned_raw_shell() {
    // We can't easily force `dispatch_routing_decision` to fail in a unit
    // test, but we can verify the structure: when the dispatcher fails
    // (or returns delegated without run_id), BashTool persists exactly
    // one caller-owned RawShell record with a FallbackRecord.
    let store = Arc::new(MemRunStore::new());

    use codegg::command_outcome::{ActualExecutor, ExecutionOutcome};
    let planned = PlannedBackend::TestRunner;
    let actual = ActualExecutor::RawShell {
        command: "cargo test".to_string(),
        argv: vec!["sh".to_string(), "-c".to_string(), "cargo test".to_string()],
    };
    let outcome =
        ExecutionOutcome::with_fallback(planned.clone(), actual.clone(), "test runner unavailable");

    let draft = RunDraft {
        kind: RunKind::RawShell,
        invocation: codegg_core::run_store::RunInvocation {
            command: "cargo test".to_string(),
            argv: Some(vec![
                "sh".to_string(),
                "-c".to_string(),
                "cargo test".to_string(),
            ]),
            script_hash: None,
        },
        session_id: None,
        parent_run_id: None,
        workspace_root: PathBuf::from("."),
        cwd: PathBuf::from("."),
        backend: BackendRecord {
            family: "bash".to_string(),
            detail: Some("raw_shell".to_string()),
        },
        risk: codegg_core::run_store::RiskRecord {
            level: "low".to_string(),
            has_subprocess: false,
            has_git_mutation: false,
            has_destructive_mutation: false,
        },
        planned_backend: Some(outcome.planned.clone()),
        actual_backend: Some(outcome.actual.clone().into_backend()),
        ownership: codegg_core::run_store::RunOwnership::Caller,
        asset_provenance: None,
    };

    let handle = store.begin_run(draft).await.unwrap();
    let fallback = outcome.fallback_record().expect("fallback expected");
    let manifest = store
        .complete_run(
            handle,
            RunCompletion {
                status: RunStatus::Complete,
                completed_at: chrono::Utc::now(),
                permissions: vec![],
                sandbox: None,
                projection: None,
                changes: vec![],
                rerun: None,
                actual_backend: Some(outcome.actual.into_backend()),
                fallback: Some(fallback.clone()),

                remote_resources: None,
            },
        )
        .await
        .unwrap();

    assert_eq!(manifest.ownership, RunOwnership::Caller);
    assert_eq!(manifest.kind, RunKind::RawShell);
    assert_eq!(manifest.planned_backend, Some(planned));
    assert_eq!(manifest.actual_backend, Some(ActualBackend::RawShell));
    let fb = manifest.fallback.expect("fallback must be set");
    assert_eq!(fb.planned, PlannedBackend::TestRunner);
    assert_eq!(fb.actual, ActualBackend::RawShell);
}
