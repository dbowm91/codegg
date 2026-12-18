//! Daemon-owned workspace file mutations and bounded undo/redo history
//! (ADR-0101).
//!
//! These tests drive the real daemon dispatch
//! (`handle_request_for_client` or `handle_request`) through the exact
//! `WorkspaceFileMutation`/`WorkspaceFileUndo`/`WorkspaceFileRedo`
//! requests the files panel issues. They prove:
//!
//! - create file, create directory (single non-recursive level) and same-parent
//!   rename execute on the daemon host and answer with workspace-relative paths;
//! - containment refusals (blank, absolute, traversal, backslash, `.git`,
//!   symlink escape, missing parent, collision) leave the filesystem unchanged;
//! - undo/redo round-trip rename entries, refuse conflicts without corrupting
//!   the stacks, clear the redo branch on a new mutation, and start empty after
//!   a daemon restart;
//! - a reserved checkout refuses the mutation before its first effect and
//!   records a durable, path-redacted `checkout_writer_refusal` audit row;
//! - successful mutations are audited as `file_mutate` without absolute paths.

use super::common::checkout_reservation::ReservedCheckout;
use codegg::core::daemon::CoreDaemon;
use codegg::core::new_request;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::dto::ProjectRegisterRequestDto;
use codegg::protocol::workspace_files::{
    WorkspaceFileMutationOutcomeDto, WorkspaceFileMutationRequestDto,
    WorkspaceFileMutationResultDto, WorkspaceFileOperationDto, WorkspaceFileRedoRequestDto,
    WorkspaceFileUndoRequestDto,
};
use codegg_core::transport_auth::AuthenticatedPrincipal;
use std::path::{Path, PathBuf};
use std::time::Duration;

const TUI_CLIENT: &str = "codegg-tui";

struct TempWorkspace {
    path: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "codegg-m002-{label}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&path).expect("create workspace temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

async fn test_pool() -> sqlx::SqlitePool {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;
    let name = format!("m002_{}", uuid::Uuid::new_v4().simple());
    let url = format!("file:{name}?mode=memory&cache=shared");
    let opts = SqliteConnectOptions::from_str(&url)
        .expect("valid sqlite options")
        .create_if_missing(true)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(opts)
        .await
        .expect("connect test pool");
    codegg_core::session::schema::migrate(&pool)
        .await
        .expect("migrate test pool");
    pool
}

fn local_daemon(pool: sqlx::SqlitePool) -> CoreDaemon {
    let daemon = CoreDaemon::new(Some(pool), None, None);
    daemon.clients.register_with_principal(
        TUI_CLIENT.to_owned(),
        TUI_CLIENT.to_owned(),
        None,
        AuthenticatedPrincipal::local_owner(TUI_CLIENT),
    );
    daemon
}

async fn call(daemon: &CoreDaemon, request_id: &str, request: CoreRequest) -> CoreResponse {
    Box::pin(
        daemon.handle_request_for_client(new_request(request_id.to_owned(), request), TUI_CLIENT),
    )
    .await
    .expect("daemon handles request")
}

async fn bootstrap_project(daemon: &CoreDaemon, root: &Path, name: &str) -> (String, String) {
    let workspace_id = match call(
        daemon,
        &format!("{name}-workspace"),
        CoreRequest::WorkspaceRegister {
            root: root.to_string_lossy().into_owned(),
        },
    )
    .await
    {
        CoreResponse::WorkspaceSnapshot { workspace } => workspace.workspace_id,
        other => panic!("workspace registration failed: {other:?}"),
    };
    let project_id = match call(
        daemon,
        &format!("{name}-project"),
        CoreRequest::ProjectRegister {
            request: ProjectRegisterRequestDto {
                workspace_id: workspace_id.clone(),
                display_name: name.to_owned(),
                description: None,
                tags: Vec::new(),
                repository_id: None,
                source: "m002-test".to_owned(),
            },
        },
    )
    .await
    {
        CoreResponse::ProjectRegistered { project } => project.project_id,
        other => panic!("project registration failed: {other:?}"),
    };
    (project_id, workspace_id)
}

fn mutation_request(
    project_id: &str,
    workspace_id: &str,
    request_id: &str,
    operation: WorkspaceFileOperationDto,
) -> CoreRequest {
    CoreRequest::WorkspaceFileMutation {
        request: WorkspaceFileMutationRequestDto {
            project_id: project_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            session_id: None,
            request_id: request_id.to_owned(),
            operation,
        },
    }
}

fn undo_request(project_id: &str, workspace_id: &str, request_id: &str) -> CoreRequest {
    CoreRequest::WorkspaceFileUndo {
        request: WorkspaceFileUndoRequestDto {
            project_id: project_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            session_id: None,
            request_id: request_id.to_owned(),
        },
    }
}

fn redo_request(project_id: &str, workspace_id: &str, request_id: &str) -> CoreRequest {
    CoreRequest::WorkspaceFileRedo {
        request: WorkspaceFileRedoRequestDto {
            project_id: project_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            session_id: None,
            request_id: request_id.to_owned(),
        },
    }
}

fn result_of(response: CoreResponse) -> WorkspaceFileMutationResultDto {
    match response {
        CoreResponse::WorkspaceFileMutationResult { result } => result,
        other => panic!("expected a workspace file mutation result, got {other:?}"),
    }
}

async fn create_file_result(
    daemon: &CoreDaemon,
    project_id: &str,
    workspace_id: &str,
    request_id: &str,
    relative_path: &str,
) -> WorkspaceFileMutationResultDto {
    result_of(
        call(
            daemon,
            request_id,
            mutation_request(
                project_id,
                workspace_id,
                request_id,
                WorkspaceFileOperationDto::CreateFile {
                    relative_path: relative_path.to_owned(),
                },
            ),
        )
        .await,
    )
}

async fn rename_result(
    daemon: &CoreDaemon,
    project_id: &str,
    workspace_id: &str,
    request_id: &str,
    from: &str,
    to: &str,
) -> WorkspaceFileMutationResultDto {
    result_of(
        call(
            daemon,
            request_id,
            mutation_request(
                project_id,
                workspace_id,
                request_id,
                WorkspaceFileOperationDto::Rename {
                    from: from.to_owned(),
                    to: to.to_owned(),
                },
            ),
        )
        .await,
    )
}

#[tokio::test]
async fn workspace_file_mutation_creates_renames_and_undoes_through_daemon() {
    let pool = test_pool().await;
    let daemon = local_daemon(pool.clone());
    let temp = TempWorkspace::new("lifecycle");
    let root = temp.path();
    let (project_id, workspace_id) = bootstrap_project(&daemon, root, "lifecycle").await;

    let created = result_of(
        call(
            &daemon,
            "create-file",
            mutation_request(
                &project_id,
                &workspace_id,
                "create-file",
                WorkspaceFileOperationDto::CreateFile {
                    relative_path: "notes.txt".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(created.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    assert_eq!(created.path.as_deref(), Some("notes.txt"));
    assert!(created.operation.is_some());
    assert!(!created.undo_available);
    assert!(root.join("notes.txt").is_file());
    let encoded = serde_json::to_string(&created).expect("serialize result");
    assert!(
        !encoded.contains(root.to_string_lossy().as_ref()),
        "a result must never carry the absolute workspace root: {encoded}"
    );

    let directory = result_of(
        call(
            &daemon,
            "create-dir",
            mutation_request(
                &project_id,
                &workspace_id,
                "create-dir",
                WorkspaceFileOperationDto::CreateDirectory {
                    relative_path: "src".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(
        directory.outcome,
        WorkspaceFileMutationOutcomeDto::Completed
    );
    assert!(root.join("src").is_dir());

    let nested = result_of(
        call(
            &daemon,
            "create-nested",
            mutation_request(
                &project_id,
                &workspace_id,
                "create-nested",
                WorkspaceFileOperationDto::CreateFile {
                    relative_path: "src/lib.rs".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(nested.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    assert!(root.join("src/lib.rs").is_file());

    let renamed = result_of(
        call(
            &daemon,
            "rename",
            mutation_request(
                &project_id,
                &workspace_id,
                "rename",
                WorkspaceFileOperationDto::Rename {
                    from: "src/lib.rs".to_owned(),
                    to: "main.rs".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(renamed.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    assert_eq!(renamed.path.as_deref(), Some("src/main.rs"));
    assert!(renamed.undo_available);
    assert!(!renamed.redo_available);
    assert!(root.join("src/main.rs").is_file());
    assert!(!root.join("src/lib.rs").exists());

    let undone = result_of(
        call(
            &daemon,
            "undo",
            undo_request(&project_id, &workspace_id, "undo"),
        )
        .await,
    );
    assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    assert_eq!(undone.path.as_deref(), Some("src/lib.rs"));
    assert!(!undone.undo_available);
    assert!(undone.redo_available);
    assert!(root.join("src/lib.rs").is_file());
    assert!(!root.join("src/main.rs").exists());

    let redone = result_of(
        call(
            &daemon,
            "redo",
            redo_request(&project_id, &workspace_id, "redo"),
        )
        .await,
    );
    assert_eq!(redone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    assert_eq!(redone.path.as_deref(), Some("src/main.rs"));
    assert!(redone.undo_available);
    assert!(!redone.redo_available);
    assert!(root.join("src/main.rs").is_file());

    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT action, metadata_json FROM audit_event WHERE action = 'file_mutate'",
    )
    .fetch_all(&pool)
    .await
    .expect("read the audit trail");
    assert!(
        rows.iter()
            .any(|(_, metadata)| metadata.contains("workspace_file_mutation")),
        "the mutation must be audited with its operation: {rows:?}"
    );
    for (_, metadata) in &rows {
        assert!(
            !metadata.contains(root.to_string_lossy().as_ref()),
            "audit metadata must not disclose the workspace root: {metadata}"
        );
    }
}

#[tokio::test]
async fn workspace_file_mutation_refuses_escapes_collisions_and_missing_parents() {
    let pool = test_pool().await;
    let daemon = local_daemon(pool);
    let temp = TempWorkspace::new("refusals");
    let root = temp.path();
    let outside = TempWorkspace::new("refusals-outside");
    let (project_id, workspace_id) = bootstrap_project(&daemon, root, "refusals").await;
    std::fs::write(root.join("existing.txt"), "keep me").expect("seed existing file");
    std::fs::create_dir(root.join(".git")).expect("seed git directory");
    std::os::unix::fs::symlink(outside.path(), root.join("escape")).expect("seed symlink");

    let collision = create_file_result(
        &daemon,
        &project_id,
        &workspace_id,
        "collision",
        "existing.txt",
    )
    .await;
    assert_eq!(
        collision.outcome,
        WorkspaceFileMutationOutcomeDto::AlreadyExists
    );
    assert_eq!(collision.path.as_deref(), Some("existing.txt"));
    assert_eq!(
        std::fs::read_to_string(root.join("existing.txt")).expect("existing file readable"),
        "keep me"
    );
    let missing_parent = create_file_result(
        &daemon,
        &project_id,
        &workspace_id,
        "missing-parent",
        "missing/child.txt",
    )
    .await;
    assert_eq!(
        missing_parent.outcome,
        WorkspaceFileMutationOutcomeDto::NotFound
    );
    assert!(missing_parent.message.is_some());
    for (label, path) in [
        ("blank", ""),
        ("absolute", "/etc/passwd"),
        ("traversal", "../outside.txt"),
        ("dot-component", "./notes.txt"),
        ("backslash", "src\\win.txt"),
        ("git", ".git/config"),
        ("git-case", ".GIT/config"),
        ("control", "a\tb.txt"),
    ] {
        let result = create_file_result(&daemon, &project_id, &workspace_id, label, path).await;
        assert_eq!(
            result.outcome,
            WorkspaceFileMutationOutcomeDto::Refused,
            "{label}: {result:?}"
        );
        assert!(!result.undo_available);
        assert!(!result.redo_available);
        assert!(
            result.path.is_none(),
            "a syntactically invalid path must not be echoed back: {result:?}"
        );
        assert!(
            !serde_json::to_string(&result)
                .expect("serialize refusal")
                .contains("/etc/passwd"),
            "the refusal must not echo an absolute path"
        );
    }
    let escape = create_file_result(
        &daemon,
        &project_id,
        &workspace_id,
        "symlink-escape",
        "escape/pwn.txt",
    )
    .await;
    assert_eq!(escape.outcome, WorkspaceFileMutationOutcomeDto::Refused);
    assert!(!outside.path().join("pwn.txt").exists());
    assert!(!root.join("missing").exists());

    for bad_name in ["", "   ", ".", "..", "a/b", "a\\b", ".git", " leading"] {
        let result = rename_result(
            &daemon,
            &project_id,
            &workspace_id,
            "rename-refusal",
            "existing.txt",
            bad_name,
        )
        .await;
        assert_eq!(
            result.outcome,
            WorkspaceFileMutationOutcomeDto::Refused,
            "{bad_name:?}"
        );
        assert!(root.join("existing.txt").is_file());
    }
    let unchanged = rename_result(
        &daemon,
        &project_id,
        &workspace_id,
        "rename-unchanged",
        "existing.txt",
        "existing.txt",
    )
    .await;
    assert_eq!(unchanged.outcome, WorkspaceFileMutationOutcomeDto::Refused);
    let unsupported = result_of(
        call(
            &daemon,
            "unsupported",
            mutation_request(
                &project_id,
                &workspace_id,
                "unsupported",
                WorkspaceFileOperationDto::Duplicate {
                    from: "existing.txt".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(
        unsupported.outcome,
        WorkspaceFileMutationOutcomeDto::Unsupported
    );
    assert!(root.join("existing.txt").is_file());
    assert!(!root.join("existing copy.txt").exists());
}

#[tokio::test]
async fn workspace_file_undo_redo_refuses_conflicts_clears_redo_and_restarts_empty() {
    let pool = test_pool().await;
    let daemon = local_daemon(pool.clone());
    let temp = TempWorkspace::new("history");
    let root = temp.path();
    let (project_id, workspace_id) = bootstrap_project(&daemon, root, "history").await;
    std::fs::write(root.join("a.txt"), "a").expect("seed a.txt");

    let first = result_of(
        call(
            &daemon,
            "rename-1",
            mutation_request(
                &project_id,
                &workspace_id,
                "rename-1",
                WorkspaceFileOperationDto::Rename {
                    from: "a.txt".to_owned(),
                    to: "b.txt".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(first.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    let second = result_of(
        call(
            &daemon,
            "rename-2",
            mutation_request(
                &project_id,
                &workspace_id,
                "rename-2",
                WorkspaceFileOperationDto::Rename {
                    from: "b.txt".to_owned(),
                    to: "c.txt".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(second.outcome, WorkspaceFileMutationOutcomeDto::Completed);

    // A recreated original path refuses undo without corrupting the stacks.
    std::fs::write(root.join("b.txt"), "conflict").expect("seed conflict file");
    let conflict = result_of(
        call(
            &daemon,
            "undo-conflict",
            undo_request(&project_id, &workspace_id, "undo-conflict"),
        )
        .await,
    );
    assert_eq!(conflict.outcome, WorkspaceFileMutationOutcomeDto::Refused);
    assert!(conflict.undo_available);
    assert!(!conflict.redo_available);
    assert!(root.join("b.txt").is_file());
    assert!(root.join("c.txt").is_file());

    std::fs::remove_file(root.join("b.txt")).expect("remove conflict file");
    let undone = result_of(
        call(
            &daemon,
            "undo-1",
            undo_request(&project_id, &workspace_id, "undo-1"),
        )
        .await,
    );
    assert_eq!(undone.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    assert_eq!(undone.path.as_deref(), Some("b.txt"));
    assert!(undone.undo_available);
    assert!(undone.redo_available);
    assert!(root.join("b.txt").is_file());
    assert!(!root.join("c.txt").exists());

    // A new mutation clears the redo branch.
    let created = result_of(
        call(
            &daemon,
            "create-clear",
            mutation_request(
                &project_id,
                &workspace_id,
                "create-clear",
                WorkspaceFileOperationDto::CreateFile {
                    relative_path: "new.txt".to_owned(),
                },
            ),
        )
        .await,
    );
    assert_eq!(created.outcome, WorkspaceFileMutationOutcomeDto::Completed);
    assert!(!created.redo_available);
    let nothing = result_of(
        call(
            &daemon,
            "redo-cleared",
            redo_request(&project_id, &workspace_id, "redo-cleared"),
        )
        .await,
    );
    assert_eq!(nothing.outcome, WorkspaceFileMutationOutcomeDto::Refused);
    assert_eq!(nothing.message.as_deref(), Some("nothing to redo"));

    // A restarted daemon has an empty journal; the files stay as they are.
    let restarted = local_daemon(pool);
    let stale = result_of(
        call(
            &restarted,
            "undo-restart",
            undo_request(&project_id, &workspace_id, "undo-restart"),
        )
        .await,
    );
    assert_eq!(stale.outcome, WorkspaceFileMutationOutcomeDto::Refused);
    assert_eq!(stale.message.as_deref(), Some("nothing to undo"));
    assert!(root.join("b.txt").is_file());
    assert!(root.join("new.txt").is_file());

    // Archiving the workspace drops its journal.
    let archived = call(
        &daemon,
        "archive",
        CoreRequest::WorkspaceArchive {
            workspace_id: workspace_id.clone(),
        },
    )
    .await;
    assert!(
        matches!(archived, CoreResponse::Ack),
        "archive: {archived:?}"
    );
    let cleared = result_of(
        call(
            &daemon,
            "undo-after-archive",
            undo_request(&project_id, &workspace_id, "undo-after-archive"),
        )
        .await,
    );
    assert_ne!(
        cleared.outcome,
        WorkspaceFileMutationOutcomeDto::Completed,
        "archiving must clear the journal: {cleared:?}"
    );
    assert!(root.join("b.txt").is_file());
}

#[tokio::test]
async fn workspace_file_mutation_into_reserved_checkout_is_refused_with_durable_audit() {
    let fixture = ReservedCheckout::build().await;
    let target = fixture.checkout.path().join("blocked.txt");

    let response = fixture
        .call(mutation_request(
            &fixture.project_id,
            &fixture.workspace_id,
            "reserved-mutation",
            WorkspaceFileOperationDto::CreateFile {
                relative_path: "blocked.txt".to_owned(),
            },
        ))
        .await;
    fixture.assert_conflict(&response);
    assert!(
        !target.exists(),
        "a refused mutation must not leave the file behind"
    );

    let undo_response = fixture
        .call(undo_request(
            &fixture.project_id,
            &fixture.workspace_id,
            "reserved-undo",
        ))
        .await;
    fixture.assert_conflict(&undo_response);

    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT action, metadata_json FROM audit_event WHERE action = 'checkout_writer_refusal'",
    )
    .fetch_all(&fixture.pool)
    .await
    .expect("read the audit trail");
    assert_eq!(
        rows.len(),
        2,
        "each refused writer leaves one durable refusal row: {rows:?}"
    );
    for (action, metadata) in &rows {
        assert_eq!(action, "checkout_writer_refusal");
        assert!(
            metadata.contains("workspace_file_mutation"),
            "the refusal must name the sink: {metadata}"
        );
        assert!(
            !metadata.contains(fixture.checkout.path().to_string_lossy().as_ref()),
            "the refusal must not disclose the checkout path: {metadata}"
        );
    }
}
