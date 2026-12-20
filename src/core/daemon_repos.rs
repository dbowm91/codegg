//! Daemon-owned repositories panel: projection, pin stack, repository removal,
//! daemon-mediated local directory browsing and new-session option resolution
//! (ADR-0103; implementation plan RP001).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use codegg_core::project_catalog::ProjectCatalog;
use codegg_core::session::store::{SessionStore, ARCHIVE_CAUSE_USER};
use codegg_node_protocol::{
    DirectoryCreateParams, DirectoryCreateResult, DirectoryListParams, DirectoryListResult,
    ErrorClass as NodeErrorClass, Method as NodeMethod,
};
use codegg_protocol::core::{
    CoreRequest, CoreResponse, SessionLaunchIntentDto, SessionLaunchPlacementDto,
};
use codegg_protocol::dto::{
    repos_pin_label, PanelSessionRowDto, PinnedSessionRowDto, RepoBranchOptionDto, RepoGroupDto,
    RepoKindDto, RepoWorktreeOptionDto, ReposDirectoryEntryDto, ReposDirectoryListDto,
    ReposNewSessionOptionsDto, ReposPanelSnapshotDto, SessionActivityDto,
};
use codegg_protocol::git::{GitReadOperationDto, GitReadResultDto};
use sqlx::Row;

use crate::remote::NodeClientError;

/// Maximum entries returned by one directory listing.
pub const MAX_REPOS_DIRECTORY_ENTRIES: usize = 500;
/// Maximum accepted path length for directory requests.
pub const MAX_REPOS_DIRECTORY_PATH_BYTES: usize = 4096;
/// Maximum accepted single-component directory name length.
pub const MAX_REPOS_DIRECTORY_NAME_BYTES: usize = 255;
/// Per-request deadline for node directory browse/create RPCs.
const REMOTE_DIRECTORY_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum returned repositories / pinned rows in one snapshot.
pub const MAX_REPOS_PANEL_SESSIONS: usize = 2000;

fn repos_error(code: &str, message: impl Into<String>) -> CoreResponse {
    CoreResponse::Error {
        code: code.to_string(),
        message: message.into(),
    }
}

/// Where one active project's repository group lives in the snapshot.
#[derive(Debug, Clone)]
enum RepoGroupSlot {
    Local(usize),
    Remote { host_id: String, index: usize },
}

/// One session row assembled from the durable session table before activity is
/// attached.
#[derive(Debug, Clone)]
struct SessionRowData {
    session_id: String,
    project_id: String,
    workspace_id: Option<String>,
    title: String,
    directory: String,
    updated_at: i64,
}

impl SessionRowData {
    fn into_dto(
        self,
        pinned: bool,
        pin_order: Option<u32>,
        pin_label: Option<String>,
        activity: SessionActivityDto,
    ) -> PanelSessionRowDto {
        PanelSessionRowDto {
            session_id: self.session_id,
            title: self.title,
            project_id: self.project_id,
            workspace_id: self.workspace_id,
            directory: self.directory,
            updated_at: self.updated_at,
            pinned,
            pin_order,
            pin_label,
            activity,
        }
    }
}

impl crate::core::daemon::CoreDaemon {
    /// Route one repositories-panel request.
    pub(crate) async fn handle_repos_request(
        &self,
        request: CoreRequest,
        request_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, crate::error::AppError> {
        match request {
            CoreRequest::ReposPanelQuery => match self.repos_panel_snapshot().await {
                Ok(snapshot) => Ok(CoreResponse::ReposPanelSnapshot { snapshot }),
                Err(error) => Ok(repos_error("repos_panel_query_failed", error)),
            },
            CoreRequest::ReposPinToggle { session_id } => {
                let Some(pool) = self.pool.clone() else {
                    return Ok(repos_error(
                        "repos_panel_unavailable",
                        "repositories panel requires a database pool",
                    ));
                };
                let store = SessionStore::new(pool);
                match store.toggle_pin(&session_id).await {
                    Ok(state) => {
                        self.emit_repos_audit(
                            authority,
                            authz_decision,
                            request_id,
                            "repos.pin",
                            if state.pinned { "pin" } else { "unpin" },
                            None,
                            Some(&session_id),
                            None,
                        )
                        .await;
                        match self.repos_panel_snapshot().await {
                            Ok(snapshot) => Ok(CoreResponse::ReposPanelSnapshot { snapshot }),
                            Err(error) => Ok(repos_error("repos_panel_query_failed", error)),
                        }
                    }
                    Err(codegg_core::error::StorageError::NotFound(_)) => {
                        Ok(repos_error("repos_session_not_found", "session not found"))
                    }
                    Err(error) => Ok(repos_error("repos_pin_failed", error.to_string())),
                }
            }
            CoreRequest::ReposProjectRemove { project_id } => {
                let project_id = match codegg_core::identity::ProjectId::parse(&project_id) {
                    Ok(id) => id,
                    Err(error) => return Ok(repos_error("invalid_project_id", error.to_string())),
                };
                let Some(pool) = self.pool.clone() else {
                    return Ok(repos_error(
                        "project_catalog_unavailable",
                        "repository removal requires a catalog",
                    ));
                };
                let catalog = ProjectCatalog::new(pool);
                match catalog
                    .remove_project_for_panel(&project_id, "repos_panel")
                    .await
                {
                    Ok(result) => {
                        let project =
                            codegg_core::protocol_conversions::project_catalog_record_to_dto(
                                &result.project,
                            );
                        // Hidden sessions must not keep running turns or parked
                        // waiters after the repository leaves the panel.
                        for session_id in &result.archived_session_ids {
                            self.cancel_and_evict_session_runtime(session_id).await;
                        }
                        self.event_log
                            .publish(
                                None,
                                None,
                                codegg_protocol::core::CoreEvent::ProjectArchived {
                                    project_id: project.project_id.clone(),
                                    project,
                                },
                            )
                            .await;
                        self.emit_repos_audit(
                            authority,
                            authz_decision,
                            request_id,
                            "repos.project.remove",
                            if result.archived_session_ids.is_empty() {
                                "noop"
                            } else {
                                "archived"
                            },
                            Some(&project_id),
                            None,
                            None,
                        )
                        .await;
                        match self.repos_panel_snapshot().await {
                            Ok(snapshot) => Ok(CoreResponse::ReposPanelSnapshot { snapshot }),
                            Err(error) => Ok(repos_error("repos_panel_query_failed", error)),
                        }
                    }
                    Err(error) => Ok(repos_error(
                        if matches!(
                            error,
                            codegg_core::project_catalog::CatalogError::NotFound(_)
                        ) {
                            "repos_project_not_found"
                        } else {
                            "repos_project_remove_failed"
                        },
                        error.to_string(),
                    )),
                }
            }
            CoreRequest::ReposDirectoryList { path, host_id } => {
                if let Some(host_id) = host_id {
                    return match self.remote_directory_list(&host_id, path.as_deref()).await {
                        Ok(listing) => Ok(CoreResponse::ReposDirectoryList { listing }),
                        Err((code, message)) => Ok(repos_error(&code, message)),
                    };
                }
                let home = match local_home_dir() {
                    Some(home) => home,
                    None => {
                        return Ok(repos_error(
                            "repos_directory_home_unavailable",
                            "local home directory is unavailable",
                        ))
                    }
                };
                let target = match resolve_local_directory_input(path.as_deref(), &home) {
                    Ok(path) => path,
                    Err((code, message)) => return Ok(repos_error(&code, message)),
                };
                match list_local_directory(&target).await {
                    Ok(listing) => Ok(CoreResponse::ReposDirectoryList { listing }),
                    Err((code, message)) => Ok(repos_error(&code, message)),
                }
            }
            CoreRequest::ReposDirectoryCreate {
                parent,
                name,
                host_id,
            } => {
                if let Some(host_id) = host_id {
                    let entry = match self.remote_directory_create(&host_id, &parent, &name).await {
                        Ok(entry) => entry,
                        Err((code, message)) => return Ok(repos_error(&code, message)),
                    };
                    self.emit_repos_audit(
                        authority,
                        authz_decision,
                        request_id,
                        "repos.directory.create",
                        "created",
                        None,
                        None,
                        Some(&host_id),
                    )
                    .await;
                    return Ok(CoreResponse::ReposDirectoryCreated { entry });
                }
                let home = match local_home_dir() {
                    Some(home) => home,
                    None => {
                        return Ok(repos_error(
                            "repos_directory_home_unavailable",
                            "local home directory is unavailable",
                        ))
                    }
                };
                let parent = match resolve_local_directory_input(Some(&parent), &home) {
                    Ok(path) => path,
                    Err((code, message)) => return Ok(repos_error(&code, message)),
                };
                let entry = match create_local_directory(&parent, &name).await {
                    Ok(entry) => entry,
                    Err((code, message)) => return Ok(repos_error(&code, message)),
                };
                self.emit_repos_audit(
                    authority,
                    authz_decision,
                    request_id,
                    "repos.directory.create",
                    "created",
                    None,
                    None,
                    None,
                )
                .await;
                Ok(CoreResponse::ReposDirectoryCreated { entry })
            }
            CoreRequest::ReposNewSessionOptions { project_id } => {
                match self.repos_new_session_options(&project_id).await {
                    Ok(options) => Ok(CoreResponse::ReposNewSessionOptions { options }),
                    Err((code, message)) => Ok(repos_error(&code, message)),
                }
            }
            CoreRequest::ReposNewSessionStart {
                project_id,
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
                idempotency_key,
            } => {
                self.repos_new_session_start(
                    &project_id,
                    &worktree_kind,
                    worktree_id.as_deref(),
                    base_branch.as_deref(),
                    target_branch.as_deref(),
                    idempotency_key.as_deref(),
                    authority,
                    authz_decision,
                )
                .await
            }
            _ => Ok(repos_error(
                "repos_request_unsupported",
                "unsupported repositories panel request",
            )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    async fn emit_repos_audit(
        &self,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
        request_id: &str,
        operation: &str,
        outcome: &str,
        project_id: Option<&codegg_core::identity::ProjectId>,
        session_id: Option<&str>,
        host_id: Option<&str>,
    ) {
        let provenance = codegg_core::authorization::audit_provenance(authz_decision);
        let mut audit = codegg_core::audit::AuditEventBuilder::new(
            codegg_core::audit::AuditAction::ConfigChange,
            authority.principal(),
            &provenance,
        )
        .with_correlation(request_id)
        .with_metadata("repos.operation", operation)
        .with_metadata("repos.outcome", outcome)
        .with_metadata("decision.id", provenance.decision_id())
        .with_metadata("decision.outcome", "allow");
        if let Some(project_id) = project_id {
            audit = audit.with_project(project_id.clone());
        }
        if let Some(host_id) = host_id {
            audit = audit.with_metadata("remote.host_id", host_id);
        }
        let builder = if let Some(session_id) = session_id {
            audit.with_session(session_id.to_string())
        } else {
            audit
        };
        self.audit_emitter().emit(builder).await;
    }

    /// Build one bounded repositories-panel snapshot (ADR-0103 D1/D2/D6).
    pub(crate) async fn repos_panel_snapshot(&self) -> Result<ReposPanelSnapshotDto, String> {
        let generation = self
            .repos_panel_generation
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        let Some(pool) = self.pool.clone() else {
            return Ok(ReposPanelSnapshotDto {
                generation,
                ..Default::default()
            });
        };

        // Active remote hosts first: remote projects are grouped under their
        // host and hidden while that host is tombstoned, while local projects
        // stay in the top-level repository list (RP003).
        let mut remote_hosts = self.remote_hosts.panel_groups().await.unwrap_or_default();
        let active_host_ids: HashSet<String> = remote_hosts
            .iter()
            .map(|host| host.host_id.clone())
            .collect();

        // Active projects with their primary workspace binding.
        let project_rows = sqlx::query(
            r#"SELECT lp.id AS project_id, w.id AS workspace_id, w.canonical_root AS canonical_root,
                      w.target_kind AS target_kind, w.host_ref AS host_ref
               FROM logical_project lp
               JOIN workspace_project_binding b ON b.project_id = lp.id
               JOIN workspace w ON w.id = b.workspace_id
               WHERE lp.archived_at IS NULL
               ORDER BY lp.id ASC, b.time_created ASC, w.id ASC"#,
        )
        .fetch_all(&pool)
        .await
        .map_err(|error| error.to_string())?;

        let mut groups: Vec<RepoGroupDto> = Vec::new();
        let mut remote_groups: HashMap<String, Vec<RepoGroupDto>> = HashMap::new();
        let mut group_slots: HashMap<String, RepoGroupSlot> = HashMap::new();
        let mut seen_projects: HashSet<String> = HashSet::new();
        let mut group_total = 0usize;
        for row in &project_rows {
            let project_id: String = row.try_get("project_id").map_err(|e| e.to_string())?;
            if !seen_projects.insert(project_id.clone()) {
                continue;
            }
            let workspace_id: Option<String> =
                row.try_get("workspace_id").map_err(|e| e.to_string())?;
            let root: Option<String> = row.try_get("canonical_root").map_err(|e| e.to_string())?;
            let target_kind: String = row.try_get("target_kind").map_err(|e| e.to_string())?;
            let host_ref: String = row.try_get("host_ref").map_err(|e| e.to_string())?;
            let (Some(workspace_id), Some(root)) = (workspace_id, root) else {
                continue;
            };
            if target_kind == "ssh" {
                if !active_host_ids.contains(&host_ref) {
                    continue;
                }
                let host_id = host_ref;
                let repos = remote_groups.entry(host_id.clone()).or_default();
                let index = repos.len();
                repos.push(RepoGroupDto {
                    project_id: project_id.clone(),
                    label: repo_label_for_root(&root),
                    root,
                    root_workspace_id: Some(workspace_id),
                    kind: RepoKindDto::Remote,
                    remote_host_id: Some(host_id.clone()),
                    sessions: Vec::new(),
                });
                group_slots.insert(project_id, RepoGroupSlot::Remote { host_id, index });
                group_total += 1;
            } else {
                let label = repo_label_for_root(&root);
                let index = groups.len();
                groups.push(RepoGroupDto {
                    project_id: project_id.clone(),
                    label,
                    root,
                    root_workspace_id: Some(workspace_id),
                    kind: RepoKindDto::Local,
                    remote_host_id: None,
                    sessions: Vec::new(),
                });
                group_slots.insert(project_id, RepoGroupSlot::Local(index));
                group_total += 1;
            }
            if group_total >= MAX_REPOS_PANEL_SESSIONS {
                break;
            }
        }

        // Visible sessions of active projects, newest-updated first.
        let session_rows = sqlx::query(
            r#"SELECT s.id AS session_id, b.project_id AS project_id, s.workspace_id AS workspace_id,
                      s.title AS title, s.directory AS directory, s.time_updated AS time_updated
               FROM session s
               JOIN session_project_binding b ON b.session_id = s.id AND b.status = 'resolved'
               JOIN logical_project lp ON lp.id = b.project_id
               WHERE s.time_deleted IS NULL AND s.time_archived IS NULL AND lp.archived_at IS NULL
               ORDER BY s.time_updated DESC, s.id DESC
               LIMIT ?"#,
        )
        .bind(MAX_REPOS_PANEL_SESSIONS as i64)
        .fetch_all(&pool)
        .await
        .map_err(|error| error.to_string())?;

        let mut sessions_by_id: HashMap<String, SessionRowData> = HashMap::new();
        let mut ordered_sessions: Vec<SessionRowData> = Vec::new();
        for row in session_rows {
            let data = SessionRowData {
                session_id: row.try_get("session_id").map_err(|e| e.to_string())?,
                project_id: row.try_get("project_id").map_err(|e| e.to_string())?,
                workspace_id: row.try_get("workspace_id").map_err(|e| e.to_string())?,
                title: row.try_get("title").map_err(|e| e.to_string())?,
                directory: row.try_get("directory").map_err(|e| e.to_string())?,
                updated_at: row.try_get("time_updated").map_err(|e| e.to_string())?,
            };
            sessions_by_id.insert(data.session_id.clone(), data.clone());
            ordered_sessions.push(data);
        }

        // Visible pins in stack order (archived/deleted sessions stay hidden
        // but keep their relative order in the pin table).
        let pin_rows = sqlx::query(
            r#"SELECT p.session_id AS session_id, p.pin_order AS pin_order
               FROM session_pin p
               JOIN session s ON s.id = p.session_id
               JOIN session_project_binding b ON b.session_id = s.id AND b.status = 'resolved'
               JOIN logical_project lp ON lp.id = b.project_id
               WHERE s.time_deleted IS NULL AND s.time_archived IS NULL AND lp.archived_at IS NULL
               ORDER BY p.pin_order ASC"#,
        )
        .fetch_all(&pool)
        .await
        .map_err(|error| error.to_string())?;

        let mut pin_labels: HashMap<String, String> = HashMap::new();
        let mut pin_orders: HashMap<String, u32> = HashMap::new();
        let mut pinned: Vec<PinnedSessionRowDto> = Vec::new();
        for row in pin_rows {
            let session_id: String = row.try_get("session_id").map_err(|e| e.to_string())?;
            let pin_order: i64 = row.try_get("pin_order").map_err(|e| e.to_string())?;
            let Some(data) = sessions_by_id.get(&session_id).cloned() else {
                continue;
            };
            // Pins of a remote project whose host is tombstoned stay hidden
            // with its repository group; the pin row itself is preserved.
            if !group_slots.contains_key(&data.project_id) {
                continue;
            }
            let ordinal = pinned.len();
            if ordinal >= REPOS_PIN_ORDINAL_LIMIT {
                break;
            }
            let label = repos_pin_label(ordinal).map(str::to_string);
            if let Some(label) = &label {
                pin_labels.insert(session_id.clone(), label.clone());
            }
            pin_orders.insert(session_id.clone(), pin_order.max(0) as u32);
            let activity = self.session_activity_dto(&session_id);
            let row = data.into_dto(true, Some(pin_order.max(0) as u32), label.clone(), activity);
            pinned.push(PinnedSessionRowDto {
                ordinal: ordinal as u32,
                label,
                session: row,
            });
        }

        for data in ordered_sessions {
            let Some(slot) = group_slots.get(&data.project_id).cloned() else {
                continue;
            };
            // A pinned session is rendered once in the Pinned section; it
            // returns to its repository group when unpinned (ADR-0103 D2).
            if pin_orders.contains_key(&data.session_id) {
                continue;
            }
            let activity = self.session_activity_dto(&data.session_id);
            let dto = data.into_dto(false, None, None, activity);
            match slot {
                RepoGroupSlot::Local(index) => groups[index].sessions.push(dto),
                RepoGroupSlot::Remote { host_id, index } => {
                    if let Some(repo) = remote_groups
                        .get_mut(&host_id)
                        .and_then(|repos| repos.get_mut(index))
                    {
                        repo.sessions.push(dto);
                    }
                }
            }
        }

        // Stable alphabetical repository order by label (case-insensitive),
        // within the local list and within each remote host.
        let sort_groups = |groups: &mut Vec<RepoGroupDto>| {
            groups.sort_by(|a, b| {
                a.label
                    .to_lowercase()
                    .cmp(&b.label.to_lowercase())
                    .then_with(|| a.project_id.cmp(&b.project_id))
            });
        };
        sort_groups(&mut groups);
        for repos in remote_groups.values_mut() {
            sort_groups(repos);
        }
        for host in &mut remote_hosts {
            if let Some(repos) = remote_groups.remove(&host.host_id) {
                host.repos = repos;
            }
        }

        Ok(ReposPanelSnapshotDto {
            generation,
            pinned,
            repositories: groups,
            remote_hosts,
        })
    }

    /// Live activity DTO for one session, overlaying the current runtime's
    /// running subagent count.
    pub(crate) fn session_activity_dto(&self, session_id: &str) -> SessionActivityDto {
        let active_subagents = self
            .sessions
            .get(session_id)
            .map(|runtime| runtime.active_subagent_count.load(Ordering::Relaxed) as u32)
            .unwrap_or(0);
        self.repos_activity.snapshot(session_id, active_subagents)
    }

    async fn repos_new_session_options(
        &self,
        raw_project_id: &str,
    ) -> Result<ReposNewSessionOptionsDto, (String, String)> {
        let project_id = codegg_core::identity::ProjectId::parse(raw_project_id)
            .map_err(|error| ("invalid_project_id".to_string(), error.to_string()))?;
        let Some(pool) = self.pool.clone() else {
            return Err((
                "project_catalog_unavailable".to_string(),
                "new-session options require a catalog".to_string(),
            ));
        };
        let catalog = ProjectCatalog::new(pool.clone());
        let record = catalog.get_project(&project_id).await.map_err(|error| {
            let code = if matches!(
                error,
                codegg_core::project_catalog::CatalogError::NotFound(_)
            ) {
                "repos_project_not_found"
            } else {
                "repos_new_session_options_failed"
            };
            (code.to_string(), error.to_string())
        })?;
        if record.is_archived() {
            return Err((
                "repos_project_archived".to_string(),
                "repository is removed from the panel".to_string(),
            ));
        }

        let binding = sqlx::query(
            r#"SELECT b.workspace_id AS workspace_id, w.canonical_root AS canonical_root
               FROM workspace_project_binding b
               JOIN workspace w ON w.id = b.workspace_id
               WHERE b.project_id = ? AND w.target_kind = 'local'
               ORDER BY b.time_created ASC, b.workspace_id ASC
               LIMIT 1"#,
        )
        .bind(project_id.as_str())
        .fetch_optional(&pool)
        .await
        .map_err(|error| {
            (
                "repos_new_session_options_failed".to_string(),
                error.to_string(),
            )
        })?;
        let (root_workspace_id, root, is_remote) = if let Some(binding) = binding {
            let workspace_id: String = binding
                .try_get("workspace_id")
                .map_err(|error| (error.to_string(), error.to_string()))?;
            let canonical_root: String = binding
                .try_get("canonical_root")
                .map_err(|error| (error.to_string(), error.to_string()))?;
            (workspace_id, canonical_root, false)
        } else if let Some((workspace_id, root)) = self
            .remote_root_binding(&pool, &project_id)
            .await
            .map_err(|error| {
                (
                    "repos_new_session_options_failed".to_string(),
                    error.to_string(),
                )
            })?
        {
            (workspace_id, root, true)
        } else {
            return Err((
                "repos_project_root_unavailable".to_string(),
                "repository has no local workspace root".to_string(),
            ));
        };
        if is_remote {
            let repo_label = repo_label_for_root(&root);
            return Ok(ReposNewSessionOptionsDto {
                project_id: project_id.as_str().to_string(),
                repo_label,
                root: root.clone(),
                root_workspace_id: Some(root_workspace_id.clone()),
                worktrees: vec![RepoWorktreeOptionDto {
                    kind: "local".to_string(),
                    worktree_id: None,
                    workspace_id: Some(root_workspace_id),
                    path: Some(root),
                    label: "Remote root".to_string(),
                    current_branch: None,
                }],
                branches: Vec::new(),
                default_branch: None,
                default_worktree_kind: "local".to_string(),
                limitation: Some(
                    "Remote branches and managed worktrees require remote Git support (R006); sessions start at the remote root.".to_string(),
                ),
            });
        }
        let root_path = PathBuf::from(&root);
        let repo_label = repo_label_for_root(&root);

        // Git facts for the primary root: current branch and base branches.
        let mut current_branch: Option<String> = None;
        let mut branches: Vec<RepoBranchOptionDto> = Vec::new();
        let mut default_branch: Option<String> = None;
        if let Ok(git_root) = self
            .resolve_project_repository_root(project_id.as_str())
            .await
        {
            if let Ok(GitReadResultDto::Status(status)) = crate::core::daemon_reads::git_read_facts(
                &git_root,
                GitReadOperationDto::Status,
                codegg_protocol::git::MAX_GIT_READ_ROWS,
            )
            .await
            {
                if !status.branch.is_empty() && status.branch != "HEAD" {
                    current_branch = Some(status.branch);
                }
            }
            if let Ok(GitReadResultDto::Branches(list)) = crate::core::daemon_reads::git_read_facts(
                &git_root,
                GitReadOperationDto::Branches,
                codegg_protocol::git::MAX_GIT_READ_ROWS,
            )
            .await
            {
                for branch in list.branches {
                    if branch.is_detached || branch.name.is_empty() {
                        continue;
                    }
                    branches.push(RepoBranchOptionDto {
                        is_current: branch.is_current,
                        is_new_branch: false,
                        name: branch.name,
                    });
                }
                if branches.is_empty() {
                    if let Some(current) = &current_branch {
                        branches.push(RepoBranchOptionDto {
                            name: current.clone(),
                            is_current: true,
                            is_new_branch: false,
                        });
                    }
                }
                let configured = self.repos_config.new_session_branch_name();
                default_branch = branches
                    .iter()
                    .find(|branch| branch.name == configured)
                    .map(|branch| branch.name.clone())
                    .or_else(|| {
                        branches
                            .iter()
                            .find(|branch| branch.name == "main")
                            .map(|branch| branch.name.clone())
                    })
                    .or_else(|| {
                        branches
                            .iter()
                            .find(|branch| branch.is_current)
                            .map(|branch| branch.name.clone())
                    })
                    .or_else(|| branches.first().map(|branch| branch.name.clone()));
            }
        }
        branches.push(RepoBranchOptionDto {
            name: "New branch…".to_string(),
            is_current: false,
            is_new_branch: true,
        });
        if default_branch.is_none() {
            default_branch = current_branch.clone();
        }

        let mut worktrees: Vec<RepoWorktreeOptionDto> = Vec::new();
        worktrees.push(RepoWorktreeOptionDto {
            kind: "local".to_string(),
            worktree_id: None,
            workspace_id: Some(root_workspace_id.clone()),
            path: Some(root.clone()),
            label: "Local root".to_string(),
            current_branch: current_branch.clone(),
        });
        worktrees.push(RepoWorktreeOptionDto {
            kind: "new".to_string(),
            worktree_id: None,
            workspace_id: None,
            path: None,
            label: "New worktree".to_string(),
            current_branch: None,
        });
        if let Ok(records) = self
            .worktree_service
            .list(codegg_core::worktree_service::WorktreeQuery {
                workspace_id: None,
                repository_id: None,
                project_id: Some(project_id.clone()),
                owner_run_id: None,
                include_removed: false,
            })
            .await
        {
            let mut seen: HashSet<String> = HashSet::new();
            for record in records {
                let path = record.path.to_string_lossy().into_owned();
                if !seen.insert(path.clone()) || record.path == root_path {
                    continue;
                }
                worktrees.push(RepoWorktreeOptionDto {
                    kind: "existing".to_string(),
                    worktree_id: Some(record.worktree_id.as_str().to_string()),
                    workspace_id: Some(record.workspace_id.as_str().to_string()),
                    path: Some(path),
                    label: record
                        .branch
                        .clone()
                        .unwrap_or_else(|| repo_label_for_root(&record.path.to_string_lossy())),
                    current_branch: record.branch,
                });
            }
        }

        Ok(ReposNewSessionOptionsDto {
            project_id: project_id.as_str().to_string(),
            repo_label,
            root,
            root_workspace_id: Some(root_workspace_id),
            worktrees,
            branches,
            default_branch,
            default_worktree_kind: self.repos_config.new_session_worktree_kind().to_string(),
            limitation: None,
        })
    }

    /// Start a session from the new-session box's resolved selection
    /// (ADR-0103 D7). Returns the created session DTO for every worktree kind.
    #[allow(clippy::too_many_arguments)]
    async fn repos_new_session_start(
        &self,
        raw_project_id: &str,
        worktree_kind: &str,
        worktree_id: Option<&str>,
        base_branch: Option<&str>,
        target_branch: Option<&str>,
        idempotency_key: Option<&str>,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let project_id = match codegg_core::identity::ProjectId::parse(raw_project_id) {
            Ok(id) => id,
            Err(error) => return Ok(repos_error("invalid_project_id", error.to_string())),
        };
        let Some(pool) = self.pool.clone() else {
            return Ok(repos_error(
                "project_catalog_unavailable",
                "new-session start requires a catalog",
            ));
        };
        let catalog = ProjectCatalog::new(pool.clone());
        let record = match catalog.get_project(&project_id).await {
            Ok(record) => record,
            Err(error) => {
                let code = if matches!(
                    error,
                    codegg_core::project_catalog::CatalogError::NotFound(_)
                ) {
                    "repos_project_not_found"
                } else {
                    "repos_new_session_start_failed"
                };
                return Ok(repos_error(code, error.to_string()));
            }
        };
        if record.is_archived() {
            return Ok(repos_error(
                "repos_project_archived",
                "repository is removed from the panel",
            ));
        }
        match worktree_kind.trim().to_ascii_lowercase().as_str() {
            "local" => {
                let binding = match self.repos_local_root_binding(&pool, &project_id).await {
                    Ok(binding) => binding,
                    Err(error) => {
                        return Ok(repos_error(
                            "repos_new_session_start_failed",
                            error.to_string(),
                        ))
                    }
                };
                let binding = match binding {
                    Some(binding) => Some(binding),
                    None => {
                        self.remote_root_binding(&pool, &project_id)
                            .await
                            .map_err(|error| {
                                crate::error::AppError::Other(anyhow::anyhow!(error.to_string()))
                            })?
                    }
                };
                let Some((workspace_id, root)) = binding else {
                    return Ok(repos_error(
                        "repos_project_root_unavailable",
                        "repository has no local workspace root",
                    ));
                };
                let context = match self
                    .resolve_request_context(&root, Some(project_id.as_str()), Some(&workspace_id))
                    .await
                {
                    Ok(context) => context,
                    Err(error) => {
                        return Ok(repos_error(
                            "repos_project_context_unavailable",
                            error.to_string(),
                        ))
                    }
                };
                self.create_session_in_context(
                    &pool,
                    &context,
                    root,
                    None,
                    codegg_protocol::core::SessionOrigin::Explicit,
                    authority,
                    authz_decision,
                )
                .await
            }
            "new" => {
                let base_ref = base_branch
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                let target = target_branch
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                let key = idempotency_key
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("repos-{}", uuid::Uuid::new_v4()));
                let response = self
                    .launch_session_in_project(
                        &pool,
                        project_id.clone(),
                        SessionLaunchIntentDto::New,
                        None,
                        SessionLaunchPlacementDto::NewManagedCheckout {
                            base_ref,
                            target_branch: target,
                        },
                        key,
                    )
                    .await?;
                self.finish_repos_launch(&pool, response, authority, authz_decision, &project_id)
                    .await
            }
            "existing" => {
                let Some(worktree_id) =
                    worktree_id.map(str::trim).filter(|value| !value.is_empty())
                else {
                    return Ok(repos_error(
                        "repos_worktree_required",
                        "an existing worktree id is required",
                    ));
                };
                let key = idempotency_key
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("repos-{}", uuid::Uuid::new_v4()));
                let response = self
                    .launch_session_in_project(
                        &pool,
                        project_id.clone(),
                        SessionLaunchIntentDto::New,
                        None,
                        SessionLaunchPlacementDto::ExistingManagedWorktree {
                            worktree_id: worktree_id.to_string(),
                        },
                        key,
                    )
                    .await?;
                self.finish_repos_launch(&pool, response, authority, authz_decision, &project_id)
                    .await
            }
            _ => Ok(repos_error(
                "repos_invalid_worktree_kind",
                "worktree kind must be local, new, or existing",
            )),
        }
    }

    /// Convert a worktree launch to a session DTO and record the session
    /// create post-mutation, matching the local path's audit shape.
    async fn finish_repos_launch(
        &self,
        pool: &sqlx::SqlitePool,
        response: CoreResponse,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: &codegg_core::authorization::AuthorizationDecision,
        project_id: &codegg_core::identity::ProjectId,
    ) -> Result<CoreResponse, crate::error::AppError> {
        let response = self.launch_response_to_session(pool, response).await?;
        if let CoreResponse::Session { session } = &response {
            let provenance = codegg_core::authorization::audit_provenance(authz_decision);
            let mut chain = codegg_core::audit_instrumentation::AuditChainContext::new();
            chain.project = Some(project_id.clone());
            chain.session_id = Some(session.id.clone());
            let builder = codegg_core::audit_instrumentation::session_create_event(
                authority.principal(),
                &provenance,
                &chain,
                session.id.as_str(),
                "allow",
            );
            self.append_audit_event(builder).await;
        }
        Ok(response)
    }

    /// Load the launched session so every new-session start returns the same
    /// `CoreResponse::Session` shape.
    async fn launch_response_to_session(
        &self,
        pool: &sqlx::SqlitePool,
        response: CoreResponse,
    ) -> Result<CoreResponse, crate::error::AppError> {
        match response {
            CoreResponse::SessionLaunch { session_id, .. } => {
                let store = SessionStore::new(pool.clone());
                match store.get(&session_id).await {
                    Ok(Some(session)) => Ok(CoreResponse::Session {
                        session: Self::session_dto(session, None),
                    }),
                    Ok(None) => Ok(repos_error(
                        "repos_new_session_not_found",
                        "launched session was not found",
                    )),
                    Err(error) => Ok(repos_error(
                        "repos_new_session_start_failed",
                        error.to_string(),
                    )),
                }
            }
            other => Ok(other),
        }
    }

    /// Primary remote workspace binding for one project, if any. Returns the
    /// workspace id and the host-canonicalized target root text stored on the
    /// workspace row.
    pub(crate) async fn remote_root_binding(
        &self,
        pool: &sqlx::SqlitePool,
        project_id: &codegg_core::identity::ProjectId,
    ) -> Result<Option<(String, String)>, sqlx::Error> {
        let row = sqlx::query(
            r#"SELECT b.workspace_id AS workspace_id, w.canonical_root AS canonical_root
               FROM workspace_project_binding b
               JOIN workspace w ON w.id = b.workspace_id
               WHERE b.project_id = ? AND w.target_kind = 'ssh'
               ORDER BY b.time_created ASC, b.workspace_id ASC
               LIMIT 1"#,
        )
        .bind(project_id.as_str())
        .fetch_optional(pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let workspace_id: String = row.try_get("workspace_id")?;
        let root: String = row.try_get("canonical_root")?;
        Ok(Some((workspace_id, root)))
    }

    /// Primary local workspace binding for one project, if any.
    async fn repos_local_root_binding(
        &self,
        pool: &sqlx::SqlitePool,
        project_id: &codegg_core::identity::ProjectId,
    ) -> Result<Option<(String, String)>, sqlx::Error> {
        let row = sqlx::query(
            r#"SELECT b.workspace_id AS workspace_id, w.canonical_root AS canonical_root
               FROM workspace_project_binding b
               JOIN workspace w ON w.id = b.workspace_id
               WHERE b.project_id = ? AND w.target_kind = 'local'
               ORDER BY b.time_created ASC, b.workspace_id ASC
               LIMIT 1"#,
        )
        .bind(project_id.as_str())
        .fetch_optional(pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let workspace_id: String = row.try_get("workspace_id")?;
        let root: String = row.try_get("canonical_root")?;
        Ok(Some((workspace_id, root)))
    }

    async fn remote_directory_connection(
        &self,
        host_id: &str,
    ) -> Result<Arc<dyn crate::remote::RemoteNodeConnection>, (String, String)> {
        let host = codegg_core::workspace::RemoteHostRef::parse(host_id).map_err(|_| {
            (
                "remote_host_not_found".to_string(),
                "remote host not found".to_string(),
            )
        })?;
        match self.remote_hosts.active_record_for(&host).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err((
                    "remote_host_not_found".to_string(),
                    "remote host not found".to_string(),
                ))
            }
            Err(_) => {
                return Err((
                    "remote_hosts_unavailable".to_string(),
                    "remote host operations are unavailable".to_string(),
                ))
            }
        }
        if self.remote_hosts.status(host_id)
            != crate::core::remote_hosts::RemoteHostStatus::Connected
        {
            return Err((
                "remote_host_disconnected".to_string(),
                "remote host is not connected".to_string(),
            ));
        }
        self.remote_hosts.connection(host_id).ok_or_else(|| {
            (
                "remote_host_disconnected".to_string(),
                "remote host is not connected".to_string(),
            )
        })
    }

    async fn remote_directory_list(
        &self,
        host_id: &str,
        path: Option<&str>,
    ) -> Result<ReposDirectoryListDto, (String, String)> {
        let connection = self.remote_directory_connection(host_id).await?;
        let params = DirectoryListParams {
            path: path.map(str::to_string),
        };
        let value = serde_json::to_value(&params).map_err(|_| {
            (
                "remote_directory_invalid_request".to_string(),
                "remote directory request could not be encoded".to_string(),
            )
        })?;
        let response = connection
            .request(
                NodeMethod::DirectoryList.as_str(),
                value,
                REMOTE_DIRECTORY_TIMEOUT,
            )
            .await
            .map_err(remote_directory_transport_error)?;
        let listing: DirectoryListResult = serde_json::from_value(response).map_err(|_| {
            (
                "remote_directory_invalid_response".to_string(),
                "the remote host returned an invalid directory listing".to_string(),
            )
        })?;
        Ok(ReposDirectoryListDto {
            host_id: Some(host_id.to_string()),
            path: listing.path,
            parent: listing.parent,
            entries: listing
                .entries
                .into_iter()
                .map(|entry| ReposDirectoryEntryDto {
                    name: entry.name,
                    path: entry.path,
                    is_dir: entry.is_dir,
                })
                .collect(),
            truncated: listing.truncated,
        })
    }

    async fn remote_directory_create(
        &self,
        host_id: &str,
        parent: &str,
        name: &str,
    ) -> Result<ReposDirectoryEntryDto, (String, String)> {
        validate_directory_name(name)?;
        let connection = self.remote_directory_connection(host_id).await?;
        let params = DirectoryCreateParams {
            parent: parent.to_string(),
            name: name.to_string(),
        };
        let value = serde_json::to_value(&params).map_err(|_| {
            (
                "remote_directory_invalid_request".to_string(),
                "remote directory request could not be encoded".to_string(),
            )
        })?;
        let response = connection
            .request(
                NodeMethod::DirectoryCreate.as_str(),
                value,
                REMOTE_DIRECTORY_TIMEOUT,
            )
            .await
            .map_err(remote_directory_transport_error)?;
        let result: DirectoryCreateResult = serde_json::from_value(response).map_err(|_| {
            (
                "remote_directory_invalid_response".to_string(),
                "the remote host returned an invalid directory response".to_string(),
            )
        })?;
        Ok(ReposDirectoryEntryDto {
            name: result.entry.name,
            path: result.entry.path,
            is_dir: result.entry.is_dir,
        })
    }
}

fn remote_directory_transport_error(error: NodeClientError) -> (String, String) {
    match error {
        NodeClientError::Node(node) => match node.class {
            NodeErrorClass::NotFound => (
                "repos_directory_not_found".to_string(),
                "directory not found".to_string(),
            ),
            NodeErrorClass::PermissionDenied => (
                "repos_directory_permission_denied".to_string(),
                "directory is not accessible".to_string(),
            ),
            NodeErrorClass::NotADirectory => (
                "repos_directory_not_a_directory".to_string(),
                "requested path is not a directory".to_string(),
            ),
            NodeErrorClass::AlreadyExists => (
                "repos_directory_exists".to_string(),
                "directory already exists".to_string(),
            ),
            NodeErrorClass::PathEscape => (
                "repos_directory_invalid_path".to_string(),
                "directory path was refused by the remote host".to_string(),
            ),
            NodeErrorClass::InvalidParams => (
                "repos_directory_invalid_path".to_string(),
                "directory request is invalid".to_string(),
            ),
            _ => (
                "repos_directory_unavailable".to_string(),
                "directory is unavailable".to_string(),
            ),
        },
        NodeClientError::Timeout => (
            "remote_directory_timeout".to_string(),
            "the remote host did not answer the directory request".to_string(),
        ),
        NodeClientError::Closed(_) => (
            "remote_host_disconnected".to_string(),
            "remote host connection closed".to_string(),
        ),
        NodeClientError::InvalidResponse => (
            "remote_directory_invalid_response".to_string(),
            "the remote host returned an invalid directory response".to_string(),
        ),
    }
}

const REPOS_PIN_ORDINAL_LIMIT: usize = 4096;

/// Display label for a repository: the basename of its containing folder.
pub fn repo_label_for_root(root: &str) -> String {
    Path::new(root)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| root.to_string())
}

fn local_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
}

/// Resolve a requested local picker path: absent and `~` map to the home
/// directory, `~/x` expands under home, everything else must be absolute.
pub fn resolve_local_directory_input(
    path: Option<&str>,
    home: &Path,
) -> Result<PathBuf, (String, String)> {
    let raw = match path {
        None => home.to_path_buf(),
        Some(value) => {
            if value.is_empty() {
                return Err((
                    "repos_directory_invalid_path".to_string(),
                    "directory path must not be empty".to_string(),
                ));
            }
            if value.len() > MAX_REPOS_DIRECTORY_PATH_BYTES {
                return Err((
                    "repos_directory_invalid_path".to_string(),
                    "directory path is too long".to_string(),
                ));
            }
            if value.contains('\0') {
                return Err((
                    "repos_directory_invalid_path".to_string(),
                    "directory path contains an invalid character".to_string(),
                ));
            }
            if value == "~" {
                home.to_path_buf()
            } else if let Some(rest) = value.strip_prefix("~/") {
                home.join(rest)
            } else {
                let candidate = PathBuf::from(value);
                if !candidate.is_absolute() {
                    return Err((
                        "repos_directory_invalid_path".to_string(),
                        "directory path must be absolute".to_string(),
                    ));
                }
                candidate
            }
        }
    };
    let canonical = std::fs::canonicalize(&raw).map_err(|error| {
        (
            map_directory_io_error(&error).0,
            map_directory_io_error(&error).1,
        )
    })?;
    let metadata = std::fs::metadata(&canonical).map_err(|error| {
        let (code, message) = map_directory_io_error(&error);
        (code, message)
    })?;
    if !metadata.is_dir() {
        return Err((
            "repos_directory_not_a_directory".to_string(),
            "requested path is not a directory".to_string(),
        ));
    }
    Ok(canonical)
}

fn map_directory_io_error(error: &std::io::Error) -> (String, String) {
    match error.kind() {
        std::io::ErrorKind::NotFound => (
            "repos_directory_not_found".to_string(),
            "directory not found".to_string(),
        ),
        std::io::ErrorKind::PermissionDenied => (
            "repos_directory_permission_denied".to_string(),
            "directory is not accessible".to_string(),
        ),
        std::io::ErrorKind::AlreadyExists => (
            "repos_directory_exists".to_string(),
            "directory already exists".to_string(),
        ),
        _ => (
            "repos_directory_unavailable".to_string(),
            "directory is unavailable".to_string(),
        ),
    }
}

async fn list_local_directory(target: &Path) -> Result<ReposDirectoryListDto, (String, String)> {
    let target = target.to_path_buf();
    tokio::task::spawn_blocking(move || list_local_directory_blocking(&target))
        .await
        .map_err(|_| {
            (
                "repos_directory_unavailable".to_string(),
                "directory listing task failed".to_string(),
            )
        })?
}

fn list_local_directory_blocking(target: &Path) -> Result<ReposDirectoryListDto, (String, String)> {
    let read_dir = std::fs::read_dir(target).map_err(|error| map_directory_io_error(&error))?;
    let mut entries: Vec<ReposDirectoryEntryDto> = Vec::new();
    let mut truncated = false;
    for entry in read_dir {
        if entries.len() >= MAX_REPOS_DIRECTORY_ENTRIES {
            truncated = true;
            break;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let is_dir = std::fs::metadata(&path)
            .map(|metadata| metadata.is_dir())
            .unwrap_or(false);
        entries.push(ReposDirectoryEntryDto {
            name,
            path: path.to_string_lossy().into_owned(),
            is_dir,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(ReposDirectoryListDto {
        host_id: None,
        path: target.to_string_lossy().into_owned(),
        parent: target
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned()),
        entries,
        truncated,
    })
}

fn validate_directory_name(name: &str) -> Result<(), (String, String)> {
    if name.is_empty()
        || name.len() > MAX_REPOS_DIRECTORY_NAME_BYTES
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.chars().any(char::is_control)
    {
        return Err((
            "repos_directory_invalid_name".to_string(),
            "directory name must be one valid path component".to_string(),
        ));
    }
    Ok(())
}

async fn create_local_directory(
    parent: &Path,
    name: &str,
) -> Result<ReposDirectoryEntryDto, (String, String)> {
    validate_directory_name(name)?;
    let parent = parent.to_path_buf();
    let name = name.to_string();
    tokio::task::spawn_blocking(move || {
        let target = parent.join(&name);
        match std::fs::create_dir(&target) {
            Ok(()) => Ok(ReposDirectoryEntryDto {
                name,
                path: target.to_string_lossy().into_owned(),
                is_dir: true,
            }),
            Err(error) => Err(map_directory_io_error(&error)),
        }
    })
    .await
    .map_err(|_| {
        (
            "repos_directory_unavailable".to_string(),
            "directory creation task failed".to_string(),
        )
    })?
}

// Keep the unused import referenced in builds where archive cause is only used
// through the catalog constant.
const _: &str = ARCHIVE_CAUSE_USER;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_label_uses_containing_folder_basename() {
        assert_eq!(repo_label_for_root("/tmp/worktree-alpha"), "worktree-alpha");
        assert_eq!(repo_label_for_root("/tmp/with-trailing/"), "with-trailing");
        assert_eq!(repo_label_for_root("relative-path"), "relative-path");
    }

    #[test]
    fn directory_input_expands_tilde_and_rejects_unsafe_paths() {
        let home = tempfile::tempdir().expect("home");
        std::fs::create_dir(home.path().join("project")).expect("project dir");
        let canonical_home = std::fs::canonicalize(home.path()).expect("canonical home");
        assert_eq!(
            resolve_local_directory_input(None, home.path()).expect("default home"),
            canonical_home
        );
        assert_eq!(
            resolve_local_directory_input(Some("~"), home.path()).expect("tilde home"),
            canonical_home
        );
        assert_eq!(
            resolve_local_directory_input(Some("~/project"), home.path()).expect("tilde child"),
            canonical_home.join("project")
        );
        let empty = resolve_local_directory_input(Some(""), home.path()).expect_err("empty path");
        assert_eq!(empty.0, "repos_directory_invalid_path");
        let relative =
            resolve_local_directory_input(Some("relative/dir"), home.path()).expect_err("relative");
        assert_eq!(relative.0, "repos_directory_invalid_path");
        let nul = resolve_local_directory_input(Some("/tmp/a\0b"), home.path()).expect_err("nul");
        assert_eq!(nul.0, "repos_directory_invalid_path");
        let too_long = format!("/{}", "a".repeat(MAX_REPOS_DIRECTORY_PATH_BYTES + 1));
        let long =
            resolve_local_directory_input(Some(&too_long), home.path()).expect_err("too long");
        assert_eq!(long.0, "repos_directory_invalid_path");
        let missing = home.path().join("missing");
        let not_found =
            resolve_local_directory_input(Some(missing.to_string_lossy().as_ref()), home.path())
                .expect_err("missing path");
        assert_eq!(not_found.0, "repos_directory_not_found");
        let file = home.path().join("plain.txt");
        std::fs::write(&file, "x").expect("file");
        let not_dir =
            resolve_local_directory_input(Some(file.to_string_lossy().as_ref()), home.path())
                .expect_err("file path");
        assert_eq!(not_dir.0, "repos_directory_not_a_directory");
    }

    #[test]
    fn directory_listing_sorts_dirs_first_and_caps_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        for index in 0..(MAX_REPOS_DIRECTORY_ENTRIES + 5) {
            std::fs::write(dir.path().join(format!("file-{index:04}.txt")), "x")
                .expect("write file");
        }
        std::fs::create_dir(dir.path().join("zzz-dir")).expect("create dir");
        let listing = list_local_directory_blocking(dir.path()).expect("listing");
        assert!(
            listing.truncated,
            "listing over the cap must report truncation"
        );
        assert_eq!(listing.entries.len(), MAX_REPOS_DIRECTORY_ENTRIES);
        assert!(listing.entries[0].is_dir, "directories sort before files");
        assert!(listing.parent.is_some());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn directory_create_validates_component_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let created = create_local_directory(dir.path(), "fresh-dir")
            .await
            .expect("create directory");
        assert!(created.is_dir);
        assert_eq!(created.name, "fresh-dir");
        let exists = create_local_directory(dir.path(), "fresh-dir")
            .await
            .expect_err("duplicate directory");
        assert_eq!(exists.0, "repos_directory_exists");
        for bad in ["", ".", "..", "a/b", "a\\b"] {
            let rejected = create_local_directory(dir.path(), bad)
                .await
                .expect_err("invalid name");
            assert_eq!(rejected.0, "repos_directory_invalid_name", "name {bad:?}");
        }
    }
}
