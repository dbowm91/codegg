//! Cached repositories-panel projection and request fences.
//!
//! The daemon owns the panel tree, pins, activity and every local directory
//! listing. This state holds the last accepted snapshot plus the request
//! generation fences so a stale reply can never resurrect a deleted or
//! archived row. It performs no filesystem access.

use std::time::{Duration, Instant};

use codegg::protocol::dto::{
    RepoGroupDto, ReposDirectoryListDto, ReposNewSessionOptionsDto, ReposPanelSnapshotDto,
    SessionActivityDto,
};

/// How often the idle loop refreshes the snapshot while a repos surface is open.
pub const REPOS_REFRESH_INTERVAL: Duration = Duration::from_millis(1000);

/// Repaint cadence while any row carries an active-turn spinner. Matches the
/// one shared spinner cadence.
pub const REPOS_SPINNER_INTERVAL: Duration = Duration::from_millis(100);

/// The default new-session selections resolved from `[repos]` configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReposConfigDefaults {
    /// `new` or `local`.
    pub new_session_worktree: Option<String>,
    pub new_session_branch: Option<String>,
    pub default_repository: Option<String>,
}

impl ReposConfigDefaults {
    pub fn from_config(config: Option<&codegg::config::schema::ReposConfig>) -> Self {
        match config {
            Some(config) => Self {
                new_session_worktree: Some(config.new_session_worktree_kind().to_string()),
                new_session_branch: Some(config.new_session_branch_name()),
                default_repository: config.default_repository_selector().map(str::to_string),
            },
            None => Self::default(),
        }
    }

    pub fn worktree_kind(&self) -> &str {
        self.new_session_worktree
            .as_deref()
            .filter(|value| *value == "new" || *value == "local")
            .unwrap_or("new")
    }

    pub fn branch_name(&self) -> &str {
        self.new_session_branch
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("main")
    }

    pub fn default_repository(&self) -> Option<&str> {
        self.default_repository
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

/// One async mutation slot. Each slot carries its own request generation so a
/// slow pin cannot be completed by — or overwrite — a remove or session start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReposMutationSlot {
    Pin,
    Remove,
    Register,
    NewSession,
    DirectoryCreate,
}

/// Cached repositories-panel projection and its request fences.
#[derive(Debug, Clone)]
pub struct ReposState {
    snapshot: ReposPanelSnapshotDto,
    /// Highest daemon snapshot generation accepted so far. Zero means none.
    snapshot_generation: u64,
    revision: u64,
    generation: u64,
    in_flight: bool,
    last_request_at: Option<Instant>,
    last_error: Option<String>,
    config: ReposConfigDefaults,
    options: Option<ReposNewSessionOptionsDto>,
    options_project_id: Option<String>,
    options_loading: bool,
    options_generation: u64,
    options_error: Option<String>,
    options_revision: u64,
    directory_listing: Option<ReposDirectoryListDto>,
    directory_loading: bool,
    directory_generation: u64,
    directory_error: Option<String>,
    directory_revision: u64,
    directory_highlight_path: Option<String>,
    /// Remote host whose directories the picker is browsing; `None` is the
    /// daemon's local filesystem.
    directory_host_id: Option<String>,
    /// A remote-host add was launched from the repos panel and should open
    /// the remote directory picker for the new host once it succeeds.
    pending_remote_add: bool,
    flow_revision: u64,
    last_worked_project_id: Option<String>,
    pin_request: crate::app::state::AsyncUiRequestState,
    remove_request: crate::app::state::AsyncUiRequestState,
    register_request: crate::app::state::AsyncUiRequestState,
    new_session_request: crate::app::state::AsyncUiRequestState,
    directory_create_request: crate::app::state::AsyncUiRequestState,
}

impl Default for ReposState {
    fn default() -> Self {
        Self {
            snapshot: ReposPanelSnapshotDto::default(),
            snapshot_generation: 0,
            revision: 0,
            generation: 0,
            in_flight: false,
            last_request_at: None,
            last_error: None,
            config: ReposConfigDefaults::default(),
            options: None,
            options_project_id: None,
            options_loading: false,
            options_generation: 0,
            options_error: None,
            options_revision: 0,
            directory_listing: None,
            directory_loading: false,
            directory_generation: 0,
            directory_error: None,
            directory_revision: 0,
            directory_highlight_path: None,
            directory_host_id: None,
            pending_remote_add: false,
            flow_revision: 0,
            last_worked_project_id: None,
            pin_request: crate::app::state::AsyncUiRequestState::new(),
            remove_request: crate::app::state::AsyncUiRequestState::new(),
            register_request: crate::app::state::AsyncUiRequestState::new(),
            new_session_request: crate::app::state::AsyncUiRequestState::new(),
            directory_create_request: crate::app::state::AsyncUiRequestState::new(),
        }
    }
}

impl ReposState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn flow_revision(&self) -> u64 {
        self.flow_revision
    }

    pub fn options_revision(&self) -> u64 {
        self.options_revision
    }

    pub fn directory_revision(&self) -> u64 {
        self.directory_revision
    }

    pub fn snapshot(&self) -> &ReposPanelSnapshotDto {
        &self.snapshot
    }

    pub fn snapshot_generation(&self) -> u64 {
        self.snapshot_generation
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn is_in_flight(&self) -> bool {
        self.in_flight
    }

    pub fn config_defaults(&self) -> &ReposConfigDefaults {
        &self.config
    }

    pub fn set_config_defaults(&mut self, config: ReposConfigDefaults) {
        self.config = config;
    }

    /// Clear the cached projection and in-flight fences. Used when the
    /// connection resets so a restarted daemon's generation starts over.
    pub fn reset(&mut self) {
        self.snapshot = ReposPanelSnapshotDto::default();
        self.snapshot_generation = 0;
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = false;
        self.last_request_at = None;
        self.last_error = None;
        self.revision = self.revision.wrapping_add(1);
        self.options = None;
        self.options_project_id = None;
        self.options_loading = false;
        self.options_generation = self.options_generation.wrapping_add(1);
        self.options_error = None;
        self.options_revision = self.options_revision.wrapping_add(1);
        self.directory_listing = None;
        self.directory_loading = false;
        self.directory_generation = self.directory_generation.wrapping_add(1);
        self.directory_error = None;
        self.directory_revision = self.directory_revision.wrapping_add(1);
        self.directory_highlight_path = None;
        self.directory_host_id = None;
        self.pending_remote_add = false;
        self.flow_revision = self.flow_revision.wrapping_add(1);
        self.last_worked_project_id = None;
        self.pin_request = crate::app::state::AsyncUiRequestState::new();
        self.remove_request = crate::app::state::AsyncUiRequestState::new();
        self.register_request = crate::app::state::AsyncUiRequestState::new();
        self.new_session_request = crate::app::state::AsyncUiRequestState::new();
        self.directory_create_request = crate::app::state::AsyncUiRequestState::new();
    }

    pub fn has_active_turn(&self) -> bool {
        snapshot_has_active_turn(&self.snapshot)
    }

    pub fn last_worked_project_id(&self) -> Option<&str> {
        self.last_worked_project_id.as_deref()
    }

    pub fn set_last_worked_project_id(&mut self, project_id: Option<String>) {
        self.last_worked_project_id = project_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
    }

    /// Every visible repository: local groups first, then each active remote
    /// host's groups in snapshot order.
    pub fn all_repositories(&self) -> impl Iterator<Item = &RepoGroupDto> {
        self.snapshot.repositories.iter().chain(
            self.snapshot
                .remote_hosts
                .iter()
                .flat_map(|host| host.repos.iter()),
        )
    }

    /// Resolve which repository the new-session box opens on.
    ///
    /// Order: the repository under the cursor (or current project), then the
    /// last-worked repository, then configured `[repos].default_repository`,
    /// then the first repository in the snapshot's alphabetical order.
    pub fn resolve_default_project_id(&self, current: Option<&str>) -> Option<String> {
        if let Some(current) = current.map(str::trim).filter(|value| !value.is_empty()) {
            if self.has_repository(current) {
                return Some(current.to_string());
            }
        }
        if let Some(last) = self.last_worked_project_id() {
            if self.has_repository(last) {
                return Some(last.to_string());
            }
        }
        if let Some(selector) = self.config.default_repository() {
            if let Some(repo) = self.all_repositories().find(|repo| {
                repo.project_id == selector
                    || repo.label.eq_ignore_ascii_case(selector)
                    || repo.root == selector
                    || root_basename(&repo.root) == selector
            }) {
                return Some(repo.project_id.clone());
            }
        }
        self.all_repositories()
            .next()
            .map(|repo| repo.project_id.clone())
    }

    pub fn has_repository(&self, project_id: &str) -> bool {
        self.all_repositories()
            .any(|repo| repo.project_id == project_id)
    }

    pub fn repository(&self, project_id: &str) -> Option<&RepoGroupDto> {
        self.all_repositories()
            .find(|repo| repo.project_id == project_id)
    }

    // ── Remote add hand-off with the /ssh box ───────────────────────────

    pub fn pending_remote_add(&self) -> bool {
        self.pending_remote_add
    }

    pub fn set_pending_remote_add(&mut self, pending: bool) {
        self.pending_remote_add = pending;
    }

    pub fn take_pending_remote_add(&mut self) -> bool {
        std::mem::take(&mut self.pending_remote_add)
    }

    pub fn clear_pending_remote_add(&mut self) {
        self.pending_remote_add = false;
    }

    // ── Snapshot request fence ──────────────────────────────────────────

    pub fn refresh_due(&self, now: Instant) -> bool {
        !self.in_flight
            && self
                .last_request_at
                .is_none_or(|at| now.saturating_duration_since(at) >= REPOS_REFRESH_INTERVAL)
    }

    pub fn begin_snapshot_request(&mut self, now: Instant) -> Option<u64> {
        if self.in_flight {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.in_flight = true;
        self.last_request_at = Some(now);
        Some(self.generation)
    }

    pub fn fail_snapshot_request(&mut self, generation: u64) {
        if self.generation == generation {
            self.in_flight = false;
        }
    }

    /// Apply one snapshot query completion. Returns true when the completion
    /// belonged to the in-flight request (stale generations return false).
    /// An error keeps the previous snapshot; a successful reply whose daemon
    /// generation is not newer than the accepted one is ignored.
    pub fn apply_snapshot(
        &mut self,
        generation: u64,
        snapshot: Option<ReposPanelSnapshotDto>,
        error: Option<String>,
    ) -> bool {
        if self.generation != generation || !self.in_flight {
            return false;
        }
        self.in_flight = false;
        let Some(snapshot) = snapshot else {
            self.last_error =
                Some(error.unwrap_or_else(|| "repositories panel query failed".to_string()));
            return true;
        };
        self.last_error = None;
        self.adopt_snapshot(snapshot);
        true
    }

    /// Adopt a snapshot returned by a mutation. Only a strictly newer daemon
    /// generation is accepted; older replies keep the current view.
    pub fn adopt_snapshot(&mut self, snapshot: ReposPanelSnapshotDto) -> bool {
        if snapshot.generation <= self.snapshot_generation {
            return false;
        }
        self.snapshot_generation = snapshot.generation;
        self.snapshot = snapshot;
        self.revision = self.revision.wrapping_add(1);
        self.last_error = None;
        // Drop options that belong to a repository no longer in the panel.
        if let Some(project_id) = self.options_project_id.clone() {
            let still_present = self
                .snapshot
                .repositories
                .iter()
                .any(|repo| repo.project_id == project_id)
                || self
                    .snapshot
                    .remote_hosts
                    .iter()
                    .any(|host| host.repos.iter().any(|repo| repo.project_id == project_id));
            if !still_present {
                self.options = None;
                self.options_project_id = None;
                self.options_loading = false;
                self.options_generation = self.options_generation.wrapping_add(1);
                self.options_error = None;
                self.options_revision = self.options_revision.wrapping_add(1);
            }
        }
        true
    }

    // ── New-session options fence ───────────────────────────────────────

    pub fn options(&self) -> Option<&ReposNewSessionOptionsDto> {
        self.options.as_ref()
    }

    pub fn options_project_id(&self) -> Option<&str> {
        self.options_project_id.as_deref()
    }

    pub fn options_loading(&self) -> bool {
        self.options_loading
    }

    pub fn options_error(&self) -> Option<&str> {
        self.options_error.as_deref()
    }

    pub fn begin_options_request(&mut self, project_id: &str) -> Option<u64> {
        if self.options_loading && self.options_project_id.as_deref() == Some(project_id) {
            return None;
        }
        self.options_generation = self.options_generation.wrapping_add(1);
        self.options_loading = true;
        self.options_project_id = Some(project_id.to_string());
        self.options_error = None;
        if self
            .options
            .as_ref()
            .is_some_and(|options| options.project_id != project_id)
        {
            self.options = None;
        }
        self.options_revision = self.options_revision.wrapping_add(1);
        Some(self.options_generation)
    }

    pub fn fail_options_request(&mut self, generation: u64) {
        if self.options_generation == generation {
            self.options_loading = false;
            self.options_error = Some("could not request new-session options".to_string());
            self.options_revision = self.options_revision.wrapping_add(1);
        }
    }

    pub fn apply_options(
        &mut self,
        generation: u64,
        project_id: &str,
        options: Option<ReposNewSessionOptionsDto>,
        error: Option<String>,
    ) -> bool {
        if self.options_generation != generation
            || !self.options_loading
            || self.options_project_id.as_deref() != Some(project_id)
        {
            return false;
        }
        self.options_loading = false;
        match options {
            Some(options) if options.project_id == project_id => {
                self.options = Some(options);
                self.options_error = None;
            }
            Some(_) => {
                self.options = None;
                self.options_error =
                    Some("the daemon returned options for another repository".to_string());
            }
            None => {
                self.options_error =
                    Some(error.unwrap_or_else(|| "could not load new-session options".to_string()));
            }
        }
        self.options_revision = self.options_revision.wrapping_add(1);
        true
    }

    // ── New-session default resolution helpers ──────────────────────────

    /// The default worktree kind for new-session options: config first, then
    /// the daemon-resolved default, then `new`.
    pub fn default_worktree_kind<'a>(
        &'a self,
        options: Option<&'a ReposNewSessionOptionsDto>,
    ) -> &'a str {
        match options {
            Some(options) => {
                let configured = self.config.worktree_kind();
                if configured == "local" || configured == "new" {
                    // Config is authoritative; when it is absent the daemon
                    // already projected the configured default.
                    if self.config.new_session_worktree.is_some() {
                        configured
                    } else if options.default_worktree_kind == "local"
                        || options.default_worktree_kind == "new"
                    {
                        options.default_worktree_kind.as_str()
                    } else {
                        "new"
                    }
                } else {
                    "new"
                }
            }
            None => self.config.worktree_kind(),
        }
    }

    /// The default base branch: configured name when the repository has it,
    /// else the daemon-resolved default, else `main`.
    pub fn default_branch_name(&self, options: Option<&ReposNewSessionOptionsDto>) -> String {
        let configured = self.config.branch_name();
        if let Some(options) = options {
            let has_configured = options
                .branches
                .iter()
                .any(|branch| !branch.is_new_branch && branch.name == configured);
            if has_configured {
                return configured.to_string();
            }
            if let Some(default_branch) = options
                .default_branch
                .as_deref()
                .filter(|value| !value.is_empty())
            {
                return default_branch.to_string();
            }
        }
        configured.to_string()
    }

    // ── Directory listing fence ─────────────────────────────────────────

    pub fn directory_host_id(&self) -> Option<&str> {
        self.directory_host_id.as_deref()
    }

    pub fn directory_listing(&self) -> Option<&ReposDirectoryListDto> {
        self.directory_listing.as_ref()
    }

    pub fn directory_loading(&self) -> bool {
        self.directory_loading
    }

    pub fn directory_error(&self) -> Option<&str> {
        self.directory_error.as_deref()
    }

    pub fn directory_highlight_path(&self) -> Option<&str> {
        self.directory_highlight_path.as_deref()
    }

    pub fn set_directory_highlight_path(&mut self, path: Option<String>) {
        self.directory_highlight_path = path;
    }

    pub fn take_directory_highlight(&mut self) -> Option<String> {
        self.directory_highlight_path.take()
    }

    pub fn begin_directory_request(&mut self, host_id: Option<&str>) -> u64 {
        if self.directory_host_id.as_deref() != host_id {
            // A target change starts from an empty view: the previous host's
            // entries must never be selectable for the new target.
            self.directory_host_id = host_id.map(str::to_string);
            self.directory_listing = None;
            self.directory_highlight_path = None;
        }
        self.directory_generation = self.directory_generation.wrapping_add(1);
        self.directory_loading = true;
        self.directory_error = None;
        self.directory_revision = self.directory_revision.wrapping_add(1);
        self.directory_generation
    }

    pub fn fail_directory_request(&mut self, generation: u64) {
        if self.directory_generation == generation {
            self.directory_loading = false;
            self.directory_error = Some("could not request the directory listing".to_string());
            self.directory_revision = self.directory_revision.wrapping_add(1);
        }
    }

    pub fn apply_directory(
        &mut self,
        generation: u64,
        listing: Option<ReposDirectoryListDto>,
        error: Option<String>,
    ) -> bool {
        if self.directory_generation != generation || !self.directory_loading {
            return false;
        }
        self.directory_loading = false;
        match listing {
            Some(listing) => {
                if listing.host_id.as_deref() != self.directory_host_id.as_deref() {
                    self.directory_error = Some(
                        "the daemon returned a directory listing for another host".to_string(),
                    );
                } else {
                    self.directory_listing = Some(listing);
                    self.directory_error = None;
                    self.directory_highlight_path = None;
                }
            }
            None => {
                self.directory_error =
                    Some(error.unwrap_or_else(|| "could not list the directory".to_string()));
            }
        }
        self.directory_revision = self.directory_revision.wrapping_add(1);
        true
    }

    /// Fold a freshly created directory into the current listing so the
    /// picker shows it immediately and highlights it.
    pub fn absorb_created_directory(
        &mut self,
        parent: &str,
        entry: codegg::protocol::dto::ReposDirectoryEntryDto,
    ) {
        if let Some(listing) = self.directory_listing.as_mut() {
            if listing.path == parent
                && listing.host_id.as_deref() == self.directory_host_id.as_deref()
            {
                listing
                    .entries
                    .retain(|existing| existing.path != entry.path);
                listing.entries.push(entry.clone());
                listing.entries.sort_by(|left, right| {
                    right
                        .is_dir
                        .cmp(&left.is_dir)
                        .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
                        .then_with(|| left.name.cmp(&right.name))
                });
                self.directory_highlight_path = Some(entry.path);
                self.directory_revision = self.directory_revision.wrapping_add(1);
            }
        }
    }

    // ── Mutation slots ──────────────────────────────────────────────────

    fn slot(&self, slot: ReposMutationSlot) -> &crate::app::state::AsyncUiRequestState {
        match slot {
            ReposMutationSlot::Pin => &self.pin_request,
            ReposMutationSlot::Remove => &self.remove_request,
            ReposMutationSlot::Register => &self.register_request,
            ReposMutationSlot::NewSession => &self.new_session_request,
            ReposMutationSlot::DirectoryCreate => &self.directory_create_request,
        }
    }

    fn slot_mut(&mut self, slot: ReposMutationSlot) -> &mut crate::app::state::AsyncUiRequestState {
        match slot {
            ReposMutationSlot::Pin => &mut self.pin_request,
            ReposMutationSlot::Remove => &mut self.remove_request,
            ReposMutationSlot::Register => &mut self.register_request,
            ReposMutationSlot::NewSession => &mut self.new_session_request,
            ReposMutationSlot::DirectoryCreate => &mut self.directory_create_request,
        }
    }

    pub fn slot_loading(&self, slot: ReposMutationSlot) -> bool {
        self.slot(slot).is_loading()
    }

    pub fn slot_error(&self, slot: ReposMutationSlot) -> Option<&str> {
        self.slot(slot).last_error()
    }

    /// Reserve the next request id for `slot`, or `None` while busy.
    pub fn begin_slot(&mut self, slot: ReposMutationSlot) -> Option<u64> {
        if self.slot(slot).is_loading() {
            return None;
        }
        Some(self.slot_mut(slot).begin())
    }

    pub fn finish_slot(&mut self, slot: ReposMutationSlot, request_id: u64) -> bool {
        self.slot_mut(slot).finish(request_id)
    }

    pub fn fail_slot(&mut self, slot: ReposMutationSlot, request_id: u64, error: String) -> bool {
        self.slot_mut(slot).fail(request_id, error)
    }

    // ── Ephemeral panel flow reset ──────────────────────────────────────

    /// Ask every mounted repos surface to return to its browse view (for
    /// example after a repository was removed or a session started).
    pub fn request_flow_reset(&mut self) {
        self.flow_revision = self.flow_revision.wrapping_add(1);
        self.options = None;
        self.options_project_id = None;
        self.options_loading = false;
        self.options_generation = self.options_generation.wrapping_add(1);
        self.options_error = None;
        self.options_revision = self.options_revision.wrapping_add(1);
    }
}

/// Whether any visible row carries an active-turn spinner.
pub fn snapshot_has_active_turn(snapshot: &ReposPanelSnapshotDto) -> bool {
    let session_active =
        |session: &codegg::protocol::dto::PanelSessionRowDto| session.activity.active_turn;
    snapshot
        .pinned
        .iter()
        .any(|pinned| session_active(&pinned.session))
        || snapshot
            .repositories
            .iter()
            .any(|repo| repo.sessions.iter().any(session_active))
        || snapshot.remote_hosts.iter().any(|host| {
            host.repos
                .iter()
                .any(|repo| repo.sessions.iter().any(session_active))
        })
}

/// Status bubble glyph and color role for an activity projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReposActivityBubble {
    Open,
    Completed,
    Partial,
    Error,
}

impl ReposActivityBubble {
    pub fn from_activity(activity: &SessionActivityDto) -> Self {
        use codegg::protocol::dto::SessionActivityStateDto as State;
        match activity.state {
            State::Completed => Self::Completed,
            State::Error => Self::Error,
            State::Partial => Self::Partial,
            State::Open => Self::Open,
        }
    }

    pub fn glyph(self) -> &'static str {
        "●"
    }
}

/// The last non-empty path component, for labels derived from daemon paths.
pub fn root_basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|segment| !segment.is_empty())
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg::protocol::dto::{
        PanelSessionRowDto, PinnedSessionRowDto, RemoteHostGroupDto, RepoKindDto,
        SessionActivityDto,
    };

    fn session(id: &str, title: &str, project: &str, active: bool) -> PanelSessionRowDto {
        PanelSessionRowDto {
            session_id: id.to_string(),
            title: title.to_string(),
            project_id: project.to_string(),
            workspace_id: None,
            directory: "/tmp/repo".to_string(),
            updated_at: 1,
            pinned: false,
            pin_order: None,
            pin_label: None,
            activity: SessionActivityDto {
                state: Default::default(),
                active_turn: active,
                active_subagents: 0,
            },
        }
    }

    fn repo(project: &str, label: &str, sessions: Vec<PanelSessionRowDto>) -> RepoGroupDto {
        RepoGroupDto {
            project_id: project.to_string(),
            label: label.to_string(),
            root: format!("/work/{label}"),
            root_workspace_id: None,
            kind: RepoKindDto::Local,
            remote_host_id: None,
            sessions,
        }
    }

    fn snapshot(generation: u64, repos: Vec<RepoGroupDto>) -> ReposPanelSnapshotDto {
        ReposPanelSnapshotDto {
            generation,
            pinned: Vec::new(),
            repositories: repos,
            remote_hosts: Vec::new(),
        }
    }

    fn remote_repo(
        project: &str,
        label: &str,
        host: &str,
        sessions: Vec<PanelSessionRowDto>,
    ) -> RepoGroupDto {
        RepoGroupDto {
            project_id: project.to_string(),
            label: label.to_string(),
            root: format!("/srv/{label}"),
            root_workspace_id: Some(format!("ws-{project}")),
            kind: RepoKindDto::Remote,
            remote_host_id: Some(host.to_string()),
            sessions,
        }
    }

    fn remote_host(host_id: &str, label: &str, repos: Vec<RepoGroupDto>) -> RemoteHostGroupDto {
        RemoteHostGroupDto {
            host_id: host_id.to_string(),
            label: label.to_string(),
            status: "connected".to_string(),
            status_detail: None,
            repos,
        }
    }

    #[test]
    fn stale_snapshot_generations_are_ignored() {
        let mut state = ReposState::new();
        assert!(state.adopt_snapshot(snapshot(5, vec![repo("p1", "alpha", vec![])])));
        assert_eq!(state.snapshot().repositories.len(), 1);
        let revision = state.revision();
        assert!(!state.adopt_snapshot(snapshot(5, vec![])));
        assert!(!state.adopt_snapshot(snapshot(4, vec![])));
        assert_eq!(state.revision(), revision);
        assert_eq!(state.snapshot().repositories.len(), 1);
    }

    #[test]
    fn request_fence_drops_stale_completions_and_keeps_previous_on_error() {
        let now = Instant::now();
        let mut state = ReposState::new();
        let generation = state.begin_snapshot_request(now).expect("first request");
        assert!(state.begin_snapshot_request(now).is_none(), "coalesces");
        assert!(state.apply_snapshot(
            generation,
            Some(snapshot(1, vec![repo("p1", "alpha", vec![])])),
            None
        ));
        let generation = state
            .begin_snapshot_request(now + REPOS_REFRESH_INTERVAL)
            .expect("second request");
        assert!(!state.apply_snapshot(generation + 99, Some(snapshot(9, vec![])), None));
        assert!(state.apply_snapshot(generation, None, Some("offline".into())));
        assert_eq!(state.last_error(), Some("offline"));
        assert_eq!(state.snapshot().repositories.len(), 1);
        assert!(!state.apply_snapshot(generation, Some(snapshot(2, vec![])), None));
    }

    #[test]
    fn reset_accepts_a_restarted_daemon_generation() {
        let mut state = ReposState::new();
        state.adopt_snapshot(snapshot(42, vec![repo("p1", "alpha", vec![])]));
        state.reset();
        assert_eq!(state.snapshot_generation(), 0);
        assert!(state.adopt_snapshot(snapshot(1, vec![repo("p2", "beta", vec![])])));
        assert_eq!(state.snapshot().repositories[0].project_id, "p2");
    }

    #[test]
    fn options_request_is_generation_fenced_per_project() {
        let mut state = ReposState::new();
        let first = state.begin_options_request("p1").expect("first");
        assert!(state.begin_options_request("p1").is_none());
        let second = state.begin_options_request("p2").expect("switch repo");
        let mut options = ReposNewSessionOptionsDto {
            project_id: "p2".to_string(),
            repo_label: "beta".to_string(),
            root: "/w/beta".to_string(),
            root_workspace_id: None,
            worktrees: Vec::new(),
            branches: Vec::new(),
            default_branch: Some("main".to_string()),
            default_worktree_kind: "new".to_string(),
            limitation: None,
        };
        assert!(!state.apply_options(first, "p1", Some(options.clone()), None));
        options.default_branch = Some("main".to_string());
        assert!(state.apply_options(second, "p2", Some(options), None));
        assert_eq!(state.options().unwrap().project_id, "p2");
        assert!(!state.options_loading());
    }

    #[test]
    fn directory_requests_supersede_and_created_entries_are_folded_in() {
        let mut state = ReposState::new();
        let first = state.begin_directory_request(None);
        let second = state.begin_directory_request(None);
        assert!(!state.apply_directory(
            first,
            Some(ReposDirectoryListDto {
                host_id: None,
                path: "/old".into(),
                parent: None,
                entries: Vec::new(),
                truncated: false,
            }),
            None
        ));
        assert!(state.apply_directory(
            second,
            Some(ReposDirectoryListDto {
                host_id: None,
                path: "/home/me".into(),
                parent: None,
                entries: vec![codegg::protocol::dto::ReposDirectoryEntryDto {
                    name: "a".into(),
                    path: "/home/me/a".into(),
                    is_dir: true,
                }],
                truncated: false,
            }),
            None
        ));
        state.absorb_created_directory(
            "/home/me",
            codegg::protocol::dto::ReposDirectoryEntryDto {
                name: "b".into(),
                path: "/home/me/b".into(),
                is_dir: true,
            },
        );
        let listing = state.directory_listing().expect("listing");
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.entries[0].name, "a");
        assert_eq!(
            state.take_directory_highlight().as_deref(),
            Some("/home/me/b")
        );
        assert!(state.take_directory_highlight().is_none());
    }

    #[test]
    fn default_project_resolution_prefers_current_then_last_worked_then_config() {
        let mut state = ReposState::new();
        state.adopt_snapshot(snapshot(
            1,
            vec![repo("p1", "alpha", vec![]), repo("p2", "beta", vec![])],
        ));
        assert_eq!(
            state.resolve_default_project_id(Some("p2")).as_deref(),
            Some("p2")
        );
        assert_eq!(
            state.resolve_default_project_id(None).as_deref(),
            Some("p1")
        );
        state.set_last_worked_project_id(Some("p2".into()));
        assert_eq!(
            state.resolve_default_project_id(None).as_deref(),
            Some("p2")
        );
        state.set_config_defaults(ReposConfigDefaults {
            default_repository: Some("alpha".into()),
            ..ReposConfigDefaults::default()
        });
        assert_eq!(
            state.resolve_default_project_id(None).as_deref(),
            Some("p2")
        );
        state.set_last_worked_project_id(Some("missing".into()));
        assert_eq!(
            state.resolve_default_project_id(None).as_deref(),
            Some("p1")
        );
    }

    #[test]
    fn active_turn_detection_covers_pinned_and_remote_rows() {
        let mut snapshot = snapshot(1, vec![]);
        assert!(!snapshot_has_active_turn(&snapshot));
        snapshot.pinned.push(PinnedSessionRowDto {
            ordinal: 0,
            label: Some("1".into()),
            session: session("s1", "One", "p1", true),
        });
        assert!(snapshot_has_active_turn(&snapshot));
    }

    #[test]
    fn remote_repositories_resolve_and_match_config_defaults() {
        let mut state = ReposState::new();
        let mut snapshot = snapshot(1, vec![repo("p1", "alpha", vec![])]);
        snapshot.remote_hosts = vec![remote_host(
            "rh_1",
            "Build box",
            vec![remote_repo("p2", "beta", "rh_1", vec![])],
        )];
        assert!(state.adopt_snapshot(snapshot));
        assert_eq!(state.all_repositories().count(), 2);
        assert!(state.has_repository("p2"));
        assert_eq!(
            state.repository("p2").map(|repo| repo.kind),
            Some(RepoKindDto::Remote)
        );
        assert_eq!(
            state.resolve_default_project_id(None).as_deref(),
            Some("p1"),
            "local repositories lead the default order"
        );
        state.set_config_defaults(ReposConfigDefaults {
            default_repository: Some("beta".into()),
            ..ReposConfigDefaults::default()
        });
        assert_eq!(
            state.resolve_default_project_id(Some("missing")).as_deref(),
            Some("p2")
        );
        state.set_config_defaults(ReposConfigDefaults {
            default_repository: Some("/srv/beta".into()),
            ..ReposConfigDefaults::default()
        });
        assert_eq!(
            state.resolve_default_project_id(Some("missing")).as_deref(),
            Some("p2")
        );

        let mut remote_only = ReposState::new();
        remote_only.adopt_snapshot(ReposPanelSnapshotDto {
            generation: 1,
            pinned: Vec::new(),
            repositories: Vec::new(),
            remote_hosts: vec![remote_host(
                "rh_1",
                "Build box",
                vec![remote_repo("p2", "beta", "rh_1", vec![])],
            )],
        });
        assert_eq!(
            remote_only.resolve_default_project_id(None).as_deref(),
            Some("p2"),
            "a remote-only snapshot still selects a repository"
        );
    }

    #[test]
    fn directory_target_switches_clear_previous_listing_and_reject_wrong_host() {
        let mut state = ReposState::new();
        let local = state.begin_directory_request(None);
        assert!(state.apply_directory(
            local,
            Some(ReposDirectoryListDto {
                host_id: None,
                path: "/home/me".into(),
                parent: None,
                entries: Vec::new(),
                truncated: false,
            }),
            None
        ));
        assert_eq!(state.directory_host_id(), None);
        assert_eq!(
            state
                .directory_listing()
                .map(|listing| listing.path.as_str()),
            Some("/home/me")
        );

        let remote = state.begin_directory_request(Some("rh_1"));
        assert_eq!(state.directory_host_id(), Some("rh_1"));
        assert!(
            state.directory_listing().is_none(),
            "switching hosts must not keep the previous target's entries"
        );
        assert!(state.apply_directory(
            remote,
            Some(ReposDirectoryListDto {
                host_id: None,
                path: "/home/me".into(),
                parent: None,
                entries: Vec::new(),
                truncated: false,
            }),
            None
        ));
        assert_eq!(
            state.directory_error(),
            Some("the daemon returned a directory listing for another host")
        );
        assert!(state.directory_listing().is_none());

        let retry = state.begin_directory_request(Some("rh_1"));
        assert!(state.apply_directory(
            retry,
            Some(ReposDirectoryListDto {
                host_id: Some("rh_1".into()),
                path: "/srv".into(),
                parent: None,
                entries: Vec::new(),
                truncated: false,
            }),
            None
        ));
        assert_eq!(state.directory_error(), None);
        assert_eq!(
            state
                .directory_listing()
                .and_then(|listing| listing.host_id.as_deref()),
            Some("rh_1")
        );
        assert_eq!(
            state
                .directory_listing()
                .map(|listing| listing.path.as_str()),
            Some("/srv")
        );
    }

    #[test]
    fn pending_remote_add_handoff_is_one_shot_and_resets() {
        let mut state = ReposState::new();
        assert!(!state.pending_remote_add());
        state.set_pending_remote_add(true);
        assert!(state.pending_remote_add());
        assert!(state.take_pending_remote_add());
        assert!(!state.pending_remote_add());
        assert!(!state.take_pending_remote_add());
        state.set_pending_remote_add(true);
        state.clear_pending_remote_add();
        assert!(!state.pending_remote_add());
        state.set_pending_remote_add(true);
        state.reset();
        assert!(!state.pending_remote_add());
        assert_eq!(state.directory_host_id(), None);
    }

    #[test]
    fn config_defaults_fall_back_safely() {
        let defaults = ReposConfigDefaults::default();
        assert_eq!(defaults.worktree_kind(), "new");
        assert_eq!(defaults.branch_name(), "main");
        assert_eq!(defaults.default_repository(), None);
        let custom = ReposConfigDefaults {
            new_session_worktree: Some("bogus".into()),
            new_session_branch: Some("   ".into()),
            default_repository: Some("  ".into()),
        };
        assert_eq!(custom.worktree_kind(), "new");
        assert_eq!(custom.branch_name(), "main");
        assert_eq!(custom.default_repository(), None);
        assert_eq!(root_basename("/work/alpha/"), "alpha");
    }
}
