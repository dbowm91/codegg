//! Repositories-panel daemon surface: projection, pins, repository removal and
//! restore, bounded directory browsing, and new-session resolution (ADR-0103).

use std::process::Command;

use codegg::core::daemon::CoreDaemon;
use codegg::core::new_request;
use codegg::protocol::core::{CoreRequest, CoreResponse};
use codegg::protocol::dto::ProjectRegisterRequestDto;

async fn test_pool() -> sqlx::SqlitePool {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:")
        .await
        .expect("in-memory pool");
    codegg_core::session::schema::migrate(&pool)
        .await
        .expect("migrate test pool");
    pool
}

async fn call(daemon: &CoreDaemon, request_id: &str, request: CoreRequest) -> CoreResponse {
    daemon
        .handle_request(new_request(request_id.to_owned(), request))
        .await
        .expect("daemon handles request")
}

fn error_code(response: &CoreResponse) -> String {
    match response {
        CoreResponse::Error { code, .. } => code.clone(),
        other => panic!("expected an error response, got {other:?}"),
    }
}

async fn register_repo(daemon: &CoreDaemon, root: &std::path::Path) -> (String, String) {
    let root_text = root.to_string_lossy().into_owned();
    let workspace_id = match call(
        daemon,
        "repos-workspace",
        CoreRequest::WorkspaceRegister { root: root_text },
    )
    .await
    {
        CoreResponse::WorkspaceSnapshot { workspace } => workspace.workspace_id,
        other => panic!("workspace registration failed: {other:?}"),
    };
    let display_name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let project_id = match call(
        daemon,
        "repos-project",
        CoreRequest::ProjectRegister {
            request: ProjectRegisterRequestDto {
                workspace_id: workspace_id.clone(),
                display_name,
                description: None,
                tags: Vec::new(),
                repository_id: None,
                source: "repos-panel-test".to_owned(),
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

async fn create_session(
    daemon: &CoreDaemon,
    request_id: &str,
    root: &std::path::Path,
    project_id: &str,
    workspace_id: &str,
    title: &str,
) -> String {
    match call(
        daemon,
        request_id,
        CoreRequest::SessionCreate {
            directory: root.to_string_lossy().into_owned(),
            title: Some(title.to_string()),
            project_id: Some(project_id.to_string()),
            workspace_id: Some(workspace_id.to_string()),
            origin: codegg::protocol::core::SessionOrigin::Explicit,
        },
    )
    .await
    {
        CoreResponse::Session { session } => session.id,
        other => panic!("session create failed: {other:?}"),
    }
}

fn snapshot(response: CoreResponse) -> codegg::protocol::dto::ReposPanelSnapshotDto {
    match response {
        CoreResponse::ReposPanelSnapshot { snapshot } => snapshot,
        other => panic!("expected repos snapshot, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn repos_snapshot_pins_labels_and_unpins_back_into_repository() {
    let daemon = CoreDaemon::new(Some(test_pool().await), None, None);
    let root = tempfile::tempdir().expect("repo root");
    let (project_id, workspace_id) = register_repo(&daemon, root.path()).await;
    let first = create_session(
        &daemon,
        "s1",
        root.path(),
        &project_id,
        &workspace_id,
        "One",
    )
    .await;
    let second = create_session(
        &daemon,
        "s2",
        root.path(),
        &project_id,
        &workspace_id,
        "Two",
    )
    .await;
    let third = create_session(
        &daemon,
        "s3",
        root.path(),
        &project_id,
        &workspace_id,
        "Three",
    )
    .await;

    let initial = snapshot(call(&daemon, "query-1", CoreRequest::ReposPanelQuery).await);
    assert!(initial.generation >= 1);
    assert!(initial.pinned.is_empty());
    assert_eq!(initial.repositories.len(), 1);
    let repo = &initial.repositories[0];
    assert_eq!(repo.project_id, project_id);
    let expected_label = root
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(repo.label, expected_label);
    assert_eq!(repo.sessions.len(), 3);
    for session in &repo.sessions {
        assert!(!session.pinned);
        assert_eq!(
            session.activity.state,
            codegg::protocol::dto::SessionActivityStateDto::Open
        );
    }
    let visible: Vec<&str> = repo
        .sessions
        .iter()
        .map(|row| row.session_id.as_str())
        .collect();
    assert!(visible.contains(&first.as_str()));
    assert!(visible.contains(&second.as_str()));
    assert!(visible.contains(&third.as_str()));

    // Pin the second session, then the first; labels follow stack order.
    let pinned = snapshot(
        call(
            &daemon,
            "pin-second",
            CoreRequest::ReposPinToggle {
                session_id: second.clone(),
            },
        )
        .await,
    );
    assert_eq!(pinned.pinned.len(), 1);
    assert_eq!(pinned.pinned[0].label.as_deref(), Some("1"));
    assert_eq!(pinned.pinned[0].session.session_id, second);
    assert_eq!(pinned.repositories[0].sessions.len(), 2);
    assert!(pinned.repositories[0]
        .sessions
        .iter()
        .all(|row| row.session_id != second));

    let pinned_two = snapshot(
        call(
            &daemon,
            "pin-first",
            CoreRequest::ReposPinToggle {
                session_id: first.clone(),
            },
        )
        .await,
    );
    assert_eq!(pinned_two.pinned.len(), 2);
    assert_eq!(pinned_two.pinned[0].label.as_deref(), Some("1"));
    assert_eq!(pinned_two.pinned[0].session.session_id, second);
    assert_eq!(pinned_two.pinned[1].label.as_deref(), Some("2"));
    assert_eq!(pinned_two.pinned[1].session.session_id, first);

    // Unpinning the first row compacts the second to label 1 and moves the
    // unpinned row back into its repository group.
    let unpinned = snapshot(
        call(
            &daemon,
            "unpin-second",
            CoreRequest::ReposPinToggle {
                session_id: second.clone(),
            },
        )
        .await,
    );
    assert_eq!(unpinned.pinned.len(), 1);
    assert_eq!(unpinned.pinned[0].label.as_deref(), Some("1"));
    assert_eq!(unpinned.pinned[0].session.session_id, first);
    assert_eq!(unpinned.repositories[0].sessions.len(), 2);
    assert!(unpinned.repositories[0]
        .sessions
        .iter()
        .any(|row| row.session_id == second));

    let missing = call(
        &daemon,
        "pin-missing",
        CoreRequest::ReposPinToggle {
            session_id: "missing-session".to_string(),
        },
    )
    .await;
    assert_eq!(error_code(&missing), "repos_session_not_found");
}

#[tokio::test(flavor = "current_thread")]
async fn repos_remove_and_re_register_restore_removed_sessions_only() {
    let daemon = CoreDaemon::new(Some(test_pool().await), None, None);
    let root = tempfile::tempdir().expect("repo root");
    let (project_id, workspace_id) = register_repo(&daemon, root.path()).await;
    let kept = create_session(
        &daemon,
        "kept",
        root.path(),
        &project_id,
        &workspace_id,
        "Kept",
    )
    .await;
    let user_archived = create_session(
        &daemon,
        "user-archived",
        root.path(),
        &project_id,
        &workspace_id,
        "Archived",
    )
    .await;
    snapshot(
        call(
            &daemon,
            "pin-kept",
            CoreRequest::ReposPinToggle {
                session_id: kept.clone(),
            },
        )
        .await,
    );
    let archived = call(
        &daemon,
        "archive-user",
        CoreRequest::SessionArchive {
            session_id: user_archived.clone(),
            unarchive: false,
        },
    )
    .await;
    assert!(matches!(archived, CoreResponse::Ack));

    let removed = snapshot(
        call(
            &daemon,
            "remove-repo",
            CoreRequest::ReposProjectRemove {
                project_id: project_id.clone(),
            },
        )
        .await,
    );
    assert!(removed.repositories.is_empty());
    assert!(removed.pinned.is_empty());

    let removed_options = call(
        &daemon,
        "removed-options",
        CoreRequest::ReposNewSessionOptions {
            project_id: project_id.clone(),
        },
    )
    .await;
    assert_eq!(error_code(&removed_options), "repos_project_archived");
    let removed_start = call(
        &daemon,
        "removed-start",
        CoreRequest::ReposNewSessionStart {
            project_id: project_id.clone(),
            worktree_kind: "local".to_string(),
            worktree_id: None,
            base_branch: None,
            target_branch: None,
            idempotency_key: None,
        },
    )
    .await;
    assert_eq!(error_code(&removed_start), "repos_project_archived");

    let unknown_remove = call(
        &daemon,
        "remove-unknown",
        CoreRequest::ReposProjectRemove {
            project_id: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await;
    assert_eq!(error_code(&unknown_remove), "repos_project_not_found");
    let malformed_remove = call(
        &daemon,
        "remove-malformed",
        CoreRequest::ReposProjectRemove {
            project_id: "/tmp/not-a-project".to_string(),
        },
    )
    .await;
    assert_eq!(error_code(&malformed_remove), "invalid_project_id");

    // Re-registering the same workspace reactivates the project and restores
    // the project-removal session and its pin, leaving the user archive hidden.
    let restored_registration = call(
        &daemon,
        "restore-project",
        CoreRequest::ProjectRegister {
            request: ProjectRegisterRequestDto {
                workspace_id: workspace_id.clone(),
                display_name: "restored".to_string(),
                description: None,
                tags: Vec::new(),
                repository_id: None,
                source: "repos-panel-restore".to_owned(),
            },
        },
    )
    .await;
    assert!(
        matches!(
            restored_registration,
            CoreResponse::ProjectRegistered { .. }
        ),
        "restore registration failed: {restored_registration:?}"
    );
    let restored = snapshot(call(&daemon, "query-restored", CoreRequest::ReposPanelQuery).await);
    assert_eq!(restored.repositories.len(), 1);
    // The restored session is still pinned, so it is visible only in the
    // Pinned section; the user-archived session stays hidden everywhere.
    assert!(restored.repositories[0].sessions.is_empty());
    assert_eq!(restored.pinned.len(), 1);
    assert_eq!(restored.pinned[0].session.session_id, kept);
    assert_eq!(restored.pinned[0].label.as_deref(), Some("1"));
    assert!(restored
        .pinned
        .iter()
        .all(|row| row.session.session_id != user_archived));
}

#[tokio::test(flavor = "current_thread")]
async fn repos_directory_browse_and_create_return_typed_errors() {
    let daemon = CoreDaemon::new(Some(test_pool().await), None, None);
    let root = tempfile::tempdir().expect("dir root");
    std::fs::create_dir(root.path().join("alpha")).expect("alpha");
    std::fs::write(root.path().join("beta.txt"), "x").expect("beta");
    let root_text = root
        .path()
        .canonicalize()
        .expect("canonical")
        .to_string_lossy()
        .into_owned();

    let listing = match call(
        &daemon,
        "list-root",
        CoreRequest::ReposDirectoryList {
            path: Some(root_text.clone()),
            host_id: None,
        },
    )
    .await
    {
        CoreResponse::ReposDirectoryList { listing } => listing,
        other => panic!("expected listing, got {other:?}"),
    };
    assert!(listing.host_id.is_none());
    assert_eq!(listing.path, root_text);
    assert!(listing.parent.is_some());
    let entries: Vec<(String, bool)> = listing
        .entries
        .iter()
        .map(|entry| (entry.name.clone(), entry.is_dir))
        .collect();
    assert_eq!(
        entries,
        vec![("alpha".to_string(), true), ("beta.txt".to_string(), false)]
    );

    let created = call(
        &daemon,
        "mkdir",
        CoreRequest::ReposDirectoryCreate {
            parent: root_text.clone(),
            name: "created-dir".to_string(),
            host_id: None,
        },
    )
    .await;
    match created {
        CoreResponse::ReposDirectoryCreated { entry } => {
            assert_eq!(entry.name, "created-dir");
            assert!(entry.is_dir);
            assert!(std::path::Path::new(&entry.path).is_dir());
        }
        other => panic!("expected created directory, got {other:?}"),
    }
    let duplicate = call(
        &daemon,
        "mkdir-again",
        CoreRequest::ReposDirectoryCreate {
            parent: root_text.clone(),
            name: "created-dir".to_string(),
            host_id: None,
        },
    )
    .await;
    assert_eq!(error_code(&duplicate), "repos_directory_exists");
    let invalid_name = call(
        &daemon,
        "mkdir-invalid",
        CoreRequest::ReposDirectoryCreate {
            parent: root_text.clone(),
            name: "a/b".to_string(),
            host_id: None,
        },
    )
    .await;
    assert_eq!(error_code(&invalid_name), "repos_directory_invalid_name");
    let missing = call(
        &daemon,
        "list-missing",
        CoreRequest::ReposDirectoryList {
            path: Some(root.path().join("missing").to_string_lossy().into_owned()),
            host_id: None,
        },
    )
    .await;
    assert_eq!(error_code(&missing), "repos_directory_not_found");
    let not_dir = call(
        &daemon,
        "list-file",
        CoreRequest::ReposDirectoryList {
            path: Some(root.path().join("beta.txt").to_string_lossy().into_owned()),
            host_id: None,
        },
    )
    .await;
    assert_eq!(error_code(&not_dir), "repos_directory_not_a_directory");
    let relative = call(
        &daemon,
        "list-relative",
        CoreRequest::ReposDirectoryList {
            path: Some("relative/path".to_string()),
            host_id: None,
        },
    )
    .await;
    assert_eq!(error_code(&relative), "repos_directory_invalid_path");
}

fn run_git(dir: &std::path::Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.email=repos-panel@example.test",
            "-c",
            "user.name=Repos Panel Test",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test(flavor = "current_thread")]
async fn repos_new_session_options_resolve_branches_and_start_local_session() {
    let daemon = CoreDaemon::new(Some(test_pool().await), None, None);
    let root = tempfile::tempdir().expect("git root");
    run_git(root.path(), &["init", "-b", "main"]);
    run_git(root.path(), &["commit", "--allow-empty", "-m", "init"]);
    let (project_id, _workspace_id) = register_repo(&daemon, root.path()).await;

    let options = match call(
        &daemon,
        "options",
        CoreRequest::ReposNewSessionOptions {
            project_id: project_id.clone(),
        },
    )
    .await
    {
        CoreResponse::ReposNewSessionOptions { options } => options,
        other => panic!("expected options, got {other:?}"),
    };
    assert_eq!(options.project_id, project_id);
    assert_eq!(
        options.repo_label,
        root.path().file_name().unwrap().to_string_lossy()
    );
    assert_eq!(options.default_worktree_kind, "new");
    assert_eq!(options.default_branch.as_deref(), Some("main"));
    let worktree_kinds: Vec<&str> = options
        .worktrees
        .iter()
        .map(|option| option.kind.as_str())
        .collect();
    assert_eq!(worktree_kinds[0], "local");
    assert_eq!(worktree_kinds[1], "new");
    assert_eq!(options.worktrees[0].label, "Local root");
    assert_eq!(options.worktrees[0].current_branch.as_deref(), Some("main"));
    let main_branch = options
        .branches
        .iter()
        .find(|branch| branch.name == "main")
        .expect("main branch option");
    assert!(main_branch.is_current);
    assert!(options
        .branches
        .last()
        .is_some_and(|branch| branch.is_new_branch));

    let started = call(
        &daemon,
        "start-local",
        CoreRequest::ReposNewSessionStart {
            project_id: project_id.clone(),
            worktree_kind: "local".to_string(),
            worktree_id: None,
            base_branch: None,
            target_branch: None,
            idempotency_key: None,
        },
    )
    .await;
    let session_id = match started {
        CoreResponse::Session { session } => {
            assert_eq!(session.project_id, project_id);
            session.id
        }
        other => panic!("expected started session, got {other:?}"),
    };
    let after = snapshot(call(&daemon, "query-after-start", CoreRequest::ReposPanelQuery).await);
    assert!(after.repositories[0]
        .sessions
        .iter()
        .any(|row| row.session_id == session_id));

    let invalid_kind = call(
        &daemon,
        "start-invalid-kind",
        CoreRequest::ReposNewSessionStart {
            project_id: project_id.clone(),
            worktree_kind: "sideways".to_string(),
            worktree_id: None,
            base_branch: None,
            target_branch: None,
            idempotency_key: None,
        },
    )
    .await;
    assert_eq!(error_code(&invalid_kind), "repos_invalid_worktree_kind");
    let missing_worktree = call(
        &daemon,
        "start-missing-worktree",
        CoreRequest::ReposNewSessionStart {
            project_id: project_id.clone(),
            worktree_kind: "existing".to_string(),
            worktree_id: None,
            base_branch: None,
            target_branch: None,
            idempotency_key: None,
        },
    )
    .await;
    assert_eq!(error_code(&missing_worktree), "repos_worktree_required");
    let unknown_project = call(
        &daemon,
        "options-unknown",
        CoreRequest::ReposNewSessionOptions {
            project_id: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await;
    assert_eq!(error_code(&unknown_project), "repos_project_not_found");
}
