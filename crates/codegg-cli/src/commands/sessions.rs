use crate::*;

pub(crate) async fn cmd_sessions(archived: bool) -> Result<(), AppError> {
    let project_dir = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let pool = storage::init_migrated_legacy_project_store(Path::new(&project_dir)).await?;
    let store = SessionStore::new(pool);

    let sessions = if archived {
        store.list_all(&project_dir, None).await?
    } else {
        store.list(&project_dir, 50).await?
    };

    if sessions.is_empty() {
        println!("No sessions found.");
        return Ok(());
    }

    for s in sessions {
        let status = if s.time_archived.is_some() {
            "archived"
        } else if s.parent_id.is_some() {
            "fork"
        } else {
            "active"
        };
        println!(
            "{}  {}  {}  {}",
            &s.id[..8],
            s.title,
            status,
            chrono::DateTime::from_timestamp_millis(s.time_updated)
                .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_default()
        );
    }

    Ok(())
}

/// Launch a session in an isolated managed checkout.
///
/// The launch goes through the daemon, because the daemon owns the
/// durable launch record, the worktree service and the workspace
/// registry. The CLI is a client of that service, not a second
/// implementation of it.
pub(crate) async fn cmd_launch(
    project: &str,
    fork: Option<&str>,
    worktree: &str,
    base: Option<&str>,
    branch: Option<&str>,
    idempotency_key: Option<&str>,
) -> Result<(), AppError> {
    use codegg::core::instance::DaemonPaths;
    use codegg::core::transport::SocketCoreClient;
    use codegg_protocol::core::{SessionLaunchIntentDto, SessionLaunchPlacementDto};

    let placement = if worktree == "new" {
        SessionLaunchPlacementDto::NewManagedCheckout {
            base_ref: base.map(str::to_string),
            target_branch: branch.map(str::to_string),
        }
    } else {
        SessionLaunchPlacementDto::ExistingManagedWorktree {
            worktree_id: worktree.to_string(),
        }
    };
    let intent = if fork.is_some() {
        SessionLaunchIntentDto::Fork
    } else {
        SessionLaunchIntentDto::New
    };
    // The idempotency key defaults to a fresh one, so two *different*
    // launches are two different launches. A caller that wants to retry
    // must pass the same key explicitly.
    let idempotency_key = idempotency_key
        .map(str::to_string)
        .unwrap_or_else(|| format!("cli-launch-{}", uuid::Uuid::new_v4()));

    let paths = DaemonPaths::resolve_for_endpoint(None);
    let client = SocketCoreClient::connect(&paths.endpoint_uri())
        .await
        .map_err(|error| {
            AppError::Other(anyhow::anyhow!(
                "cannot reach the daemon at {}: {error}",
                paths.endpoint_uri()
            ))
        })?;
    let request = codegg::core::new_request(
        format!("cli-launch-{}", uuid::Uuid::new_v4()),
        CoreRequest::SessionLaunch {
            project_id: project.to_string(),
            intent,
            parent_session_id: fork.map(str::to_string),
            placement,
            idempotency_key,
        },
    );
    match client.request(request).await {
        Ok(CoreResponse::SessionLaunch {
            launch_id,
            session_id,
            workspace_id,
            worktree_id,
            branch,
            checkout_path,
            stage,
            converged,
        }) => {
            if converged {
                println!("launch {launch_id} already completed; converged.");
            } else {
                println!("launch {launch_id} completed at stage {stage}.");
            }
            println!("  session:   {session_id}");
            println!("  workspace: {workspace_id}");
            println!("  worktree:  {worktree_id}");
            if let Some(branch) = branch {
                println!("  branch:    {branch}");
            }
            println!("  checkout:  {checkout_path}");
            Ok(())
        }
        Ok(CoreResponse::Error { code, message }) => Err(AppError::Other(anyhow::anyhow!(
            "session launch refused ({code}): {message}"
        ))),
        Ok(other) => Err(AppError::Other(anyhow::anyhow!(
            "unexpected daemon response: {other:?}"
        ))),
        Err(error) => Err(AppError::Other(anyhow::anyhow!(
            "session launch failed: {error}"
        ))),
    }
}

pub(crate) async fn cmd_session_view(id: &str) -> Result<(), AppError> {
    let project_dir = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let pool = storage::init_migrated_legacy_project_store(Path::new(&project_dir)).await?;
    let store = SessionStore::new(pool);

    let session = store
        .get(id)
        .await?
        .ok_or_else(|| AppError::Storage(StorageError::NotFound(format!("session {}", id))))?;

    println!("Session: {}", session.title);
    println!("ID: {}", session.id);
    println!("Project: {}", session.project_id);
    println!("Directory: {}", session.directory);
    println!(
        "Status: {}",
        if session.time_archived.is_some() {
            "archived"
        } else {
            "active"
        }
    );
    if let Some(parent) = &session.parent_id {
        println!("Parent: {}", parent);
    }
    if let Some(url) = &session.share_url {
        println!("Share URL: {}", url);
    }
    println!(
        "Created: {}",
        chrono::DateTime::from_timestamp_millis(session.time_created)
            .map(|d| d.to_rfc2822())
            .unwrap_or_default()
    );
    println!(
        "Updated: {}",
        chrono::DateTime::from_timestamp_millis(session.time_updated)
            .map(|d| d.to_rfc2822())
            .unwrap_or_default()
    );

    let children = store.children(id).await?;
    if !children.is_empty() {
        println!("\nForks ({}):", children.len());
        for c in children {
            println!("  {} - {}", &c.id[..8], c.title);
        }
    }

    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SessionExport {
    pub(crate) session: Session,
    pub(crate) messages: Vec<serde_json::Value>,
    pub(crate) version: String,
}

pub(crate) async fn cmd_export(id: &str, output: Option<&str>) -> Result<(), AppError> {
    let project_dir = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let pool = storage::init_migrated_legacy_project_store(Path::new(&project_dir)).await?;
    let session_store = SessionStore::new(pool.clone());
    let message_store = codegg::session::MessageStore::new(pool);

    let session = session_store
        .get(id)
        .await?
        .ok_or_else(|| AppError::Storage(StorageError::NotFound(format!("session {}", id))))?;

    let messages = message_store
        .list(id)
        .await?
        .into_iter()
        .map(|m| serde_json::to_value(m).unwrap_or(serde_json::Value::Null))
        .collect();

    let export = SessionExport {
        session,
        messages,
        version: "1".to_string(),
    };

    let json = serde_json::to_string_pretty(&export).map_err(AppError::Json)?;

    let out_path = output
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("session-{}.json", id)));

    tokio::fs::write(&out_path, json).await?;
    println!("Exported session to {}", out_path.display());

    Ok(())
}

pub(crate) async fn cmd_import(file: &str) -> Result<(), AppError> {
    let content = tokio::fs::read_to_string(file).await?;
    let export: SessionExport = serde_json::from_str(&content).map_err(AppError::Json)?;

    let project_dir = env::current_dir()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let pool = storage::init_migrated_legacy_project_store(Path::new(&project_dir)).await?;
    let session_store = SessionStore::new(pool.clone());
    let message_store = codegg::session::MessageStore::new(pool);

    let input = codegg::session::CreateSession {
        project_id: export.session.project_id,
        directory: export.session.directory,
        title: Some(export.session.title),
        parent_id: export.session.parent_id,
        workspace_id: export.session.workspace_id,
        agent: None,
        model: None,
        tags: None,
        provider_connection_id: None,
        provider_connection_revision: None,
        model_catalog_revision: None,
        selected_model_id: None,
    };

    let created = session_store.create(input).await?;

    for msg_data in export.messages {
        message_store.create(&created.id, msg_data).await?;
    }

    println!("Imported session as {}", created.id);

    Ok(())
}

pub(crate) async fn cmd_upgrade() -> Result<(), AppError> {
    println!("Checking for updates...");
    println!("{}", upgrade::upgrade().await?);
    Ok(())
}
