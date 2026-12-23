//! /repos — the keyboard-first repositories and sessions panel.
//!
//! One widget, two surfaces: the /repos box and the hosted Repos side panel
//! share the same component. The daemon owns the snapshot, pins, directory
//! listings and every mutation; this view holds only its own cursor, collapse
//! set, mode and inline fields, and emits intents that the command layer
//! resolves. It performs no filesystem access.

use std::collections::BTreeSet;
use std::sync::Arc;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::super::super::theme::Theme;
use super::super::component::{centered_rect, Component, DialogEscDisposition, DialogType};
use super::super::hint_line::HintLine;
use super::super::scroll::CenteredScroll;
use super::super::section::{Section, SectionFrame};
use super::super::spinner;
use crate::app::state::repos::{
    root_basename, ReposActivityBubble, ReposConfigDefaults, ReposMutationSlot, ReposState,
};
use crate::app::TuiMsg;
use codegg::protocol::dto::{
    PanelSessionRowDto, PinnedSessionRowDto, RepoBranchOptionDto, RepoGroupDto, RepoKindDto,
    RepoWorktreeOptionDto, ReposDirectoryListDto, ReposNewSessionOptionsDto, ReposPanelSnapshotDto,
    SessionActivityDto,
};

const FALLBACK_ROWS: usize = 10;
const MAX_INLINE_FIELD: usize = 120;
const MAX_FILTER_FIELD: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReposMode {
    Browse,
    AddTarget,
    RemoteHosts,
    DirectoryPicker,
    NewSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewSessionStep {
    Repo,
    Worktree,
    Branch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ReposRowKey {
    Session {
        host_id: Option<String>,
        project_id: String,
        session_id: String,
    },
    Repo {
        host_id: Option<String>,
        project_id: String,
    },
    RemoteHost {
        host_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReposSection {
    Pinned,
    Repositories,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReposEmpty {
    NoPinned,
    NoRepos,
}

#[derive(Debug, Clone)]
struct RepoRow {
    project_id: String,
    label: String,
    session_count: usize,
    collapsed: bool,
    remote_host_id: Option<String>,
}

#[derive(Debug, Clone)]
struct SessionRow {
    session_id: String,
    project_id: String,
    title: String,
    pinned_label: Option<String>,
    activity: SessionActivityDto,
    host_id: Option<String>,
}

#[derive(Debug, Clone)]
struct RemoteHostRow {
    host_id: String,
    label: String,
    status: String,
    status_detail: Option<String>,
    collapsed: bool,
    repo_count: usize,
}

#[derive(Debug, Clone)]
enum ReposRowKind {
    Section(ReposSection),
    Empty(ReposEmpty),
    Pinned(PinnedSessionRowDto),
    Repo(RepoRow),
    Session(SessionRow),
    RemoteHost(RemoteHostRow),
}

#[derive(Debug, Clone)]
struct ReposRow {
    kind: ReposRowKind,
}

impl ReposRow {
    fn key(&self) -> Option<ReposRowKey> {
        match &self.kind {
            ReposRowKind::Pinned(pinned) => Some(ReposRowKey::Session {
                host_id: None,
                project_id: pinned.session.project_id.clone(),
                session_id: pinned.session.session_id.clone(),
            }),
            ReposRowKind::Session(session) => Some(ReposRowKey::Session {
                host_id: session.host_id.clone(),
                project_id: session.project_id.clone(),
                session_id: session.session_id.clone(),
            }),
            ReposRowKind::Repo(repo) => Some(ReposRowKey::Repo {
                host_id: repo.remote_host_id.clone(),
                project_id: repo.project_id.clone(),
            }),
            ReposRowKind::RemoteHost(host) => Some(ReposRowKey::RemoteHost {
                host_id: host.host_id.clone(),
            }),
            ReposRowKind::Section(_) | ReposRowKind::Empty(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
enum SelectedTarget {
    Session {
        host_id: Option<String>,
        project_id: String,
        session_id: String,
        title: String,
    },
    Repo {
        project_id: String,
        label: String,
        remote_host_id: Option<String>,
    },
    Host {
        host_id: String,
    },
    None,
}

#[derive(Debug, Clone)]
struct InlineRename {
    session_id: String,
    original: String,
    buffer: String,
}

#[derive(Debug, Clone, Default)]
struct DirectoryState {
    /// Remote host whose directories are browsed; `None` is local.
    host_id: Option<String>,
    cursor: usize,
    mkdir_field: Option<String>,
}

/// One repository entry in the new-session repo column: local groups and each
/// active remote host's groups, with the host label for display and filtering.
struct SessionRepo<'a> {
    repo: &'a RepoGroupDto,
    host_label: Option<&'a str>,
}

#[derive(Debug, Clone)]
struct NewSessionState {
    step: NewSessionStep,
    repo_filter: String,
    repo_insert: bool,
    repo_cursor: usize,
    repo_project_id: Option<String>,
    repo_committed: bool,
    worktree_filter: String,
    worktree_insert: bool,
    worktree_cursor: usize,
    committed_kind: Option<String>,
    committed_worktree_id: Option<String>,
    branch_filter: String,
    branch_insert: bool,
    branch_cursor: usize,
    branch_target: Option<String>,
}

impl Default for NewSessionState {
    fn default() -> Self {
        Self {
            step: NewSessionStep::Repo,
            repo_filter: String::new(),
            repo_insert: false,
            repo_cursor: 0,
            repo_project_id: None,
            repo_committed: false,
            worktree_filter: String::new(),
            worktree_insert: false,
            worktree_cursor: 0,
            committed_kind: None,
            committed_worktree_id: None,
            branch_filter: String::new(),
            branch_insert: false,
            branch_cursor: 0,
            branch_target: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct ColumnRender {
    lines: Vec<Line<'static>>,
    cursor_line: Option<usize>,
}

pub struct ReposDialog {
    theme: Arc<Theme>,
    snapshot: ReposPanelSnapshotDto,
    snapshot_revision: u64,
    snapshot_error: Option<String>,
    rows: Vec<ReposRow>,
    visible_height: usize,
    scroll: CenteredScroll,
    cursor: usize,
    collapsed: BTreeSet<String>,
    mode: ReposMode,
    inline_rename: Option<InlineRename>,
    add_target_cursor: usize,
    remote_host_cursor: usize,
    directory: DirectoryState,
    directory_listing: Option<ReposDirectoryListDto>,
    directory_loading: bool,
    directory_error: Option<String>,
    directory_revision: u64,
    new_session: Option<NewSessionState>,
    options: Option<ReposNewSessionOptionsDto>,
    options_revision: u64,
    options_loading: bool,
    options_error: Option<String>,
    config_defaults: ReposConfigDefaults,
    flow_revision: u64,
    new_session_loading: bool,
    new_session_error: Option<String>,
    directory_create_loading: bool,
    directory_create_error: Option<String>,
    register_loading: bool,
    register_error: Option<String>,
}

impl ReposDialog {
    pub fn new(theme: Arc<Theme>, state: &mut ReposState) -> Self {
        let mut dialog = Self {
            theme,
            snapshot: ReposPanelSnapshotDto::default(),
            snapshot_revision: u64::MAX,
            snapshot_error: None,
            rows: Vec::new(),
            visible_height: FALLBACK_ROWS,
            scroll: CenteredScroll::new(),
            cursor: 0,
            collapsed: BTreeSet::new(),
            mode: ReposMode::Browse,
            inline_rename: None,
            add_target_cursor: 0,
            remote_host_cursor: 0,
            directory: DirectoryState::default(),
            directory_listing: None,
            directory_loading: false,
            directory_error: None,
            directory_revision: u64::MAX,
            new_session: None,
            options: None,
            options_revision: u64::MAX,
            options_loading: false,
            options_error: None,
            config_defaults: ReposConfigDefaults::default(),
            flow_revision: u64::MAX,
            new_session_loading: false,
            new_session_error: None,
            directory_create_loading: false,
            directory_create_error: None,
            register_loading: false,
            register_error: None,
        };
        dialog.adopt(state);
        dialog
    }

    pub fn set_theme(&mut self, theme: &Arc<Theme>) {
        self.theme = Arc::clone(theme);
    }

    /// Adopt the shared repos state once per frame. Snapshot, options and
    /// directory copies move only when their revisions moved; slot loading and
    /// error flags are copied every frame.
    pub fn adopt(&mut self, state: &mut ReposState) {
        self.config_defaults = state.config_defaults().clone();

        let flow_revision = state.flow_revision();
        if flow_revision != self.flow_revision {
            self.flow_revision = flow_revision;
            self.reset_flow();
        }

        let snapshot_revision = state.revision();
        let last_error = state.last_error().map(str::to_string);
        if snapshot_revision != self.snapshot_revision {
            self.snapshot_revision = snapshot_revision;
            let selected = self.current_key();
            self.snapshot = state.snapshot().clone();
            if let Some(rename) = &self.inline_rename {
                if !snapshot_has_session(&self.snapshot, &rename.session_id) {
                    self.inline_rename = None;
                }
            }
            self.prune_collapsed();
            self.rebuild_rows();
            self.restore_selection(selected);
        }
        self.snapshot_error = last_error;

        self.options_loading = state.options_loading();
        self.options_error = state.options_error().map(str::to_string);
        let options_revision = state.options_revision();
        if options_revision != self.options_revision {
            self.options_revision = options_revision;
            self.options = state.options().cloned();
            if self.options.is_some() {
                self.apply_options_defaults();
            }
        }

        self.directory_loading = state.directory_loading();
        self.directory_error = state.directory_error().map(str::to_string);
        self.directory.host_id = state.directory_host_id().map(str::to_string);
        let directory_revision = state.directory_revision();
        if directory_revision != self.directory_revision {
            self.directory_revision = directory_revision;
            let previous_path = self
                .directory_listing
                .as_ref()
                .map(|listing| listing.path.clone());
            self.directory_listing = state.directory_listing().cloned();
            let new_path = self
                .directory_listing
                .as_ref()
                .map(|listing| listing.path.clone());
            if new_path != previous_path {
                self.directory.cursor = 0;
                self.directory.mkdir_field = None;
            }
        }
        if self.mode == ReposMode::DirectoryPicker {
            if let Some(highlight) = state.take_directory_highlight() {
                if let Some(listing) = &self.directory_listing {
                    if let Some(index) = listing
                        .entries
                        .iter()
                        .position(|entry| entry.path == highlight)
                    {
                        self.directory.cursor = index;
                    }
                }
            }
        }

        self.new_session_loading = state.slot_loading(ReposMutationSlot::NewSession);
        self.new_session_error = state
            .slot_error(ReposMutationSlot::NewSession)
            .map(str::to_string);
        self.directory_create_loading = state.slot_loading(ReposMutationSlot::DirectoryCreate);
        self.directory_create_error = state
            .slot_error(ReposMutationSlot::DirectoryCreate)
            .map(str::to_string);
        self.register_loading = state.slot_loading(ReposMutationSlot::Register);
        self.register_error = state
            .slot_error(ReposMutationSlot::Register)
            .map(str::to_string);
    }

    fn reset_flow(&mut self) {
        self.mode = ReposMode::Browse;
        self.inline_rename = None;
        self.add_target_cursor = 0;
        self.remote_host_cursor = 0;
        self.new_session = None;
        self.new_session_error = None;
        self.directory = DirectoryState::default();
    }

    fn prune_collapsed(&mut self) {
        let mut valid: BTreeSet<String> = BTreeSet::new();
        for repo in &self.snapshot.repositories {
            valid.insert(repo_collapse_key(None, &repo.project_id));
        }
        for host in &self.snapshot.remote_hosts {
            valid.insert(host_collapse_key(&host.host_id));
            for repo in &host.repos {
                valid.insert(repo_collapse_key(Some(&host.host_id), &repo.project_id));
            }
        }
        self.collapsed.retain(|key| valid.contains(key));
    }

    fn rebuild_rows(&mut self) {
        self.rows = self.build_rows();
    }

    fn build_rows(&self) -> Vec<ReposRow> {
        let mut rows = Vec::new();
        rows.push(ReposRow {
            kind: ReposRowKind::Section(ReposSection::Pinned),
        });
        if self.snapshot.pinned.is_empty() {
            rows.push(ReposRow {
                kind: ReposRowKind::Empty(ReposEmpty::NoPinned),
            });
        } else {
            for pinned in &self.snapshot.pinned {
                rows.push(ReposRow {
                    kind: ReposRowKind::Pinned(pinned.clone()),
                });
            }
        }
        rows.push(ReposRow {
            kind: ReposRowKind::Section(ReposSection::Repositories),
        });
        if self.snapshot.repositories.is_empty() {
            rows.push(ReposRow {
                kind: ReposRowKind::Empty(ReposEmpty::NoRepos),
            });
        }
        for repo in &self.snapshot.repositories {
            let collapsed = self
                .collapsed
                .contains(&repo_collapse_key(None, &repo.project_id));
            rows.push(ReposRow {
                kind: ReposRowKind::Repo(RepoRow {
                    project_id: repo.project_id.clone(),
                    label: repo.label.clone(),
                    session_count: repo.sessions.len(),
                    collapsed,
                    remote_host_id: None,
                }),
            });
            if collapsed {
                continue;
            }
            for session in &repo.sessions {
                rows.push(ReposRow {
                    kind: ReposRowKind::Session(session_row_from(session, None, &repo.project_id)),
                });
            }
        }
        for host in &self.snapshot.remote_hosts {
            let host_collapsed = self.collapsed.contains(&host_collapse_key(&host.host_id));
            rows.push(ReposRow {
                kind: ReposRowKind::RemoteHost(RemoteHostRow {
                    host_id: host.host_id.clone(),
                    label: host.label.clone(),
                    status: host.status.clone(),
                    status_detail: host.status_detail.clone(),
                    collapsed: host_collapsed,
                    repo_count: host.repos.len(),
                }),
            });
            if host_collapsed {
                continue;
            }
            for repo in &host.repos {
                let key = repo_collapse_key(Some(&host.host_id), &repo.project_id);
                let collapsed = self.collapsed.contains(&key);
                rows.push(ReposRow {
                    kind: ReposRowKind::Repo(RepoRow {
                        project_id: repo.project_id.clone(),
                        label: repo.label.clone(),
                        session_count: repo.sessions.len(),
                        collapsed,
                        remote_host_id: Some(host.host_id.clone()),
                    }),
                });
                if collapsed {
                    continue;
                }
                for session in &repo.sessions {
                    rows.push(ReposRow {
                        kind: ReposRowKind::Session(session_row_from(
                            session,
                            Some(host.host_id.clone()),
                            &repo.project_id,
                        )),
                    });
                }
            }
        }
        rows
    }

    fn selectable_indices(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| row.key().map(|_| index))
            .collect()
    }

    fn current_key(&self) -> Option<ReposRowKey> {
        self.rows.get(self.cursor).and_then(ReposRow::key)
    }

    fn restore_selection(&mut self, previous: Option<ReposRowKey>) {
        let selectable = self.selectable_indices();
        if selectable.is_empty() {
            self.cursor = 0;
            return;
        }
        if let Some(key) = previous {
            if let Some(index) = self
                .rows
                .iter()
                .position(|row| row.key().as_ref() == Some(&key))
            {
                self.cursor = index;
                return;
            }
        }
        let old = self.cursor;
        self.cursor = selectable
            .iter()
            .copied()
            .find(|index| *index >= old)
            .unwrap_or_else(|| *selectable.last().unwrap_or(&0));
    }

    fn move_cursor(&mut self, delta: isize) {
        let selectable = self.selectable_indices();
        if selectable.is_empty() {
            return;
        }
        let position = selectable
            .iter()
            .position(|index| *index == self.cursor)
            .unwrap_or(0);
        let next = (position as isize + delta).clamp(0, selectable.len() as isize - 1) as usize;
        self.cursor = selectable[next];
    }

    fn move_to_edge(&mut self, last: bool) {
        let selectable = self.selectable_indices();
        if selectable.is_empty() {
            return;
        }
        self.cursor = if last {
            selectable[selectable.len() - 1]
        } else {
            selectable[0]
        };
    }

    fn page_step(&self) -> usize {
        self.visible_height.saturating_sub(1).max(1)
    }

    fn select_key(&mut self, key: &ReposRowKey) {
        if let Some(index) = self
            .rows
            .iter()
            .position(|row| row.key().as_ref() == Some(key))
        {
            self.cursor = index;
        }
    }

    fn toggle_collapse(&mut self, key: String) {
        let selected = self.current_key();
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key);
        }
        self.rebuild_rows();
        self.restore_selection(selected);
    }

    fn next_row_is_child(&self) -> bool {
        self.rows
            .get(self.cursor + 1)
            .is_some_and(|row| row.key().is_some())
    }

    fn selected_target(&self) -> SelectedTarget {
        let Some(row) = self.rows.get(self.cursor) else {
            return SelectedTarget::None;
        };
        match &row.kind {
            ReposRowKind::Pinned(pinned) => SelectedTarget::Session {
                host_id: None,
                project_id: pinned.session.project_id.clone(),
                session_id: pinned.session.session_id.clone(),
                title: pinned.session.title.clone(),
            },
            ReposRowKind::Session(session) => SelectedTarget::Session {
                host_id: session.host_id.clone(),
                project_id: session.project_id.clone(),
                session_id: session.session_id.clone(),
                title: session.title.clone(),
            },
            ReposRowKind::Repo(repo) => SelectedTarget::Repo {
                project_id: repo.project_id.clone(),
                label: repo.label.clone(),
                remote_host_id: repo.remote_host_id.clone(),
            },
            ReposRowKind::RemoteHost(host) => SelectedTarget::Host {
                host_id: host.host_id.clone(),
            },
            ReposRowKind::Section(_) | ReposRowKind::Empty(_) => SelectedTarget::None,
        }
    }

    fn expand_or_descend(&mut self) {
        match self.selected_target() {
            SelectedTarget::Repo {
                project_id,
                remote_host_id,
                ..
            } => {
                let key = repo_collapse_key(remote_host_id.as_deref(), &project_id);
                if self.collapsed.contains(&key) {
                    self.toggle_collapse(key);
                } else if self.next_row_is_child() {
                    self.move_cursor(1);
                }
            }
            SelectedTarget::Host { host_id } => {
                let key = host_collapse_key(&host_id);
                if self.collapsed.contains(&key) {
                    self.toggle_collapse(key);
                } else if self.next_row_is_child() {
                    self.move_cursor(1);
                }
            }
            _ => {}
        }
    }

    fn collapse_or_parent(&mut self) {
        match self.selected_target() {
            SelectedTarget::Session {
                host_id,
                project_id,
                ..
            } => {
                self.select_key(&ReposRowKey::Repo {
                    host_id,
                    project_id,
                });
            }
            SelectedTarget::Repo {
                project_id,
                remote_host_id,
                ..
            } => {
                let key = repo_collapse_key(remote_host_id.as_deref(), &project_id);
                if !self.collapsed.contains(&key) {
                    self.toggle_collapse(key);
                } else if let Some(host_id) = remote_host_id {
                    self.select_key(&ReposRowKey::RemoteHost { host_id });
                }
            }
            SelectedTarget::Host { host_id } => {
                let key = host_collapse_key(&host_id);
                if !self.collapsed.contains(&key) {
                    self.toggle_collapse(key);
                }
            }
            SelectedTarget::None => {}
        }
    }

    fn enter_add_target(&mut self) {
        self.mode = ReposMode::AddTarget;
        self.add_target_cursor = 0;
        self.inline_rename = None;
    }

    fn enter_remote_hosts(&mut self) {
        self.mode = ReposMode::RemoteHosts;
        self.remote_host_cursor = 0;
        self.inline_rename = None;
    }

    fn enter_directory_picker(&mut self) -> Option<TuiMsg> {
        self.enter_directory_picker_for(None)
    }

    fn enter_directory_picker_for(&mut self, host_id: Option<String>) -> Option<TuiMsg> {
        self.mode = ReposMode::DirectoryPicker;
        self.directory = DirectoryState {
            host_id: host_id.clone(),
            cursor: 0,
            mkdir_field: None,
        };
        self.directory_listing = None;
        self.directory_error = None;
        self.directory_loading = true;
        Some(TuiMsg::ReposDirectoryRequest {
            host_id,
            path: None,
        })
    }

    /// Switch this surface to the remote directory picker for `host_id`. The
    /// caller issues the listing request after this returns.
    pub fn open_remote_directory_picker(&mut self, host_id: String) {
        self.mode = ReposMode::DirectoryPicker;
        self.directory = DirectoryState {
            host_id: Some(host_id),
            cursor: 0,
            mkdir_field: None,
        };
        self.directory_listing = None;
        self.directory_error = None;
        self.directory_loading = true;
        self.remote_host_cursor = 0;
    }

    fn new_session_repos(&self) -> Vec<SessionRepo<'_>> {
        let mut out: Vec<SessionRepo<'_>> = self
            .snapshot
            .repositories
            .iter()
            .map(|repo| SessionRepo {
                repo,
                host_label: None,
            })
            .collect();
        for host in &self.snapshot.remote_hosts {
            for repo in &host.repos {
                out.push(SessionRepo {
                    repo,
                    host_label: Some(host.label.as_str()),
                });
            }
        }
        out
    }

    fn repo_is_remote(&self, project_id: &str) -> bool {
        self.snapshot
            .remote_hosts
            .iter()
            .any(|host| host.repos.iter().any(|repo| repo.project_id == project_id))
    }

    fn open_new_session(&mut self) -> Option<TuiMsg> {
        // A pinned row is a pointer to a session, not a selection under a
        // repository; ADR-0103 D7 sends it through default resolution
        // (last-worked, then config, then alphabetical).
        let preferred = match self.rows.get(self.cursor).map(|row| &row.kind) {
            Some(ReposRowKind::Session(session)) => Some(session.project_id.clone()),
            Some(ReposRowKind::Repo(repo)) => Some(repo.project_id.clone()),
            _ => None,
        };
        self.inline_rename = None;
        self.new_session = Some(NewSessionState::default());
        self.new_session_error = None;
        self.mode = ReposMode::NewSession;
        Some(TuiMsg::ReposNewSessionOpen {
            project_id: preferred,
        })
    }

    fn options_for_selected_repo(&self) -> Option<&ReposNewSessionOptionsDto> {
        let ns = self.new_session.as_ref()?;
        let project_id = ns.repo_project_id.as_deref()?;
        self.options
            .as_ref()
            .filter(|options| options.project_id == project_id)
    }

    fn default_worktree_kind_for(&self, options: &ReposNewSessionOptionsDto) -> String {
        if self.repo_is_remote(&options.project_id) {
            // Remote repositories only offer the remote root until R006; the
            // configured `new` default must not select a missing option.
            if options
                .worktrees
                .iter()
                .any(|option| option.kind == "local")
            {
                return "local".to_string();
            }
            if let Some(first) = options.worktrees.first() {
                return first.kind.clone();
            }
            return "local".to_string();
        }
        if self.config_defaults.new_session_worktree.is_some() {
            return self.config_defaults.worktree_kind().to_string();
        }
        if options.default_worktree_kind == "local" || options.default_worktree_kind == "new" {
            return options.default_worktree_kind.clone();
        }
        "new".to_string()
    }

    fn default_base_branch_for(&self, options: &ReposNewSessionOptionsDto) -> Option<String> {
        let configured = self.config_defaults.branch_name();
        if options
            .branches
            .iter()
            .any(|branch| !branch.is_new_branch && branch.name == configured)
        {
            return Some(configured.to_string());
        }
        if let Some(default) = options
            .default_branch
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            if options
                .branches
                .iter()
                .any(|branch| !branch.is_new_branch && branch.name == default)
            {
                return Some(default.to_string());
            }
            return Some(default.to_string());
        }
        options
            .branches
            .iter()
            .find(|branch| !branch.is_new_branch)
            .map(|branch| branch.name.clone())
    }

    fn default_base_branch(&self) -> Option<String> {
        let options = self.options_for_selected_repo()?;
        self.default_base_branch_for(options)
    }

    fn apply_options_defaults(&mut self) {
        let Some(options) = self.options.clone() else {
            return;
        };
        let default_kind = self.default_worktree_kind_for(&options);
        let default_base = self.default_base_branch_for(&options);
        let repo_cursor = {
            let repos = self.new_session_repos();
            let Some(ns) = self.new_session.as_ref() else {
                return;
            };
            repo_position_in_filtered(&repos, &ns.repo_filter, &options.project_id)
        };
        let Some(ns) = self.new_session.as_ref() else {
            return;
        };
        let worktree_cursor = worktree_position_in_filtered(
            &options.worktrees,
            &ns.worktree_filter,
            &default_kind,
            None,
        );
        let branch_cursor = branch_position_in_filtered(
            &options.branches,
            &ns.branch_filter,
            default_base.as_deref(),
        );
        let repo_committed = ns.repo_committed;
        let step = ns.step;
        let matches_repo =
            !repo_committed || ns.repo_project_id.as_deref() == Some(options.project_id.as_str());
        let Some(ns) = self.new_session.as_mut() else {
            return;
        };
        if !repo_committed {
            ns.repo_project_id = Some(options.project_id.clone());
            if step == NewSessionStep::Repo {
                if let Some(cursor) = repo_cursor {
                    ns.repo_cursor = cursor;
                }
            }
        }
        if matches_repo {
            if let Some(cursor) = worktree_cursor {
                ns.worktree_cursor = cursor;
            }
            ns.branch_cursor = branch_cursor;
        }
    }

    fn active_new_session_step(&self) -> Option<NewSessionStep> {
        self.new_session.as_ref().map(|ns| ns.step)
    }

    fn new_session_list_len(&self, step: NewSessionStep) -> usize {
        let Some(ns) = self.new_session.as_ref() else {
            return 0;
        };
        match step {
            NewSessionStep::Repo => {
                let repos = self.new_session_repos();
                filtered_repo_positions(&repos, &ns.repo_filter).len()
            }
            NewSessionStep::Worktree => match self.options_for_selected_repo() {
                Some(options) => {
                    filtered_worktree_positions(&options.worktrees, &ns.worktree_filter).len()
                }
                None => 0,
            },
            NewSessionStep::Branch => {
                if ns.committed_kind.as_deref() != Some("new") {
                    return 0;
                }
                match self.options_for_selected_repo() {
                    Some(options) => {
                        filtered_branch_positions(&options.branches, &ns.branch_filter).len()
                    }
                    None => 0,
                }
            }
        }
    }

    fn move_new_session_cursor(&mut self, delta: isize) {
        let Some(ns) = self.new_session.as_ref() else {
            return;
        };
        let step = ns.step;
        let len = self.new_session_list_len(step);
        if len == 0 {
            return;
        }
        let current = match step {
            NewSessionStep::Repo => ns.repo_cursor,
            NewSessionStep::Worktree => ns.worktree_cursor,
            NewSessionStep::Branch => ns.branch_cursor,
        };
        let next = (current.min(len - 1) as isize + delta).clamp(0, len as isize - 1) as usize;
        if let Some(ns) = self.new_session.as_mut() {
            match step {
                NewSessionStep::Repo => ns.repo_cursor = next,
                NewSessionStep::Worktree => ns.worktree_cursor = next,
                NewSessionStep::Branch => ns.branch_cursor = next,
            }
        }
    }

    fn set_new_session_edge(&mut self, last: bool) {
        let Some(step) = self.new_session.as_ref().map(|ns| ns.step) else {
            return;
        };
        let len = self.new_session_list_len(step);
        let target = if last { len.saturating_sub(1) } else { 0 };
        if let Some(ns) = self.new_session.as_mut() {
            match step {
                NewSessionStep::Repo => ns.repo_cursor = target,
                NewSessionStep::Worktree => ns.worktree_cursor = target,
                NewSessionStep::Branch => ns.branch_cursor = target,
            }
        }
    }

    fn new_session_page_step(&self) -> isize {
        (self.visible_height / 2).max(1) as isize
    }

    fn begin_new_session_filter(&mut self) {
        let Some(ns) = self.new_session.as_mut() else {
            return;
        };
        match ns.step {
            NewSessionStep::Repo => ns.repo_insert = true,
            NewSessionStep::Worktree => ns.worktree_insert = true,
            NewSessionStep::Branch => {
                if ns.committed_kind.as_deref() == Some("new") {
                    ns.branch_insert = true;
                }
            }
        }
    }

    fn new_session_filter_active(&self) -> bool {
        let Some(ns) = self.new_session.as_ref() else {
            return false;
        };
        match ns.step {
            NewSessionStep::Repo => ns.repo_insert,
            NewSessionStep::Worktree => ns.worktree_insert,
            NewSessionStep::Branch => {
                ns.branch_insert && ns.committed_kind.as_deref() == Some("new")
            }
        }
    }

    fn handle_new_session_filter_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        let Some(ns) = self.new_session.as_mut() else {
            return None;
        };
        let step = ns.step;
        match key.code {
            KeyCode::Esc | KeyCode::Enter => {
                match step {
                    NewSessionStep::Repo => ns.repo_insert = false,
                    NewSessionStep::Worktree => ns.worktree_insert = false,
                    NewSessionStep::Branch => ns.branch_insert = false,
                }
                None
            }
            KeyCode::Backspace => {
                let changed = match step {
                    NewSessionStep::Repo => ns.repo_filter.pop().is_some(),
                    NewSessionStep::Worktree => ns.worktree_filter.pop().is_some(),
                    NewSessionStep::Branch => ns.branch_filter.pop().is_some(),
                };
                if changed {
                    match step {
                        NewSessionStep::Repo => ns.repo_cursor = 0,
                        NewSessionStep::Worktree => ns.worktree_cursor = 0,
                        NewSessionStep::Branch => ns.branch_cursor = 0,
                    }
                }
                None
            }
            KeyCode::Char(character)
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    || key.modifiers.contains(KeyModifiers::ALT)
                    || character.is_control() =>
            {
                None
            }
            KeyCode::Char(character) => {
                let filter = match step {
                    NewSessionStep::Repo => &mut ns.repo_filter,
                    NewSessionStep::Worktree => &mut ns.worktree_filter,
                    NewSessionStep::Branch => &mut ns.branch_filter,
                };
                if filter.chars().count() < MAX_FILTER_FIELD {
                    filter.push(character);
                    match step {
                        NewSessionStep::Repo => ns.repo_cursor = 0,
                        NewSessionStep::Worktree => ns.worktree_cursor = 0,
                        NewSessionStep::Branch => ns.branch_cursor = 0,
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn new_session_back(&mut self) {
        let Some(ns) = self.new_session.as_mut() else {
            self.mode = ReposMode::Browse;
            return;
        };
        ns.branch_target = None;
        match ns.step {
            NewSessionStep::Repo => {
                self.new_session = None;
                self.mode = ReposMode::Browse;
            }
            NewSessionStep::Worktree => {
                ns.step = NewSessionStep::Repo;
            }
            NewSessionStep::Branch => {
                ns.step = NewSessionStep::Worktree;
            }
        }
    }

    fn new_session_advance(&mut self) -> Option<TuiMsg> {
        let Some(ns) = self.new_session.as_ref() else {
            return None;
        };
        let step = ns.step;
        match step {
            NewSessionStep::Repo => {
                let repos = self.new_session_repos();
                let positions = filtered_repo_positions(&repos, &ns.repo_filter);
                let &index = positions.get(ns.repo_cursor)?;
                let project_id = repos[index].repo.project_id.clone();
                let options_match = self
                    .options
                    .as_ref()
                    .is_some_and(|options| options.project_id == project_id);
                let Some(ns) = self.new_session.as_mut() else {
                    return None;
                };
                ns.repo_project_id = Some(project_id.clone());
                ns.repo_committed = true;
                ns.step = NewSessionStep::Worktree;
                ns.worktree_filter.clear();
                ns.worktree_insert = false;
                ns.worktree_cursor = 0;
                ns.committed_kind = None;
                ns.committed_worktree_id = None;
                ns.branch_filter.clear();
                ns.branch_insert = false;
                ns.branch_cursor = 0;
                ns.branch_target = None;
                if options_match {
                    self.apply_options_defaults();
                    None
                } else {
                    Some(TuiMsg::ReposNewSessionOptions { project_id })
                }
            }
            NewSessionStep::Worktree => {
                let options = self.options_for_selected_repo()?.clone();
                let ns = self.new_session.as_ref()?;
                let positions =
                    filtered_worktree_positions(&options.worktrees, &ns.worktree_filter);
                let &index = positions.get(ns.worktree_cursor)?;
                let option = options.worktrees.get(index)?;
                let kind = option.kind.clone();
                let worktree_id = option.worktree_id.clone();
                let default_base = self.default_base_branch_for(&options);
                let branch_cursor =
                    branch_position_in_filtered(&options.branches, "", default_base.as_deref());
                let Some(ns) = self.new_session.as_mut() else {
                    return None;
                };
                ns.committed_kind = Some(kind);
                ns.committed_worktree_id = worktree_id;
                ns.step = NewSessionStep::Branch;
                ns.branch_filter.clear();
                ns.branch_insert = false;
                ns.branch_cursor = branch_cursor;
                ns.branch_target = None;
                None
            }
            NewSessionStep::Branch => {
                let options = self.options_for_selected_repo()?.clone();
                let ns = self.new_session.as_ref()?;
                if ns.committed_kind.as_deref() != Some("new") {
                    return self.emit_new_session_start();
                }
                let positions = filtered_branch_positions(&options.branches, &ns.branch_filter);
                let &index = positions.get(ns.branch_cursor)?;
                let branch = options.branches.get(index)?;
                if branch.is_new_branch {
                    if let Some(ns) = self.new_session.as_mut() {
                        ns.branch_target = Some(String::new());
                    }
                    None
                } else {
                    let base = branch.name.clone();
                    self.emit_new_session_start_with(Some(base), None)
                }
            }
        }
    }

    fn new_session_start_shortcut(&mut self) -> Option<TuiMsg> {
        let Some(ns) = self.new_session.as_ref() else {
            return None;
        };
        let step = ns.step;
        match step {
            NewSessionStep::Repo => {
                let repos = self.new_session_repos();
                let positions = filtered_repo_positions(&repos, &ns.repo_filter);
                let &index = positions.get(ns.repo_cursor)?;
                let entry = &repos[index];
                let project_id = entry.repo.project_id.clone();
                let remote = entry.repo.remote_host_id.is_some()
                    || entry.repo.kind == RepoKindDto::Remote
                    || entry.host_label.is_some();
                let matching_options = self
                    .options
                    .as_ref()
                    .filter(|options| options.project_id == project_id);
                let kind = if remote {
                    // Remote repositories start at the remote root; managed
                    // worktrees and branches are the R006 limitation.
                    "local".to_string()
                } else {
                    matching_options
                        .map(|options| self.default_worktree_kind_for(options))
                        .unwrap_or_else(|| {
                            if self.config_defaults.new_session_worktree.is_some() {
                                self.config_defaults.worktree_kind().to_string()
                            } else {
                                "new".to_string()
                            }
                        })
                };
                if kind == "new" {
                    let base =
                        matching_options.and_then(|options| self.default_base_branch_for(options));
                    start_message(project_id, "new".to_string(), None, base, None)
                } else {
                    start_message(project_id, kind, None, None, None)
                }
            }
            NewSessionStep::Worktree => {
                let options = self.options_for_selected_repo().cloned()?;
                let ns = self.new_session.as_ref()?;
                let positions =
                    filtered_worktree_positions(&options.worktrees, &ns.worktree_filter);
                let &index = positions.get(ns.worktree_cursor)?;
                let option = options.worktrees.get(index)?.clone();
                let project_id = ns.repo_project_id.clone()?;
                if option.kind == "new" {
                    let base = self.default_base_branch_for(&options);
                    start_message(project_id, "new".to_string(), None, base, None)
                } else {
                    start_message(project_id, option.kind, option.worktree_id, None, None)
                }
            }
            NewSessionStep::Branch => {
                let options = self.options_for_selected_repo().cloned()?;
                let ns = self.new_session.as_ref()?;
                if ns.committed_kind.as_deref() != Some("new") {
                    return self.emit_new_session_start();
                }
                let positions = filtered_branch_positions(&options.branches, &ns.branch_filter);
                let base = positions
                    .get(ns.branch_cursor)
                    .and_then(|&index| options.branches.get(index))
                    .and_then(|branch| {
                        if branch.is_new_branch {
                            None
                        } else {
                            Some(branch.name.clone())
                        }
                    });
                let base = base.or_else(|| self.default_base_branch_for(&options));
                self.emit_new_session_start_with(base, None)
            }
        }
    }

    fn emit_new_session_start(&mut self) -> Option<TuiMsg> {
        if self.new_session_loading {
            return None;
        }
        let ns = self.new_session.as_ref()?;
        let project_id = ns.repo_project_id.clone()?;
        let kind = ns.committed_kind.clone()?;
        let worktree_id = ns.committed_worktree_id.clone();
        start_message(project_id, kind, worktree_id, None, None)
    }

    fn emit_new_session_start_with(
        &mut self,
        base_branch: Option<String>,
        target_branch: Option<String>,
    ) -> Option<TuiMsg> {
        if self.new_session_loading {
            return None;
        }
        let ns = self.new_session.as_ref()?;
        let project_id = ns.repo_project_id.clone()?;
        let kind = ns.committed_kind.clone()?;
        let worktree_id = ns.committed_worktree_id.clone();
        start_message(project_id, kind, worktree_id, base_branch, target_branch)
    }

    fn handle_branch_target_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::ALT)
        {
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                if let Some(ns) = self.new_session.as_mut() {
                    ns.branch_target = None;
                }
                None
            }
            KeyCode::Enter => {
                let target = self
                    .new_session
                    .as_ref()
                    .and_then(|ns| ns.branch_target.clone())
                    .unwrap_or_default();
                let trimmed = target.trim().to_string();
                let base = self.default_base_branch();
                if let Some(ns) = self.new_session.as_mut() {
                    ns.branch_target = None;
                }
                let target_branch = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                };
                self.emit_new_session_start_with(base, target_branch)
            }
            KeyCode::Backspace => {
                if let Some(ns) = self.new_session.as_mut() {
                    if let Some(field) = ns.branch_target.as_mut() {
                        field.pop();
                    }
                }
                None
            }
            KeyCode::Char(character) => {
                if character.is_control() {
                    return None;
                }
                if let Some(ns) = self.new_session.as_mut() {
                    if let Some(field) = ns.branch_target.as_mut() {
                        if field.chars().count() < MAX_INLINE_FIELD {
                            field.push(character);
                        }
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn handle_new_session_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        let target_active = self
            .new_session
            .as_ref()
            .is_some_and(|ns| ns.branch_target.is_some());
        if target_active {
            return self.handle_branch_target_key(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => {
                    let step = self.new_session_page_step();
                    self.move_new_session_cursor(step);
                    return None;
                }
                KeyCode::Char('u') => {
                    let step = self.new_session_page_step();
                    self.move_new_session_cursor(-step);
                    return None;
                }
                _ => {}
            }
        }
        if self.new_session_filter_active() {
            return self.handle_new_session_filter_key(key);
        }
        match key.code {
            KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                Some(TuiMsg::CloseDialog)
            }
            KeyCode::Char('q') if key.modifiers.is_empty() => Some(TuiMsg::ReposClose),
            KeyCode::Esc => {
                self.new_session_back();
                None
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.new_session_back();
                None
            }
            KeyCode::Char('l') | KeyCode::Right => self.new_session_advance(),
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_new_session_cursor(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_new_session_cursor(-1);
                None
            }
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                self.set_new_session_edge(false);
                None
            }
            KeyCode::Char('G') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.set_new_session_edge(true);
                None
            }
            KeyCode::Char('i') if key.modifiers.is_empty() => {
                self.begin_new_session_filter();
                None
            }
            KeyCode::Enter => self.new_session_advance(),
            KeyCode::Char('a') if key.modifiers.is_empty() => self.new_session_start_shortcut(),
            _ => None,
        }
    }

    fn handle_browse_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if self.inline_rename.is_some() {
            return self.handle_inline_rename_key(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => {
                    let step = self.page_step() as isize;
                    self.move_cursor(step);
                    return None;
                }
                KeyCode::Char('u') => {
                    let step = self.page_step() as isize;
                    self.move_cursor(-step);
                    return None;
                }
                KeyCode::Char('r') => return Some(TuiMsg::ReposRefresh),
                _ => {}
            }
        }
        let target = self.selected_target();
        match key.code {
            KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                Some(TuiMsg::CloseDialog)
            }
            KeyCode::Char('q') if key.modifiers.is_empty() => Some(TuiMsg::ReposClose),
            KeyCode::Esc => Some(TuiMsg::CloseDialog),
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_cursor(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_cursor(-1);
                None
            }
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                self.move_to_edge(false);
                None
            }
            KeyCode::Char('G') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.move_to_edge(true);
                None
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.expand_or_descend();
                None
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.collapse_or_parent();
                None
            }
            KeyCode::Char('A') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.enter_add_target();
                None
            }
            KeyCode::Char('n') if key.modifiers.is_empty() => self.open_new_session(),
            KeyCode::Char('p') if key.modifiers.is_empty() => match target {
                SelectedTarget::Session { session_id, .. } => {
                    Some(TuiMsg::ReposPinToggle { session_id })
                }
                _ => None,
            },
            KeyCode::Char('r') if key.modifiers.is_empty() => match target {
                SelectedTarget::Session {
                    session_id, title, ..
                } => {
                    self.inline_rename = Some(InlineRename {
                        session_id,
                        original: title.clone(),
                        buffer: title,
                    });
                    None
                }
                _ => None,
            },
            KeyCode::Char('a') if key.modifiers.is_empty() => match target {
                SelectedTarget::Session { session_id, .. } => Some(TuiMsg::ConfirmArchiveSession {
                    session_id,
                    unarchive: false,
                }),
                _ => None,
            },
            KeyCode::Char('f') if key.modifiers.is_empty() => match target {
                SelectedTarget::Session { session_id, .. } => {
                    Some(TuiMsg::ReposForkSession { session_id })
                }
                _ => None,
            },
            KeyCode::Char('F') if key.modifiers.contains(KeyModifiers::SHIFT) => match target {
                SelectedTarget::Session {
                    session_id,
                    project_id,
                    ..
                } => Some(TuiMsg::ReposForkNewWorktree {
                    session_id,
                    project_id,
                }),
                _ => None,
            },
            KeyCode::Delete | KeyCode::Backspace if key.modifiers.is_empty() => match target {
                SelectedTarget::Session { session_id, .. } => {
                    Some(TuiMsg::ConfirmDeleteSession { session_id })
                }
                SelectedTarget::Repo {
                    project_id, label, ..
                } => Some(TuiMsg::ReposRequestRemove { project_id, label }),
                _ => None,
            },
            KeyCode::Enter => match target {
                SelectedTarget::Session { session_id, .. } => {
                    Some(TuiMsg::ReposActivateSession { session_id })
                }
                SelectedTarget::Repo {
                    project_id,
                    remote_host_id,
                    ..
                } => {
                    let key = repo_collapse_key(remote_host_id.as_deref(), &project_id);
                    self.toggle_collapse(key);
                    None
                }
                SelectedTarget::Host { host_id } => {
                    let key = host_collapse_key(&host_id);
                    self.toggle_collapse(key);
                    None
                }
                SelectedTarget::None => None,
            },
            _ => None,
        }
    }

    fn handle_inline_rename_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::ALT)
        {
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                self.inline_rename = None;
                None
            }
            KeyCode::Enter => {
                let Some(rename) = self.inline_rename.take() else {
                    return None;
                };
                let trimmed = rename.buffer.trim().to_string();
                if trimmed.is_empty() || trimmed == rename.original.trim() {
                    return None;
                }
                Some(TuiMsg::ReposRenameSession {
                    session_id: rename.session_id,
                    new_title: trimmed,
                })
            }
            KeyCode::Backspace => {
                if let Some(rename) = self.inline_rename.as_mut() {
                    rename.buffer.pop();
                }
                None
            }
            KeyCode::Char(character) => {
                if character.is_control() {
                    return None;
                }
                if let Some(rename) = self.inline_rename.as_mut() {
                    if rename.buffer.chars().count() < MAX_INLINE_FIELD {
                        rename.buffer.push(character);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn handle_add_target_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return None;
        }
        match key.code {
            KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                Some(TuiMsg::CloseDialog)
            }
            KeyCode::Char('q') if key.modifiers.is_empty() => Some(TuiMsg::ReposClose),
            KeyCode::Esc => {
                self.mode = ReposMode::Browse;
                None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.add_target_cursor = (self.add_target_cursor + 1).min(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.add_target_cursor = self.add_target_cursor.saturating_sub(1);
                None
            }
            KeyCode::Enter => match self.add_target_cursor {
                0 => self.enter_directory_picker(),
                _ => {
                    self.enter_remote_hosts();
                    None
                }
            },
            _ => None,
        }
    }

    fn remote_host_list_len(&self) -> usize {
        self.snapshot.remote_hosts.len() + 1
    }

    fn handle_remote_hosts_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return None;
        }
        match key.code {
            KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                Some(TuiMsg::CloseDialog)
            }
            KeyCode::Char('q') if key.modifiers.is_empty() => Some(TuiMsg::ReposClose),
            KeyCode::Esc => {
                self.mode = ReposMode::AddTarget;
                self.remote_host_cursor = 0;
                None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.remote_host_cursor =
                    (self.remote_host_cursor + 1).min(self.remote_host_list_len() - 1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.remote_host_cursor = self.remote_host_cursor.saturating_sub(1);
                None
            }
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                self.remote_host_cursor = 0;
                None
            }
            KeyCode::Char('G') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.remote_host_cursor = self.remote_host_list_len().saturating_sub(1);
                None
            }
            KeyCode::Char('a') if key.modifiers.is_empty() => Some(TuiMsg::ReposAddRemoteHost),
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => {
                let host_id = self
                    .snapshot
                    .remote_hosts
                    .get(self.remote_host_cursor)
                    .map(|host| host.host_id.clone());
                match host_id {
                    Some(host_id) => self.enter_directory_picker_for(Some(host_id)),
                    None => Some(TuiMsg::ReposAddRemoteHost),
                }
            }
            _ => None,
        }
    }

    fn move_directory_cursor(&mut self, delta: isize) {
        let len = self
            .directory_listing
            .as_ref()
            .map(|listing| listing.entries.len())
            .unwrap_or(0);
        if len == 0 {
            self.directory.cursor = 0;
            return;
        }
        let current = self.directory.cursor.min(len - 1);
        self.directory.cursor = (current as isize + delta).clamp(0, len as isize - 1) as usize;
    }

    fn handle_directory_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if self.directory.mkdir_field.is_some() {
            return self.handle_mkdir_field_key(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => {
                    let step = self.page_step() as isize;
                    self.move_directory_cursor(step);
                    return None;
                }
                KeyCode::Char('u') => {
                    let step = self.page_step() as isize;
                    self.move_directory_cursor(-step);
                    return None;
                }
                KeyCode::Char('r') => {
                    let path = self
                        .directory_listing
                        .as_ref()
                        .map(|listing| listing.path.clone());
                    return Some(TuiMsg::ReposDirectoryRequest {
                        host_id: self.directory.host_id.clone(),
                        path,
                    });
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Char('Q') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                Some(TuiMsg::CloseDialog)
            }
            KeyCode::Char('q') if key.modifiers.is_empty() => Some(TuiMsg::ReposClose),
            KeyCode::Esc => {
                self.directory.mkdir_field = None;
                if self.directory.host_id.is_some() {
                    self.mode = ReposMode::RemoteHosts;
                    self.remote_host_cursor = 0;
                } else {
                    self.mode = ReposMode::AddTarget;
                }
                None
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_directory_cursor(1);
                None
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_directory_cursor(-1);
                None
            }
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                self.directory.cursor = 0;
                None
            }
            KeyCode::Char('G') if key.modifiers.contains(KeyModifiers::SHIFT) => {
                let len = self
                    .directory_listing
                    .as_ref()
                    .map(|listing| listing.entries.len())
                    .unwrap_or(0);
                self.directory.cursor = len.saturating_sub(1);
                None
            }
            KeyCode::Char('d') if key.modifiers.is_empty() => {
                if self.directory_listing.is_some() && !self.directory_create_loading {
                    self.directory.mkdir_field = Some(String::new());
                }
                None
            }
            KeyCode::Char('l') | KeyCode::Right => {
                let entry = self
                    .directory_listing
                    .as_ref()
                    .and_then(|listing| listing.entries.get(self.directory.cursor))
                    .cloned();
                match entry {
                    Some(entry) if entry.is_dir => Some(TuiMsg::ReposDirectoryRequest {
                        host_id: self.directory.host_id.clone(),
                        path: Some(entry.path),
                    }),
                    _ => None,
                }
            }
            KeyCode::Char('h') | KeyCode::Left => {
                let parent = self
                    .directory_listing
                    .as_ref()
                    .and_then(|listing| listing.parent.clone());
                parent.map(|path| TuiMsg::ReposDirectoryRequest {
                    host_id: self.directory.host_id.clone(),
                    path: Some(path),
                })
            }
            KeyCode::Enter | KeyCode::Char('a') => {
                let listing = self.directory_listing.clone()?;
                if let Some(entry) = listing.entries.get(self.directory.cursor) {
                    if entry.is_dir {
                        return Some(TuiMsg::ReposDirectorySelect {
                            host_id: self.directory.host_id.clone(),
                            path: entry.path.clone(),
                            label: entry.name.clone(),
                        });
                    }
                }
                let label = root_basename(&listing.path).to_string();
                Some(TuiMsg::ReposDirectorySelect {
                    host_id: self.directory.host_id.clone(),
                    path: listing.path,
                    label,
                })
            }
            _ => None,
        }
    }

    fn handle_mkdir_field_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        if key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::ALT)
        {
            return None;
        }
        match key.code {
            KeyCode::Esc => {
                self.directory.mkdir_field = None;
                None
            }
            KeyCode::Enter => {
                let name = self
                    .directory
                    .mkdir_field
                    .take()
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if name.is_empty() {
                    return None;
                }
                let parent = self
                    .directory_listing
                    .as_ref()
                    .map(|listing| listing.path.clone())?;
                Some(TuiMsg::ReposDirectoryCreate {
                    host_id: self.directory.host_id.clone(),
                    parent,
                    name,
                })
            }
            KeyCode::Backspace => {
                if let Some(field) = self.directory.mkdir_field.as_mut() {
                    field.pop();
                }
                None
            }
            KeyCode::Char(character) => {
                if character.is_control() {
                    return None;
                }
                if let Some(field) = self.directory.mkdir_field.as_mut() {
                    if field.chars().count() < MAX_INLINE_FIELD {
                        field.push(character);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn title(&self) -> String {
        match self.mode {
            ReposMode::Browse => "Repos".to_string(),
            ReposMode::AddTarget => "Add Repository".to_string(),
            ReposMode::RemoteHosts => "Remote Hosts".to_string(),
            ReposMode::DirectoryPicker => {
                if self.directory.host_id.is_some() {
                    "Choose Remote Directory".to_string()
                } else {
                    "Choose Directory".to_string()
                }
            }
            ReposMode::NewSession => "New Session".to_string(),
        }
    }

    fn hint_line(&self) -> HintLine {
        let mut line = HintLine::new();
        match self.mode {
            ReposMode::Browse => {
                if self.inline_rename.is_some() {
                    line.push("enter", "save").push("esc", "cancel");
                    return line;
                }
                match self.selected_target() {
                    SelectedTarget::Session { .. } => {
                        line.push("j/k", "move")
                            .push("enter", "open")
                            .push("p", "pin")
                            .push("r", "rename")
                            .push("Delete", "delete")
                            .push("a", "archive")
                            .push("f", "fork")
                            .push("⇧F", "new worktree")
                            .push("n", "new session")
                            .push("⇧A", "add")
                            .push("^r", "refresh")
                            .push("q", "close");
                    }
                    SelectedTarget::Repo { .. } => {
                        line.push("j/k", "move")
                            .push("enter", "fold")
                            .push("h/l", "fold")
                            .push("Delete", "remove")
                            .push("n", "new session")
                            .push("⇧A", "add")
                            .push("^r", "refresh")
                            .push("q", "close");
                    }
                    SelectedTarget::Host { .. } => {
                        line.push("j/k", "move")
                            .push("enter", "fold")
                            .push("h/l", "fold")
                            .push("⇧A", "add")
                            .push("^r", "refresh")
                            .push("q", "close");
                    }
                    SelectedTarget::None => {
                        line.push("⇧A", "add")
                            .push("^r", "refresh")
                            .push("q", "close");
                    }
                }
            }
            ReposMode::AddTarget => {
                line.push("j/k", "move")
                    .push("enter", "choose")
                    .push("esc", "back")
                    .push("q", "close");
            }
            ReposMode::RemoteHosts => {
                line.push("j/k", "move")
                    .push("enter", "open")
                    .push("a", "add host")
                    .push("esc", "back")
                    .push("q", "close");
            }
            ReposMode::DirectoryPicker => {
                if self.directory.mkdir_field.is_some() {
                    line.push("enter", "create").push("esc", "cancel");
                } else {
                    line.push("j/k", "move")
                        .push("enter", "add")
                        .push("l", "open")
                        .push("h", "up")
                        .push("d", "new folder")
                        .push("^r", "refresh")
                        .push("esc", "back");
                }
            }
            ReposMode::NewSession => {
                let target_active = self
                    .new_session
                    .as_ref()
                    .is_some_and(|ns| ns.branch_target.is_some());
                if target_active {
                    line.push("enter", "start").push("esc", "cancel");
                } else if self.new_session_filter_active() {
                    line.push("type", "to filter")
                        .push("enter", "done")
                        .push("esc", "done");
                } else {
                    match self.active_new_session_step() {
                        Some(NewSessionStep::Repo) => {
                            line.push("j/k", "move")
                                .push("enter", "choose")
                                .push("i", "filter")
                                .push("esc", "back")
                                .push("q", "close");
                        }
                        Some(NewSessionStep::Worktree) => {
                            line.push("j/k", "move")
                                .push("enter", "choose")
                                .push("i", "filter")
                                .push("a", "start")
                                .push("esc", "back")
                                .push("q", "close");
                        }
                        Some(NewSessionStep::Branch) => {
                            let kind = self
                                .new_session
                                .as_ref()
                                .and_then(|ns| ns.committed_kind.clone());
                            if kind.as_deref() == Some("new") {
                                line.push("j/k", "move")
                                    .push("enter", "start")
                                    .push("i", "filter")
                                    .push("a", "start")
                                    .push("esc", "back")
                                    .push("q", "close");
                            } else {
                                line.push("enter", "start")
                                    .push("esc", "back")
                                    .push("q", "close");
                            }
                        }
                        None => {
                            line.push("esc", "back").push("q", "close");
                        }
                    }
                }
            }
        }
        line
    }

    fn browse_row_line(
        &self,
        index: usize,
        width: usize,
        theme: &Theme,
        spinner_frame: &str,
    ) -> Line<'static> {
        let selectable = self.rows.get(index).is_some_and(|row| row.key().is_some());
        let selected = index == self.cursor && selectable;
        let base = if selected {
            Style::default()
                .bg(theme.selection)
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.foreground)
        };
        let accent = if selected {
            base
        } else {
            Style::default()
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD)
        };
        let muted = if selected {
            base
        } else {
            Style::default().fg(theme.muted)
        };
        let bold = base.add_modifier(Modifier::BOLD);
        let marker = if selected { "▸ " } else { "  " };
        let Some(row) = self.rows.get(index) else {
            return Line::default();
        };
        match &row.kind {
            ReposRowKind::Section(section) => {
                let label = match section {
                    ReposSection::Pinned => "Pinned",
                    ReposSection::Repositories => "Repositories",
                };
                Line::from(Span::styled(format!(" {label}"), accent))
            }
            ReposRowKind::Empty(empty) => {
                let text = match empty {
                    ReposEmpty::NoPinned => "  No pinned sessions",
                    ReposEmpty::NoRepos => "  No repositories · ⇧A adds one",
                };
                Line::from(Span::styled(text.to_string(), muted))
            }
            ReposRowKind::Pinned(pinned) => {
                if let Some(rename) = &self.inline_rename {
                    if rename.session_id == pinned.session.session_id {
                        return rename_line(&rename.buffer, "  ", selected, theme);
                    }
                }
                let slot = pinned.label.clone().unwrap_or_else(|| "·".to_string());
                let spans = vec![
                    Span::styled("  ".to_string(), base),
                    Span::styled(marker.to_string(), base),
                    Span::styled(format!("{slot} "), accent),
                    Span::styled(pinned.session.title.clone(), bold),
                ];
                let tail = activity_spans(&pinned.session.activity, selected, theme);
                let spinner = pinned.session.activity.active_turn.then_some(spinner_frame);
                finish_row(spans, tail, width, selected, theme, spinner)
            }
            ReposRowKind::Session(session) => {
                let indent = if session.host_id.is_some() {
                    "      "
                } else {
                    "    "
                };
                if let Some(rename) = &self.inline_rename {
                    if rename.session_id == session.session_id {
                        return rename_line(&rename.buffer, indent, selected, theme);
                    }
                }
                let mut spans = vec![
                    Span::styled(indent.to_string(), base),
                    Span::styled(marker.to_string(), base),
                    Span::styled(session.title.clone(), bold),
                ];
                if let Some(label) = session.pinned_label.as_deref() {
                    spans.push(Span::styled(format!("  [{label}]"), muted));
                }
                let tail = activity_spans(&session.activity, selected, theme);
                let spinner = session.activity.active_turn.then_some(spinner_frame);
                finish_row(spans, tail, width, selected, theme, spinner)
            }
            ReposRowKind::Repo(repo) => {
                let glyph = if repo.collapsed { "▸" } else { "▾" };
                let spans = vec![
                    Span::styled(format!(" {marker}"), base),
                    Span::styled(format!("{glyph} "), accent),
                    Span::styled(repo.label.clone(), bold),
                    Span::styled(format!("  ({})", repo.session_count), muted),
                ];
                finish_row(spans, Vec::new(), width, selected, theme, None)
            }
            ReposRowKind::RemoteHost(host) => {
                let glyph = if host.collapsed { "▸" } else { "▾" };
                let (status_glyph, status_color) = host_status_display(&host.status, theme);
                let status_style = if selected {
                    base.fg(status_color)
                } else {
                    Style::default().fg(status_color)
                };
                let mut spans = vec![
                    Span::styled(format!(" {marker}"), base),
                    Span::styled(format!("{glyph} "), accent),
                    Span::styled(host.label.clone(), bold),
                    Span::styled(format!(" {status_glyph}"), status_style),
                    Span::styled(format!(" ({})", host.repo_count), muted),
                ];
                if let Some(detail) = host.status_detail.as_deref() {
                    spans.push(Span::styled(format!(" {detail}"), muted));
                }
                finish_row(spans, Vec::new(), width, selected, theme, None)
            }
        }
    }

    fn render_browse(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let height = area.height as usize;
        if height == 0 || area.width == 0 {
            return;
        }
        let error_rows = usize::from(self.snapshot_error.is_some());
        let mut y = area.y;
        if let Some(error) = &self.snapshot_error {
            let line = Line::from(Span::styled(
                format!("Offline: {error}"),
                Style::default().fg(theme.error),
            ));
            frame.render_widget(
                Paragraph::new(line),
                Rect {
                    x: area.x,
                    y,
                    width: area.width,
                    height: 1,
                },
            );
            y = y.saturating_add(1);
        }
        let list_height = height.saturating_sub(error_rows);
        if list_height == 0 {
            return;
        }
        let list_area = Rect {
            x: area.x,
            y,
            width: area.width,
            height: list_height as u16,
        };
        self.scroll.clamp(self.cursor, self.rows.len(), list_height);
        let start = self.scroll.get();
        let spinner_frame = spinner::spinner_frame_now();
        let mut lines = Vec::with_capacity(list_height);
        let end = self.rows.len().min(start + list_height);
        for index in start..end {
            lines.push(self.browse_row_line(index, area.width as usize, theme, spinner_frame));
        }
        frame.render_widget(Paragraph::new(lines), list_area);
    }

    fn render_add_target(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let mut lines: Vec<Line<'static>> = vec![
            Line::from(Span::styled(
                "Add a repository".to_string(),
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
        ];
        let entries = [
            (
                "Local directory",
                "Browse folders on this machine and add a git repository",
            ),
            (
                "Remote host (SSH)",
                "Pick a remote host and browse its folders to add a remote repository",
            ),
        ];
        for (index, (title, description)) in entries.iter().enumerate() {
            let selected = index == self.add_target_cursor;
            let base = if selected {
                Style::default()
                    .bg(theme.selection)
                    .fg(theme.foreground)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.foreground)
            };
            let marker = if selected { "▸ " } else { "  " };
            lines.push(Line::from(vec![
                Span::styled(marker.to_string(), base),
                Span::styled((*title).to_string(), base),
                Span::styled(format!("  {description}"), Style::default().fg(theme.muted)),
            ]));
        }
        if self.register_loading {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "Adding repository…".to_string(),
                Style::default().fg(theme.muted),
            )));
        }
        if let Some(error) = &self.register_error {
            lines.push(Line::from(Span::styled(
                format!("Could not add repository: {error}"),
                Style::default().fg(theme.error),
            )));
        }
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn render_remote_hosts(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let total = self.snapshot.remote_hosts.len() + 1;
        if self.remote_host_cursor >= total {
            self.remote_host_cursor = total.saturating_sub(1);
        }
        let mut lines: Vec<Line<'static>> = vec![
            Line::from(Span::styled(
                "Choose a remote host".to_string(),
                Style::default()
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
        ];
        if self.snapshot.remote_hosts.is_empty() {
            lines.push(Line::from(Span::styled(
                "No remote hosts yet — add one to browse its folders".to_string(),
                Style::default().fg(theme.muted),
            )));
        }
        for (index, host) in self.snapshot.remote_hosts.iter().enumerate() {
            let selected = index == self.remote_host_cursor;
            let base = if selected {
                Style::default()
                    .bg(theme.selection)
                    .fg(theme.foreground)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.foreground)
            };
            let marker = if selected { "▸ " } else { "  " };
            let (glyph, color) = host_status_display(&host.status, theme);
            let status_style = if selected {
                base.fg(color)
            } else {
                Style::default().fg(color)
            };
            let mut spans = vec![
                Span::styled(marker.to_string(), base),
                Span::styled(host.label.clone(), base),
                Span::styled(format!(" {glyph}"), status_style),
                Span::styled(
                    format!(" {}", host.status),
                    Style::default().fg(theme.muted),
                ),
                Span::styled(
                    format!("  ({})", host.repos.len()),
                    Style::default().fg(theme.muted),
                ),
            ];
            if let Some(detail) = host.status_detail.as_deref() {
                spans.push(Span::styled(
                    format!(" {detail}"),
                    Style::default().fg(theme.muted),
                ));
            }
            lines.push(Line::from(spans));
        }
        let add_selected = self.remote_host_cursor == self.snapshot.remote_hosts.len();
        let add_base = if add_selected {
            Style::default()
                .bg(theme.selection)
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.foreground)
        };
        let add_marker = if add_selected { "▸ " } else { "  " };
        lines.push(Line::from(vec![
            Span::styled(add_marker.to_string(), add_base),
            Span::styled("Add new host…".to_string(), add_base),
            Span::styled(
                "  opens the /ssh add form".to_string(),
                Style::default().fg(theme.muted),
            ),
        ]));
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), area);
    }

    fn render_directory_picker(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let height = area.height as usize;
        if height == 0 || area.width == 0 {
            return;
        }
        let listing = self.directory_listing.clone();
        let entry_count = listing
            .as_ref()
            .map(|listing| listing.entries.len())
            .unwrap_or(0);
        if entry_count > 0 {
            self.directory.cursor = self.directory.cursor.min(entry_count - 1);
        }
        let path_label = listing
            .as_ref()
            .map(|listing| listing.path.clone())
            .unwrap_or_else(|| "~".to_string());
        let mut header: Vec<Span<'static>> = Vec::new();
        if let Some(host_id) = self.directory.host_id.as_deref() {
            let host = self
                .snapshot
                .remote_hosts
                .iter()
                .find(|host| host.host_id == host_id);
            let label = host
                .map(|host| host.label.clone())
                .unwrap_or_else(|| host_id.to_string());
            let (glyph, color) = host
                .map(|host| host_status_display(&host.status, theme))
                .unwrap_or(("○", crate::theme::traffic_light::inactive()));
            header.push(Span::styled(
                "Host: ".to_string(),
                Style::default().fg(theme.muted),
            ));
            header.push(Span::styled(
                label,
                Style::default()
                    .fg(theme.foreground)
                    .add_modifier(Modifier::BOLD),
            ));
            header.push(Span::styled(
                format!(" {glyph}"),
                Style::default().fg(color),
            ));
            header.push(Span::styled(
                "  ".to_string(),
                Style::default().fg(theme.muted),
            ));
        }
        header.push(Span::styled(
            "Path: ".to_string(),
            Style::default().fg(theme.muted),
        ));
        header.push(Span::styled(
            path_label,
            Style::default()
                .fg(theme.foreground)
                .add_modifier(Modifier::BOLD),
        ));
        if self.directory_loading {
            header.push(Span::styled(
                "  loading…".to_string(),
                Style::default().fg(theme.muted),
            ));
        }
        let mut top_lines: Vec<Line<'static>> = vec![Line::from(header)];
        if let Some(error) = &self.directory_error {
            top_lines.push(Line::from(Span::styled(
                format!("Error: {error}"),
                Style::default().fg(theme.error),
            )));
        }
        let mut bottom_lines: Vec<Line<'static>> = Vec::new();
        if let Some(field) = &self.directory.mkdir_field {
            bottom_lines.push(Line::from(vec![
                Span::styled(
                    "New folder: ".to_string(),
                    Style::default()
                        .fg(theme.muted)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{field}▏"),
                    Style::default()
                        .bg(theme.input_bg)
                        .fg(theme.accent_text)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
        } else if self.directory_create_loading {
            bottom_lines.push(Line::from(Span::styled(
                "Creating folder…".to_string(),
                Style::default().fg(theme.muted),
            )));
        }
        if let Some(error) = &self.directory_create_error {
            bottom_lines.push(Line::from(Span::styled(
                format!("Could not create folder: {error}"),
                Style::default().fg(theme.error),
            )));
        }
        if listing.as_ref().is_some_and(|listing| listing.truncated) {
            bottom_lines.push(Line::from(Span::styled(
                "… listing truncated".to_string(),
                Style::default().fg(theme.warning),
            )));
        }
        let top_rows = top_lines.len().min(height);
        let bottom_rows = bottom_lines.len().min(height.saturating_sub(top_rows));
        let list_height = height.saturating_sub(top_rows + bottom_rows);
        let mut start = 0usize;
        let mut body_lines: Vec<Line<'static>> = Vec::new();
        if let Some(listing) = &listing {
            if listing.entries.is_empty() {
                if !self.directory_loading {
                    body_lines.push(Line::from(Span::styled(
                        "No subdirectories · Enter adds this folder".to_string(),
                        Style::default().fg(theme.muted),
                    )));
                }
            } else {
                let cursor = self.directory.cursor.min(listing.entries.len() - 1);
                if list_height > 0 && cursor >= list_height {
                    start = cursor + 1 - list_height;
                }
                let end = listing.entries.len().min(start + list_height.max(1));
                for (index, entry) in listing.entries.iter().enumerate() {
                    if index < start || index >= end {
                        continue;
                    }
                    let selected = index == cursor;
                    let base = if selected {
                        Style::default()
                            .bg(theme.selection)
                            .fg(theme.foreground)
                            .add_modifier(Modifier::BOLD)
                    } else if entry.is_dir {
                        Style::default().fg(theme.primary)
                    } else {
                        Style::default().fg(theme.muted)
                    };
                    let marker = if selected { "▸ " } else { "  " };
                    let glyph = if entry.is_dir { "▸ " } else { "· " };
                    let label = if entry.is_dir {
                        format!("{}/", entry.name)
                    } else {
                        entry.name.clone()
                    };
                    body_lines.push(Line::from(vec![
                        Span::styled(marker.to_string(), base),
                        Span::styled(format!("{glyph}{label}"), base),
                    ]));
                }
            }
        } else if self.directory_loading {
            body_lines.push(Line::from(Span::styled(
                "Loading…".to_string(),
                Style::default().fg(theme.muted),
            )));
        } else {
            body_lines.push(Line::from(Span::styled(
                "Press ^r to retry".to_string(),
                Style::default().fg(theme.muted),
            )));
        }
        let mut top_rendered: Vec<Line<'static>> = top_lines.into_iter().take(top_rows).collect();
        if top_rows < 1 {
            top_rendered.clear();
        }
        if top_rows > 0 {
            frame.render_widget(
                Paragraph::new(top_rendered),
                Rect {
                    x: area.x,
                    y: area.y,
                    width: area.width,
                    height: top_rows as u16,
                },
            );
        }
        if list_height > 0 {
            let shown: Vec<Line<'static>> = body_lines.into_iter().take(list_height).collect();
            frame.render_widget(
                Paragraph::new(shown),
                Rect {
                    x: area.x,
                    y: area.y.saturating_add(top_rows as u16),
                    width: area.width,
                    height: list_height as u16,
                },
            );
        }
        if bottom_rows > 0 {
            let shown: Vec<Line<'static>> = bottom_lines.into_iter().take(bottom_rows).collect();
            frame.render_widget(
                Paragraph::new(shown),
                Rect {
                    x: area.x,
                    y: area.y.saturating_add((top_rows + list_height) as u16),
                    width: area.width,
                    height: bottom_rows as u16,
                },
            );
        }
    }

    fn repo_column_lines(&self, ns: &NewSessionState, active: bool, theme: &Theme) -> ColumnRender {
        let mut render = ColumnRender::default();
        let mut lines: Vec<Line<'static>> = Vec::new();
        let filter_visible = active && (ns.repo_insert || !ns.repo_filter.is_empty());
        if filter_visible {
            let caret = if ns.repo_insert { "▏" } else { "" };
            lines.push(Line::from(Span::styled(
                format!("Filter: {}{}", ns.repo_filter, caret),
                Style::default().fg(theme.primary),
            )));
        }
        let repos = self.new_session_repos();
        let positions = filtered_repo_positions(&repos, &ns.repo_filter);
        if repos.is_empty() {
            lines.push(Line::from(Span::styled(
                "No repositories",
                Style::default().fg(theme.muted),
            )));
        } else if positions.is_empty() {
            lines.push(Line::from(Span::styled(
                "No matches",
                Style::default().fg(theme.muted),
            )));
        } else {
            let cursor = ns.repo_cursor.min(positions.len() - 1);
            for (row_index, &repo_index) in positions.iter().enumerate() {
                let entry = &repos[repo_index];
                let repo = entry.repo;
                let is_cursor = row_index == cursor;
                let is_chosen = ns.repo_project_id.as_deref() == Some(repo.project_id.as_str());
                let base = if active && is_cursor {
                    Style::default()
                        .bg(theme.selection)
                        .fg(theme.foreground)
                        .add_modifier(Modifier::BOLD)
                } else if !active && is_chosen {
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.foreground)
                };
                let marker = if active {
                    if is_cursor {
                        "▸"
                    } else {
                        " "
                    }
                } else if is_chosen {
                    "●"
                } else {
                    " "
                };
                if active && is_cursor {
                    render.cursor_line = Some(lines.len());
                }
                let mut spans = vec![
                    Span::styled(format!("{marker} "), base),
                    Span::styled(repo.label.clone(), base),
                ];
                if let Some(host_label) = entry.host_label {
                    spans.push(Span::styled(
                        format!("  · {host_label}"),
                        Style::default().fg(theme.muted),
                    ));
                }
                lines.push(Line::from(spans));
            }
        }
        render.lines = lines;
        render
    }

    fn worktree_column_lines(
        &self,
        ns: &NewSessionState,
        active: bool,
        theme: &Theme,
    ) -> ColumnRender {
        let mut render = ColumnRender::default();
        let mut lines: Vec<Line<'static>> = Vec::new();
        if ns.repo_project_id.is_none() {
            lines.push(Line::from(Span::styled(
                "Choose a repository",
                Style::default().fg(theme.muted),
            )));
            render.lines = lines;
            return render;
        }
        let Some(options) = self.options_for_selected_repo() else {
            let text = if self.options_error.is_some() {
                "Options unavailable"
            } else {
                "Loading options…"
            };
            lines.push(Line::from(Span::styled(
                text.to_string(),
                Style::default().fg(theme.muted),
            )));
            render.lines = lines;
            return render;
        };
        let filter_visible = active && (ns.worktree_insert || !ns.worktree_filter.is_empty());
        if filter_visible {
            let caret = if ns.worktree_insert { "▏" } else { "" };
            lines.push(Line::from(Span::styled(
                format!("Filter: {}{}", ns.worktree_filter, caret),
                Style::default().fg(theme.primary),
            )));
        }
        let positions = filtered_worktree_positions(&options.worktrees, &ns.worktree_filter);
        if options.worktrees.is_empty() {
            lines.push(Line::from(Span::styled(
                "No worktrees available",
                Style::default().fg(theme.muted),
            )));
        } else if positions.is_empty() {
            lines.push(Line::from(Span::styled(
                "No matches",
                Style::default().fg(theme.muted),
            )));
        } else {
            let cursor = ns.worktree_cursor.min(positions.len() - 1);
            for (row_index, &option_index) in positions.iter().enumerate() {
                let option = &options.worktrees[option_index];
                let is_cursor = row_index == cursor;
                let is_chosen = ns.committed_kind.as_deref() == Some(option.kind.as_str())
                    && (option.kind != "existing"
                        || ns.committed_worktree_id.as_deref() == option.worktree_id.as_deref());
                let base = if active && is_cursor {
                    Style::default()
                        .bg(theme.selection)
                        .fg(theme.foreground)
                        .add_modifier(Modifier::BOLD)
                } else if !active && is_chosen {
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.foreground)
                };
                let marker = if active {
                    if is_cursor {
                        "▸"
                    } else {
                        " "
                    }
                } else if is_chosen {
                    "●"
                } else {
                    " "
                };
                if active && is_cursor {
                    render.cursor_line = Some(lines.len());
                }
                let detail = if options.limitation.is_some() && option.kind == "local" {
                    "remote root".to_string()
                } else {
                    worktree_detail(option)
                };
                let detail_style = if active && is_cursor {
                    base
                } else {
                    Style::default().fg(theme.muted)
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("{marker} "), base),
                    Span::styled(option.label.clone(), base),
                    Span::styled(format!("  {detail}"), detail_style),
                ]));
            }
        }
        if options.limitation.is_some() {
            lines.push(Line::from(Span::styled(
                "Managed worktrees unavailable (R006)".to_string(),
                Style::default().fg(theme.muted),
            )));
        }
        render.lines = lines;
        render
    }

    fn branch_column_lines(
        &self,
        ns: &NewSessionState,
        active: bool,
        theme: &Theme,
    ) -> ColumnRender {
        let mut render = ColumnRender::default();
        let mut lines: Vec<Line<'static>> = Vec::new();
        let Some(kind) = ns.committed_kind.as_deref() else {
            lines.push(Line::from(Span::styled(
                "Choose a worktree",
                Style::default().fg(theme.muted),
            )));
            render.lines = lines;
            return render;
        };
        let Some(options) = self.options_for_selected_repo() else {
            let text = if self.options_error.is_some() {
                "Options unavailable"
            } else {
                "Loading options…"
            };
            lines.push(Line::from(Span::styled(
                text.to_string(),
                Style::default().fg(theme.muted),
            )));
            render.lines = lines;
            return render;
        };
        if kind != "new" {
            let current = options
                .worktrees
                .iter()
                .find(|worktree| {
                    worktree.kind == kind
                        && (kind != "existing"
                            || worktree.worktree_id.as_deref()
                                == ns.committed_worktree_id.as_deref())
                })
                .and_then(|worktree| worktree.current_branch.clone())
                .unwrap_or_else(|| {
                    if options.limitation.is_some() {
                        "unavailable (R006)".to_string()
                    } else {
                        "detached HEAD".to_string()
                    }
                });
            lines.push(Line::from(vec![
                Span::styled(
                    "Current branch: ".to_string(),
                    Style::default().fg(theme.muted),
                ),
                Span::styled(
                    current,
                    Style::default()
                        .fg(theme.foreground)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
            render.lines = lines;
            return render;
        }
        let filter_visible = active && (ns.branch_insert || !ns.branch_filter.is_empty());
        if filter_visible {
            let caret = if ns.branch_insert { "▏" } else { "" };
            lines.push(Line::from(Span::styled(
                format!("Filter: {}{}", ns.branch_filter, caret),
                Style::default().fg(theme.primary),
            )));
        }
        let positions = filtered_branch_positions(&options.branches, &ns.branch_filter);
        if positions.is_empty() {
            lines.push(Line::from(Span::styled(
                "No branches",
                Style::default().fg(theme.muted),
            )));
        } else {
            let cursor = ns.branch_cursor.min(positions.len() - 1);
            let default_base = self.default_base_branch_for(options);
            for (row_index, &branch_index) in positions.iter().enumerate() {
                let branch = &options.branches[branch_index];
                let is_cursor = row_index == cursor;
                let base = if active && is_cursor {
                    Style::default()
                        .bg(theme.selection)
                        .fg(theme.foreground)
                        .add_modifier(Modifier::BOLD)
                } else if !active && is_cursor {
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.foreground)
                };
                let marker = if active {
                    if is_cursor {
                        "▸"
                    } else {
                        " "
                    }
                } else if is_cursor {
                    "●"
                } else {
                    " "
                };
                if active && is_cursor {
                    render.cursor_line = Some(lines.len());
                }
                let mut spans = vec![
                    Span::styled(format!("{marker} "), base),
                    Span::styled(branch.name.clone(), base),
                ];
                if !branch.is_new_branch {
                    let mut tags: Vec<&str> = Vec::new();
                    if default_base.as_deref() == Some(branch.name.as_str()) {
                        tags.push("default");
                    }
                    if branch.is_current {
                        tags.push("current");
                    }
                    if !tags.is_empty() {
                        let tag_style = if active && is_cursor {
                            base
                        } else {
                            Style::default().fg(theme.muted)
                        };
                        spans.push(Span::styled(format!("  ({})", tags.join(", ")), tag_style));
                    }
                }
                lines.push(Line::from(spans));
            }
        }
        render.lines = lines;
        render
    }

    fn render_new_session(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let Some(ns) = self.new_session.clone() else {
            return;
        };
        let height = area.height as usize;
        if height == 0 || area.width == 0 {
            return;
        }
        let repo_column = self.repo_column_lines(&ns, ns.step == NewSessionStep::Repo, theme);
        let worktree_column =
            self.worktree_column_lines(&ns, ns.step == NewSessionStep::Worktree, theme);
        let branch_column = self.branch_column_lines(&ns, ns.step == NewSessionStep::Branch, theme);
        let mut status: Vec<Line<'static>> = Vec::new();
        if let Some(field) = &ns.branch_target {
            let base = self
                .default_base_branch()
                .unwrap_or_else(|| "default".to_string());
            status.push(Line::from(vec![
                Span::styled(
                    format!("Base: {base}  New branch: "),
                    Style::default().fg(theme.muted),
                ),
                Span::styled(
                    format!("{field}▏"),
                    Style::default()
                        .bg(theme.input_bg)
                        .fg(theme.accent_text)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
        }
        if let Some(error) = &self.options_error {
            status.push(Line::from(Span::styled(
                format!("Could not load options: {error}"),
                Style::default().fg(theme.error),
            )));
        }
        if let Some(limitation) = self
            .options_for_selected_repo()
            .and_then(|options| options.limitation.clone())
        {
            status.push(Line::from(Span::styled(
                limitation,
                Style::default().fg(theme.warning),
            )));
        }
        if let Some(error) = &self.new_session_error {
            status.push(Line::from(Span::styled(
                format!("Could not start session: {error}"),
                Style::default().fg(theme.error),
            )));
        }
        if self.new_session_loading {
            status.push(Line::from(Span::styled(
                "Starting session…".to_string(),
                Style::default().fg(theme.muted),
            )));
        }
        let status_rows = status.len().min(height);
        let columns_height = height.saturating_sub(status_rows);
        if columns_height > 0 {
            if area.width >= 54 {
                let gap: u16 = 2;
                let usable = area.width.saturating_sub(gap * 2);
                let column_width = usable / 3;
                let rects = [
                    Rect {
                        x: area.x,
                        y: area.y,
                        width: column_width,
                        height: columns_height as u16,
                    },
                    Rect {
                        x: area.x + column_width + gap,
                        y: area.y,
                        width: column_width,
                        height: columns_height as u16,
                    },
                    Rect {
                        x: area.x + (column_width + gap) * 2,
                        y: area.y,
                        width: area.width.saturating_sub((column_width + gap) * 2),
                        height: columns_height as u16,
                    },
                ];
                draw_new_session_column(
                    frame,
                    rects[0],
                    "Repositories",
                    ns.step == NewSessionStep::Repo,
                    &repo_column,
                    theme,
                );
                draw_new_session_column(
                    frame,
                    rects[1],
                    "Worktree",
                    ns.step == NewSessionStep::Worktree,
                    &worktree_column,
                    theme,
                );
                draw_new_session_column(
                    frame,
                    rects[2],
                    "Branch",
                    ns.step == NewSessionStep::Branch,
                    &branch_column,
                    theme,
                );
            } else {
                let columns_area = Rect {
                    x: area.x,
                    y: area.y,
                    width: area.width,
                    height: columns_height as u16,
                };
                match ns.step {
                    NewSessionStep::Repo => draw_new_session_column(
                        frame,
                        columns_area,
                        "Repositories",
                        true,
                        &repo_column,
                        theme,
                    ),
                    NewSessionStep::Worktree => draw_new_session_column(
                        frame,
                        columns_area,
                        "Worktree",
                        true,
                        &worktree_column,
                        theme,
                    ),
                    NewSessionStep::Branch => draw_new_session_column(
                        frame,
                        columns_area,
                        "Branch",
                        true,
                        &branch_column,
                        theme,
                    ),
                }
            }
        }
        if status_rows > 0 {
            let shown: Vec<Line<'static>> = status.into_iter().take(status_rows).collect();
            frame.render_widget(
                Paragraph::new(shown),
                Rect {
                    x: area.x,
                    y: area.y.saturating_add(columns_height as u16),
                    width: area.width,
                    height: status_rows as u16,
                },
            );
        }
    }

    fn render_body(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.height == 0 || area.width == 0 {
            return;
        }
        self.visible_height = area.height as usize;
        match self.mode {
            ReposMode::Browse => self.render_browse(frame, area, theme),
            ReposMode::AddTarget => self.render_add_target(frame, area, theme),
            ReposMode::RemoteHosts => self.render_remote_hosts(frame, area, theme),
            ReposMode::DirectoryPicker => self.render_directory_picker(frame, area, theme),
            ReposMode::NewSession => self.render_new_session(frame, area, theme),
        }
    }

    fn handle_key_for_mode(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        match self.mode {
            ReposMode::Browse => self.handle_browse_key(key),
            ReposMode::AddTarget => self.handle_add_target_key(key),
            ReposMode::RemoteHosts => self.handle_remote_hosts_key(key),
            ReposMode::DirectoryPicker => self.handle_directory_key(key),
            ReposMode::NewSession => self.handle_new_session_key(key),
        }
    }
}

impl Component for ReposDialog {
    fn dialog_esc_disposition(&self) -> DialogEscDisposition {
        if self.mode == ReposMode::Browse && self.inline_rename.is_none() {
            DialogEscDisposition::CloseInNormal
        } else {
            DialogEscDisposition::PreserveInsert
        }
    }

    /// Only an idle view yields the pane gesture: every inline field
    /// (rename, new-session filters, new-branch name, new-folder name)
    /// keeps Shift+H/J/K/L as text instead of docking the box.
    fn docks_as_viewer(&self) -> bool {
        match self.mode {
            ReposMode::Browse => self.inline_rename.is_none(),
            ReposMode::AddTarget | ReposMode::RemoteHosts => true,
            ReposMode::DirectoryPicker => self.directory.mkdir_field.is_none(),
            ReposMode::NewSession => {
                !(self.new_session_filter_active()
                    || self
                        .new_session
                        .as_ref()
                        .is_some_and(|ns| ns.branch_target.is_some()))
            }
        }
    }

    fn keymap_hint_line(&self) -> Option<HintLine> {
        Some(self.hint_line())
    }

    fn render_in_panel(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        let inner = Section::plain(theme)
            .frame(SectionFrame::Hosted)
            .draw(area, frame.buffer_mut());
        self.render_body(frame, inner, theme);
    }

    fn preferred_area(&self, available: Rect) -> Rect {
        centered_rect(72, 76, available)
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<TuiMsg> {
        self.handle_key_for_mode(key)
    }

    fn update(&mut self, msg: TuiMsg) -> Option<TuiMsg> {
        match msg {
            TuiMsg::CloseDialog => Some(TuiMsg::CloseDialog),
            _ => None,
        }
    }

    fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Arc<Theme>) {
        if area.height < 3 {
            return;
        }
        let title = self.title();
        let hint = self.hint_line().render(0);
        let section = Section::verbatim(&title, theme).focused(true).hint(&hint);
        let inner = section.draw(area, frame.buffer_mut());
        self.render_body(frame, inner, theme);
    }

    fn dialog_type(&self) -> DialogType {
        DialogType::Repos
    }
}

fn repo_collapse_key(host_id: Option<&str>, project_id: &str) -> String {
    match host_id {
        Some(host_id) => format!("remote_repo:{host_id}:{project_id}"),
        None => format!("repo:{project_id}"),
    }
}

fn host_collapse_key(host_id: &str) -> String {
    format!("host:{host_id}")
}

fn session_row_from(
    session: &PanelSessionRowDto,
    host_id: Option<String>,
    fallback_project_id: &str,
) -> SessionRow {
    SessionRow {
        session_id: session.session_id.clone(),
        project_id: if session.project_id.is_empty() {
            fallback_project_id.to_string()
        } else {
            session.project_id.clone()
        },
        title: session.title.clone(),
        pinned_label: session.pin_label.clone(),
        activity: session.activity.clone(),
        host_id,
    }
}

fn snapshot_has_session(snapshot: &ReposPanelSnapshotDto, session_id: &str) -> bool {
    snapshot
        .pinned
        .iter()
        .any(|pinned| pinned.session.session_id == session_id)
        || snapshot.repositories.iter().any(|repo| {
            repo.sessions
                .iter()
                .any(|session| session.session_id == session_id)
        })
        || snapshot.remote_hosts.iter().any(|host| {
            host.repos.iter().any(|repo| {
                repo.sessions
                    .iter()
                    .any(|session| session.session_id == session_id)
            })
        })
}

fn filtered_repo_positions(repos: &[SessionRepo<'_>], filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    repos
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            needle.is_empty()
                || entry.repo.label.to_lowercase().contains(&needle)
                || entry.repo.root.to_lowercase().contains(&needle)
                || entry
                    .host_label
                    .is_some_and(|label| label.to_lowercase().contains(&needle))
        })
        .map(|(index, _)| index)
        .collect()
}

fn repo_position_in_filtered(
    repos: &[SessionRepo<'_>],
    filter: &str,
    project_id: &str,
) -> Option<usize> {
    filtered_repo_positions(repos, filter)
        .into_iter()
        .position(|index| repos[index].repo.project_id == project_id)
}

fn worktree_matches(option: &RepoWorktreeOptionDto, kind: &str, worktree_id: Option<&str>) -> bool {
    if option.kind != kind {
        return false;
    }
    if kind == "existing" {
        option.worktree_id.as_deref() == worktree_id
    } else {
        true
    }
}

fn filtered_worktree_positions(worktrees: &[RepoWorktreeOptionDto], filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    worktrees
        .iter()
        .enumerate()
        .filter(|(_, option)| {
            if needle.is_empty() {
                return true;
            }
            option.label.to_lowercase().contains(&needle)
                || option.kind.to_lowercase().contains(&needle)
                || option
                    .path
                    .as_deref()
                    .is_some_and(|path| path.to_lowercase().contains(&needle))
                || option
                    .current_branch
                    .as_deref()
                    .is_some_and(|branch| branch.to_lowercase().contains(&needle))
        })
        .map(|(index, _)| index)
        .collect()
}

fn worktree_position_in_filtered(
    worktrees: &[RepoWorktreeOptionDto],
    filter: &str,
    kind: &str,
    worktree_id: Option<&str>,
) -> Option<usize> {
    filtered_worktree_positions(worktrees, filter)
        .into_iter()
        .position(|index| worktree_matches(&worktrees[index], kind, worktree_id))
        .or_else(|| {
            if kind == "new" {
                filtered_worktree_positions(worktrees, filter)
                    .into_iter()
                    .position(|index| worktrees[index].kind == "new")
            } else {
                None
            }
        })
}

fn filtered_branch_positions(branches: &[RepoBranchOptionDto], filter: &str) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    branches
        .iter()
        .enumerate()
        .filter(|(_, branch)| {
            branch.is_new_branch
                || needle.is_empty()
                || branch.name.to_lowercase().contains(&needle)
        })
        .map(|(index, _)| index)
        .collect()
}

fn branch_position_in_filtered(
    branches: &[RepoBranchOptionDto],
    filter: &str,
    default_base: Option<&str>,
) -> usize {
    let positions = filtered_branch_positions(branches, filter);
    for (position, &index) in positions.iter().enumerate() {
        let branch = &branches[index];
        if !branch.is_new_branch && default_base == Some(branch.name.as_str()) {
            return position;
        }
    }
    let base_position = positions
        .iter()
        .position(|&index| !branches[index].is_new_branch);
    match base_position {
        Some(position) => position,
        None => positions.len().saturating_sub(1),
    }
}

fn start_message(
    project_id: String,
    kind: String,
    worktree_id: Option<String>,
    base_branch: Option<String>,
    target_branch: Option<String>,
) -> Option<TuiMsg> {
    if kind == "new" {
        Some(TuiMsg::ReposStartNewSession {
            project_id,
            worktree_kind: "new".to_string(),
            worktree_id: None,
            base_branch,
            target_branch,
        })
    } else {
        Some(TuiMsg::ReposStartNewSession {
            project_id,
            worktree_kind: kind,
            worktree_id,
            base_branch: None,
            target_branch: None,
        })
    }
}

fn worktree_detail(option: &RepoWorktreeOptionDto) -> String {
    match option.kind.as_str() {
        "local" => format!(
            "local · {}",
            option.current_branch.as_deref().unwrap_or("detached")
        ),
        "new" => "new worktree".to_string(),
        _ => {
            let branch = option
                .current_branch
                .as_deref()
                .or_else(|| option.path.as_deref().map(root_basename))
                .unwrap_or("worktree");
            format!("existing · {branch}")
        }
    }
}

/// Traffic-light status colours for the panel (RP001 bubbles and host status
/// glyphs), independent of a theme's semantic slots.
fn activity_bubble_color(bubble: ReposActivityBubble, theme: &Theme) -> Color {
    match bubble {
        ReposActivityBubble::Completed => crate::theme::traffic_light::good(theme),
        ReposActivityBubble::Partial => crate::theme::traffic_light::partial(theme),
        ReposActivityBubble::Error => crate::theme::traffic_light::error(theme),
        ReposActivityBubble::Open => crate::theme::traffic_light::inactive(),
    }
}

fn host_status_display(status: &str, theme: &Theme) -> (&'static str, Color) {
    match status {
        "connected" => ("●", crate::theme::traffic_light::good(theme)),
        "error" => ("✕", crate::theme::traffic_light::error(theme)),
        _ => ("○", crate::theme::traffic_light::inactive()),
    }
}

fn activity_spans(
    activity: &SessionActivityDto,
    selected: bool,
    theme: &Theme,
) -> Vec<Span<'static>> {
    let bubble = ReposActivityBubble::from_activity(activity);
    let color = activity_bubble_color(bubble, theme);
    let style = if selected {
        Style::default().bg(theme.selection).fg(color)
    } else {
        Style::default().fg(color)
    };
    let mut spans = vec![Span::styled(format!(" {}", bubble.glyph()), style)];
    if activity.active_subagents > 0 {
        let subagent_style = if selected {
            Style::default().bg(theme.selection).fg(theme.muted)
        } else {
            Style::default().fg(theme.muted)
        };
        spans.push(Span::styled(
            format!(" +{}", activity.active_subagents),
            subagent_style,
        ));
    }
    spans
}

fn rename_line(buffer: &str, indent: &str, selected: bool, theme: &Theme) -> Line<'static> {
    let base = if selected {
        Style::default()
            .bg(theme.selection)
            .fg(theme.foreground)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.foreground)
    };
    let field_style = Style::default()
        .bg(theme.input_bg)
        .fg(theme.accent_text)
        .add_modifier(Modifier::BOLD);
    Line::from(vec![
        Span::styled(format!("{indent}▸ "), base),
        Span::styled("Rename: ".to_string(), base.fg(theme.muted)),
        Span::styled(format!("{buffer}▏"), field_style),
    ])
}

fn finish_row(
    spans: Vec<Span<'static>>,
    tail: Vec<Span<'static>>,
    width: usize,
    selected: bool,
    theme: &Theme,
    spinner: Option<&str>,
) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let base = if selected {
        Style::default()
            .bg(theme.selection)
            .fg(theme.foreground)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.foreground)
    };
    let spinner_width = usize::from(spinner.is_some());
    let content_width = width.saturating_sub(spinner_width);
    let tail_width = tail
        .iter()
        .map(|span| UnicodeWidthStr::width(span.content.as_ref()))
        .sum::<usize>();
    let (tail, tail_width) = if tail_width > content_width {
        take_spans(tail, content_width)
    } else {
        (tail, tail_width)
    };
    let target = content_width.saturating_sub(tail_width);
    let (mut out, used) = take_spans(spans, target);
    if used < target {
        out.push(Span::styled(" ".repeat(target - used), base));
    }
    out.extend(tail);
    if let Some(spinner) = spinner {
        let spinner_style = if selected {
            Style::default()
                .bg(theme.selection)
                .fg(theme.primary)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.primary)
        };
        out.push(Span::styled(spinner.to_string(), spinner_style));
    }
    Line::from(out)
}

fn take_spans(spans: Vec<Span<'static>>, target: usize) -> (Vec<Span<'static>>, usize) {
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    for span in spans {
        if used >= target {
            break;
        }
        let style = span.style;
        let content = span.content.as_ref();
        let remaining = target - used;
        let content_width = UnicodeWidthStr::width(content);
        if content_width <= remaining {
            used += content_width;
            out.push(Span::styled(content.to_string(), style));
        } else {
            let mut cut = String::new();
            let mut cut_width = 0usize;
            for character in content.chars() {
                let character_width = UnicodeWidthChar::width(character).unwrap_or(0);
                if cut_width + character_width > remaining {
                    break;
                }
                cut.push(character);
                cut_width += character_width;
            }
            if !cut.is_empty() {
                out.push(Span::styled(cut, style));
                used += cut_width;
            }
            break;
        }
    }
    (out, used)
}

fn draw_new_session_column(
    frame: &mut Frame,
    rect: Rect,
    title: &str,
    active: bool,
    column: &ColumnRender,
    theme: &Arc<Theme>,
) {
    if rect.height == 0 || rect.width == 0 {
        return;
    }
    let marker = if active { "▸ " } else { "  " };
    let title_style = if active {
        Style::default()
            .fg(theme.primary)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(theme.muted)
            .add_modifier(Modifier::BOLD)
    };
    let title_line = Line::from(Span::styled(format!("{marker}{title}"), title_style));
    frame.render_widget(
        Paragraph::new(title_line),
        Rect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: 1,
        },
    );
    if rect.height <= 1 {
        return;
    }
    let body_height = rect.height as usize - 1;
    let total = column.lines.len();
    let start = match column.cursor_line {
        Some(cursor) if cursor >= body_height => cursor + 1 - body_height,
        _ => 0,
    };
    let start = start.min(total);
    let end = (start + body_height).min(total);
    if start < end {
        let body_lines: Vec<Line<'static>> = column.lines[start..end].to_vec();
        frame.render_widget(
            Paragraph::new(body_lines),
            Rect {
                x: rect.x,
                y: rect.y.saturating_add(1),
                width: rect.width,
                height: body_height as u16,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::component::Component;
    use codegg::protocol::dto::RemoteHostGroupDto;
    use codegg::protocol::dto::RepoKindDto;
    use codegg::protocol::dto::SessionActivityStateDto;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn theme() -> Arc<Theme> {
        Arc::new(Theme::dark())
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn shift(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::SHIFT)
    }

    fn ctrl(character: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(character), KeyModifiers::CONTROL)
    }

    fn session_row(
        id: &str,
        title: &str,
        project_id: &str,
        state: SessionActivityStateDto,
        active_turn: bool,
    ) -> PanelSessionRowDto {
        PanelSessionRowDto {
            session_id: id.to_string(),
            title: title.to_string(),
            project_id: project_id.to_string(),
            workspace_id: None,
            directory: format!("/work/{project_id}"),
            updated_at: 1,
            pinned: false,
            pin_order: None,
            pin_label: None,
            activity: SessionActivityDto {
                state,
                active_turn,
                active_subagents: 0,
            },
        }
    }

    fn repo_group(
        project_id: &str,
        label: &str,
        sessions: Vec<PanelSessionRowDto>,
    ) -> RepoGroupDto {
        RepoGroupDto {
            project_id: project_id.to_string(),
            label: label.to_string(),
            root: format!("/work/{label}"),
            root_workspace_id: None,
            kind: RepoKindDto::Local,
            remote_host_id: None,
            sessions,
        }
    }

    fn snapshot(
        repos: Vec<RepoGroupDto>,
        pinned: Vec<PinnedSessionRowDto>,
        remote_hosts: Vec<RemoteHostGroupDto>,
    ) -> ReposPanelSnapshotDto {
        ReposPanelSnapshotDto {
            generation: 1,
            pinned,
            repositories: repos,
            remote_hosts,
        }
    }

    fn state_with(snapshot: ReposPanelSnapshotDto) -> ReposState {
        let mut state = ReposState::new();
        state.adopt_snapshot(snapshot);
        state
    }

    fn dialog_for(state: &mut ReposState) -> ReposDialog {
        ReposDialog::new(theme(), state)
    }

    fn options_for(
        project_id: &str,
        label: &str,
        with_existing: bool,
    ) -> ReposNewSessionOptionsDto {
        let mut worktrees = vec![
            RepoWorktreeOptionDto {
                kind: "local".to_string(),
                worktree_id: None,
                workspace_id: Some(format!("ws-{project_id}")),
                path: Some(format!("/work/{label}")),
                label: "Local root".to_string(),
                current_branch: Some("main".to_string()),
            },
            RepoWorktreeOptionDto {
                kind: "new".to_string(),
                worktree_id: None,
                workspace_id: None,
                path: None,
                label: "New worktree".to_string(),
                current_branch: None,
            },
        ];
        if with_existing {
            worktrees.push(RepoWorktreeOptionDto {
                kind: "existing".to_string(),
                worktree_id: Some(format!("wt-{project_id}")),
                workspace_id: Some(format!("ws-{project_id}-wt")),
                path: Some(format!("/work/{label}-wt")),
                label: "feature/existing".to_string(),
                current_branch: Some("feature/existing".to_string()),
            });
        }
        ReposNewSessionOptionsDto {
            project_id: project_id.to_string(),
            repo_label: label.to_string(),
            root: format!("/work/{label}"),
            root_workspace_id: Some(format!("ws-{project_id}")),
            worktrees,
            branches: vec![
                RepoBranchOptionDto {
                    name: "main".to_string(),
                    is_current: true,
                    is_new_branch: false,
                },
                RepoBranchOptionDto {
                    name: "dev".to_string(),
                    is_current: false,
                    is_new_branch: false,
                },
                RepoBranchOptionDto {
                    name: "New branch…".to_string(),
                    is_current: false,
                    is_new_branch: true,
                },
            ],
            default_branch: Some("main".to_string()),
            default_worktree_kind: "new".to_string(),
            limitation: None,
        }
    }

    fn remote_repo_group(
        project_id: &str,
        label: &str,
        host_id: &str,
        sessions: Vec<PanelSessionRowDto>,
    ) -> RepoGroupDto {
        RepoGroupDto {
            project_id: project_id.to_string(),
            label: label.to_string(),
            root: format!("/srv/{label}"),
            root_workspace_id: Some(format!("ws-{project_id}")),
            kind: RepoKindDto::Remote,
            remote_host_id: Some(host_id.to_string()),
            sessions,
        }
    }

    fn remote_host_group(
        host_id: &str,
        label: &str,
        status: &str,
        status_detail: Option<&str>,
        repos: Vec<RepoGroupDto>,
    ) -> RemoteHostGroupDto {
        RemoteHostGroupDto {
            host_id: host_id.to_string(),
            label: label.to_string(),
            status: status.to_string(),
            status_detail: status_detail.map(str::to_string),
            repos,
        }
    }

    fn remote_options_for(project_id: &str, label: &str) -> ReposNewSessionOptionsDto {
        ReposNewSessionOptionsDto {
            project_id: project_id.to_string(),
            repo_label: label.to_string(),
            root: format!("/srv/{label}"),
            root_workspace_id: Some(format!("ws-{project_id}")),
            worktrees: vec![RepoWorktreeOptionDto {
                kind: "local".to_string(),
                worktree_id: None,
                workspace_id: Some(format!("ws-{project_id}")),
                path: Some(format!("/srv/{label}")),
                label: "Remote root".to_string(),
                current_branch: None,
            }],
            branches: Vec::new(),
            default_branch: None,
            default_worktree_kind: "local".to_string(),
            limitation: Some(
                "Remote branches and managed worktrees require remote Git support (R006); sessions start at the remote root."
                    .to_string(),
            ),
        }
    }

    fn deliver_options(state: &mut ReposState, options: ReposNewSessionOptionsDto) {
        let project_id = options.project_id.clone();
        let generation = state
            .begin_options_request(&project_id)
            .expect("options request");
        assert!(state.apply_options(generation, &project_id, Some(options), None));
    }

    fn apply_listing(state: &mut ReposState, listing: ReposDirectoryListDto) {
        let host_id = listing.host_id.clone();
        let generation = state.begin_directory_request(host_id.as_deref());
        assert!(state.apply_directory(generation, Some(listing), None));
    }

    fn render_text(dialog: &mut ReposDialog, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        let theme = dialog.theme.clone();
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        buffer
            .content
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn rows_group_pinned_and_collapse_repositories() {
        let pinned = PinnedSessionRowDto {
            ordinal: 0,
            label: Some("1".to_string()),
            session: session_row(
                "s-pin",
                "Pinned one",
                "p1",
                SessionActivityStateDto::Open,
                false,
            ),
        };
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![
                    session_row("s1", "First", "p1", SessionActivityStateDto::Open, false),
                    session_row("s2", "Second", "p1", SessionActivityStateDto::Open, false),
                ],
            )],
            vec![pinned],
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        assert_eq!(
            dialog.rows.iter().filter(|row| row.key().is_some()).count(),
            4,
            "pinned session, repository header and two sessions are selectable"
        );
        assert!(matches!(
            dialog.rows[0].kind,
            ReposRowKind::Section(ReposSection::Pinned)
        ));
        assert!(matches!(
            dialog.rows[2].kind,
            ReposRowKind::Section(ReposSection::Repositories)
        ));
        assert_eq!(
            dialog.current_key(),
            Some(ReposRowKey::Session {
                host_id: None,
                project_id: "p1".to_string(),
                session_id: "s-pin".to_string(),
            })
        );
        dialog.select_key(&ReposRowKey::Repo {
            host_id: None,
            project_id: "p1".to_string(),
        });
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(
            dialog
                .rows
                .iter()
                .filter(|row| matches!(row.kind, ReposRowKind::Session(_)))
                .count(),
            0,
            "collapsed repository hides its sessions"
        );
        assert!(dialog.collapsed.contains("repo:p1"));
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(
            dialog
                .rows
                .iter()
                .filter(|row| matches!(row.kind, ReposRowKind::Session(_)))
                .count(),
            2,
            "expanded repository shows its sessions again"
        );
    }

    #[test]
    fn session_keys_emit_their_intents() {
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![session_row(
                    "s1",
                    "First",
                    "p1",
                    SessionActivityStateDto::Open,
                    false,
                )],
            )],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Session {
            host_id: None,
            project_id: "p1".to_string(),
            session_id: "s1".to_string(),
        });
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('p'))),
            Some(TuiMsg::ReposPinToggle { session_id }) if session_id == "s1"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('a'))),
            Some(TuiMsg::ConfirmArchiveSession { session_id, unarchive: false }) if session_id == "s1"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Delete)),
            Some(TuiMsg::ConfirmDeleteSession { session_id }) if session_id == "s1"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Backspace)),
            Some(TuiMsg::ConfirmDeleteSession { session_id }) if session_id == "s1"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('f'))),
            Some(TuiMsg::ReposForkSession { session_id }) if session_id == "s1"
        ));
        assert!(matches!(
            dialog.handle_key(shift(KeyCode::Char('F'))),
            Some(TuiMsg::ReposForkNewWorktree { session_id, project_id })
                if session_id == "s1" && project_id == "p1"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposActivateSession { session_id }) if session_id == "s1"
        ));
        assert!(matches!(
            dialog.handle_key(ctrl('r')),
            Some(TuiMsg::ReposRefresh)
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('q'))),
            Some(TuiMsg::ReposClose)
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Esc)),
            Some(TuiMsg::CloseDialog)
        ));
        assert!(matches!(
            dialog.handle_key(shift(KeyCode::Char('Q'))),
            Some(TuiMsg::CloseDialog)
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('n'))),
            Some(TuiMsg::ReposNewSessionOpen { project_id: Some(project_id) }) if project_id == "p1"
        ));
        assert_eq!(dialog.mode, ReposMode::NewSession);
    }

    #[test]
    fn inline_rename_submits_changed_title_and_cancels_on_blank_or_escape() {
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![session_row(
                    "s1",
                    "First",
                    "p1",
                    SessionActivityStateDto::Open,
                    false,
                )],
            )],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Session {
            host_id: None,
            project_id: "p1".to_string(),
            session_id: "s1".to_string(),
        });
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
        assert!(dialog.handle_key(key(KeyCode::Char('r'))).is_none());
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        assert!(dialog.handle_key(key(KeyCode::Char('!'))).is_none());
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposRenameSession { session_id, new_title })
                if session_id == "s1" && new_title == "First!"
        ));
        assert!(dialog.inline_rename.is_none());
        assert!(dialog.handle_key(key(KeyCode::Char('r'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert!(dialog.inline_rename.is_none());
        assert!(dialog.handle_key(key(KeyCode::Char('r'))).is_none());
        for _ in 0..8 {
            assert!(dialog.handle_key(key(KeyCode::Backspace)).is_none());
        }
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.inline_rename.is_none());
    }

    #[test]
    fn text_entry_modes_do_not_offer_the_docking_gesture() {
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![session_row(
                    "s1",
                    "First",
                    "p1",
                    SessionActivityStateDto::Open,
                    false,
                )],
            )],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Session {
            host_id: None,
            project_id: "p1".to_string(),
            session_id: "s1".to_string(),
        });
        assert!(dialog.docks_as_viewer());
        assert!(dialog.handle_key(key(KeyCode::Char('r'))).is_none());
        assert!(!dialog.docks_as_viewer());
        for character in "Alpha Keep".chars() {
            let event = if character.is_ascii_uppercase() {
                shift(KeyCode::Char(character))
            } else {
                key(KeyCode::Char(character))
            };
            assert!(dialog.handle_key(event).is_none());
        }
        assert_eq!(
            dialog
                .inline_rename
                .as_ref()
                .map(|rename| rename.buffer.as_str()),
            Some("FirstAlpha Keep")
        );
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert!(dialog.docks_as_viewer());

        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('n'))),
            Some(TuiMsg::ReposNewSessionOpen { .. })
        ));
        assert!(dialog.docks_as_viewer());
        assert!(dialog.handle_key(key(KeyCode::Char('i'))).is_none());
        assert!(!dialog.docks_as_viewer());
        assert!(dialog.handle_key(shift(KeyCode::Char('K'))).is_none());
        let ns = dialog.new_session.as_ref().expect("new session state");
        assert_eq!(ns.repo_filter, "K");
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert!(dialog.docks_as_viewer());

        dialog.mode = ReposMode::NewSession;
        dialog.new_session = Some(NewSessionState::default());
        if let Some(ns) = dialog.new_session.as_mut() {
            ns.branch_target = Some(String::new());
        }
        assert!(!dialog.docks_as_viewer());

        dialog.mode = ReposMode::DirectoryPicker;
        apply_listing(
            &mut state,
            ReposDirectoryListDto {
                host_id: None,
                path: "/home/me".to_string(),
                parent: None,
                entries: Vec::new(),
                truncated: false,
            },
        );
        dialog.adopt(&mut state);
        assert!(dialog.docks_as_viewer());
        assert!(dialog.handle_key(key(KeyCode::Char('d'))).is_none());
        assert_eq!(dialog.directory.mkdir_field.as_deref(), Some(""));
        assert!(!dialog.docks_as_viewer());
        assert!(dialog.handle_key(shift(KeyCode::Char('K'))).is_none());
        assert_eq!(dialog.directory.mkdir_field.as_deref(), Some("K"));
    }

    #[test]
    fn repository_header_actions_and_add_target_flow() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Repo {
            host_id: None,
            project_id: "p1".to_string(),
        });
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Delete)),
            Some(TuiMsg::ReposRequestRemove { project_id, label })
                if project_id == "p1" && label == "alpha"
        ));
        assert!(dialog.handle_key(shift(KeyCode::Char('A'))).is_none());
        assert_eq!(dialog.mode, ReposMode::AddTarget);
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert_eq!(dialog.add_target_cursor, 1);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(dialog.mode, ReposMode::RemoteHosts);
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert_eq!(dialog.mode, ReposMode::AddTarget);
        assert!(dialog.handle_key(key(KeyCode::Char('k'))).is_none());
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            message,
            Some(TuiMsg::ReposDirectoryRequest {
                host_id: None,
                path: None
            })
        ));
        assert_eq!(dialog.mode, ReposMode::DirectoryPicker);
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert_eq!(dialog.mode, ReposMode::AddTarget);
    }

    #[test]
    fn directory_picker_navigates_mkdir_and_selects() {
        let mut state = state_with(snapshot(Vec::new(), Vec::new(), Vec::new()));
        let mut dialog = dialog_for(&mut state);
        dialog.mode = ReposMode::DirectoryPicker;
        apply_listing(
            &mut state,
            ReposDirectoryListDto {
                host_id: None,
                path: "/home/me".to_string(),
                parent: Some("/home".to_string()),
                entries: vec![
                    codegg::protocol::dto::ReposDirectoryEntryDto {
                        name: "proj".to_string(),
                        path: "/home/me/proj".to_string(),
                        is_dir: true,
                    },
                    codegg::protocol::dto::ReposDirectoryEntryDto {
                        name: "notes".to_string(),
                        path: "/home/me/notes".to_string(),
                        is_dir: false,
                    },
                ],
                truncated: false,
            },
        );
        dialog.adopt(&mut state);
        assert_eq!(dialog.directory.cursor, 0);
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposDirectorySelect { host_id: None, path, label })
                if path == "/home/me/proj" && label == "proj"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('l'))),
            Some(TuiMsg::ReposDirectoryRequest { host_id: None, path: Some(path) })
                if path == "/home/me/proj"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('h'))),
            Some(TuiMsg::ReposDirectoryRequest { host_id: None, path: Some(path) })
                if path == "/home"
        ));
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert_eq!(dialog.directory.cursor, 1);
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposDirectorySelect { host_id: None, path, label })
                if path == "/home/me" && label == "me"
        ));
        assert!(dialog.handle_key(key(KeyCode::Char('d'))).is_none());
        assert_eq!(dialog.directory.mkdir_field.as_deref(), Some(""));
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        for character in "newdir".chars() {
            assert!(dialog.handle_key(key(KeyCode::Char(character))).is_none());
        }
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposDirectoryCreate { host_id: None, parent, name })
                if parent == "/home/me" && name == "newdir"
        ));
        assert!(dialog.directory.mkdir_field.is_none());
        assert!(dialog.handle_key(key(KeyCode::Char('d'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert!(dialog.directory.mkdir_field.is_none());
        assert_eq!(dialog.mode, ReposMode::DirectoryPicker);
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert_eq!(dialog.mode, ReposMode::AddTarget);
    }

    #[test]
    fn created_directory_is_highlighted_and_rendered() {
        let mut state = state_with(snapshot(Vec::new(), Vec::new(), Vec::new()));
        let mut dialog = dialog_for(&mut state);
        dialog.mode = ReposMode::DirectoryPicker;
        apply_listing(
            &mut state,
            ReposDirectoryListDto {
                host_id: None,
                path: "/home/me".to_string(),
                parent: None,
                entries: Vec::new(),
                truncated: false,
            },
        );
        dialog.adopt(&mut state);
        state.absorb_created_directory(
            "/home/me",
            codegg::protocol::dto::ReposDirectoryEntryDto {
                name: "fresh".to_string(),
                path: "/home/me/fresh".to_string(),
                is_dir: true,
            },
        );
        dialog.adopt(&mut state);
        let listing = dialog.directory_listing.as_ref().expect("listing");
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "fresh");
        assert_eq!(dialog.directory.cursor, 0);
        let text = render_text(&mut dialog, 60, 8);
        assert!(text.contains("Path: /home/me"));
        assert!(text.contains("fresh/"));
    }

    #[test]
    fn directory_error_is_shown_and_keeps_picker_usable() {
        let mut state = state_with(snapshot(Vec::new(), Vec::new(), Vec::new()));
        let mut dialog = dialog_for(&mut state);
        dialog.mode = ReposMode::DirectoryPicker;
        apply_listing(
            &mut state,
            ReposDirectoryListDto {
                host_id: None,
                path: "/home/me".to_string(),
                parent: None,
                entries: Vec::new(),
                truncated: false,
            },
        );
        let generation = state.begin_directory_request(None);
        assert!(state.apply_directory(generation, None, Some("permission denied".to_string())));
        dialog.adopt(&mut state);
        assert_eq!(
            dialog
                .directory_listing
                .as_ref()
                .map(|listing| listing.path.as_str()),
            Some("/home/me"),
            "previous listing is kept on error"
        );
        let text = render_text(&mut dialog, 64, 8);
        assert!(text.contains("Error: permission denied"));
        assert!(matches!(
            dialog.handle_key(ctrl('r')),
            Some(TuiMsg::ReposDirectoryRequest { host_id: None, path: Some(path) })
                if path == "/home/me"
        ));
    }

    #[test]
    fn remote_host_picker_lists_status_and_browses_host_folders() {
        let mut state = state_with(snapshot(
            Vec::new(),
            Vec::new(),
            vec![
                remote_host_group(
                    "rh_1",
                    "Build box",
                    "connected",
                    None,
                    vec![remote_repo_group("rp1", "beta", "rh_1", vec![])],
                ),
                remote_host_group("rh_2", "Backup", "error", Some("auth failed"), Vec::new()),
            ],
        ));
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(shift(KeyCode::Char('A'))).is_none());
        assert_eq!(dialog.mode, ReposMode::AddTarget);
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(dialog.mode, ReposMode::RemoteHosts);
        assert_eq!(dialog.title(), "Remote Hosts");
        let text = render_text(&mut dialog, 80, 16);
        assert!(text.contains("Choose a remote host"));
        assert!(text.contains("Build box ● connected  (1)"));
        assert!(text.contains("Backup ✕ error  (0) auth failed"));
        assert!(text.contains("Add new host…"));
        assert!(text.contains("opens the /ssh add form"));

        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('a'))),
            Some(TuiMsg::ReposAddRemoteHost)
        ));
        assert!(dialog.handle_key(shift(KeyCode::Char('G'))).is_none());
        assert_eq!(dialog.remote_host_cursor, 2);
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposAddRemoteHost)
        ));
        assert!(dialog.handle_key(key(KeyCode::Char('g'))).is_none());
        assert_eq!(dialog.remote_host_cursor, 0);
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        let opened = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            opened,
            Some(TuiMsg::ReposDirectoryRequest { host_id: Some(host_id), path: None })
                if host_id == "rh_2"
        ));
        assert_eq!(dialog.mode, ReposMode::DirectoryPicker);
        assert_eq!(dialog.title(), "Choose Remote Directory");
        assert_eq!(dialog.directory.host_id.as_deref(), Some("rh_2"));
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert_eq!(dialog.mode, ReposMode::RemoteHosts);
    }

    #[test]
    fn empty_remote_host_picker_points_at_add_host() {
        let mut state = state_with(snapshot(Vec::new(), Vec::new(), Vec::new()));
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(shift(KeyCode::Char('A'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let text = render_text(&mut dialog, 70, 12);
        assert!(text.contains("No remote hosts yet — add one to browse its folders"));
        assert!(text.contains("Add new host…"));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposAddRemoteHost)
        ));
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert_eq!(
            dialog.remote_host_cursor, 0,
            "the add-new row is the last row"
        );
    }

    #[test]
    fn remote_directory_picker_carries_host_and_returns_to_host_list() {
        let mut state = state_with(snapshot(
            Vec::new(),
            Vec::new(),
            vec![remote_host_group(
                "rh_1",
                "Build box",
                "connected",
                None,
                Vec::new(),
            )],
        ));
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(shift(KeyCode::Char('A'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposDirectoryRequest { host_id: Some(host_id), path: None })
                if host_id == "rh_1"
        ));
        apply_listing(
            &mut state,
            ReposDirectoryListDto {
                host_id: Some("rh_1".to_string()),
                path: "/srv".to_string(),
                parent: Some("/".to_string()),
                entries: vec![
                    codegg::protocol::dto::ReposDirectoryEntryDto {
                        name: "proj".to_string(),
                        path: "/srv/proj".to_string(),
                        is_dir: true,
                    },
                    codegg::protocol::dto::ReposDirectoryEntryDto {
                        name: "notes".to_string(),
                        path: "/srv/notes".to_string(),
                        is_dir: false,
                    },
                ],
                truncated: false,
            },
        );
        dialog.adopt(&mut state);
        assert_eq!(dialog.directory.host_id.as_deref(), Some("rh_1"));
        let text = render_text(&mut dialog, 80, 14);
        assert!(text.contains("Host: Build box ●"));
        assert!(text.contains("Path: /srv"));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposDirectorySelect { host_id: Some(host_id), path, label })
                if host_id == "rh_1" && path == "/srv/proj" && label == "proj"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('l'))),
            Some(TuiMsg::ReposDirectoryRequest { host_id: Some(host_id), path: Some(path) })
                if host_id == "rh_1" && path == "/srv/proj"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('h'))),
            Some(TuiMsg::ReposDirectoryRequest { host_id: Some(host_id), path: Some(path) })
                if host_id == "rh_1" && path == "/"
        ));
        assert!(matches!(
            dialog.handle_key(ctrl('r')),
            Some(TuiMsg::ReposDirectoryRequest { host_id: Some(host_id), path: Some(path) })
                if host_id == "rh_1" && path == "/srv"
        ));
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert_eq!(dialog.directory.cursor, 1);
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposDirectorySelect { host_id: Some(host_id), path, label })
                if host_id == "rh_1" && path == "/srv" && label == "srv"
        ));
        assert!(dialog.handle_key(key(KeyCode::Char('d'))).is_none());
        assert_eq!(dialog.directory.mkdir_field.as_deref(), Some(""));
        for character in "newdir".chars() {
            assert!(dialog.handle_key(key(KeyCode::Char(character))).is_none());
        }
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposDirectoryCreate { host_id: Some(host_id), parent, name })
                if host_id == "rh_1" && parent == "/srv" && name == "newdir"
        ));
        assert!(dialog.directory.mkdir_field.is_none());

        let generation = state.begin_directory_request(Some("rh_1"));
        assert!(state.apply_directory(
            generation,
            None,
            Some("remote_host_disconnected".to_string())
        ));
        dialog.adopt(&mut state);
        assert_eq!(
            dialog
                .directory_listing
                .as_ref()
                .map(|listing| listing.path.as_str()),
            Some("/srv"),
            "previous remote listing stays visible on a same-host error"
        );
        let error_text = render_text(&mut dialog, 80, 14);
        assert!(error_text.contains("Host: Build box ●"));
        assert!(error_text.contains("Error: remote_host_disconnected"));
        assert!(matches!(
            dialog.handle_key(ctrl('r')),
            Some(TuiMsg::ReposDirectoryRequest { host_id: Some(host_id), path: Some(path) })
                if host_id == "rh_1" && path == "/srv"
        ));
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert_eq!(dialog.mode, ReposMode::RemoteHosts);
        assert_eq!(dialog.remote_host_cursor, 0);
    }

    #[test]
    fn remote_repository_header_removes_and_opens_new_session() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            vec![remote_host_group(
                "rh_1",
                "Build box",
                "connected",
                None,
                vec![remote_repo_group(
                    "rp1",
                    "beta",
                    "rh_1",
                    vec![session_row(
                        "rs1",
                        "Remote session",
                        "rp1",
                        SessionActivityStateDto::Open,
                        false,
                    )],
                )],
            )],
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Session {
            host_id: Some("rh_1".to_string()),
            project_id: "rp1".to_string(),
            session_id: "rs1".to_string(),
        });
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Enter)),
            Some(TuiMsg::ReposActivateSession { session_id }) if session_id == "rs1"
        ));
        dialog.select_key(&ReposRowKey::Repo {
            host_id: Some("rh_1".to_string()),
            project_id: "rp1".to_string(),
        });
        let text = render_text(&mut dialog, 110, 24);
        assert!(text.contains("beta"));
        assert!(text.contains("Remote session"));
        assert!(text.contains("Delete remove"));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Delete)),
            Some(TuiMsg::ReposRequestRemove { project_id, label })
                if project_id == "rp1" && label == "beta"
        ));
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('n'))),
            Some(TuiMsg::ReposNewSessionOpen { project_id: Some(project_id) })
                if project_id == "rp1"
        ));
        assert_eq!(dialog.mode, ReposMode::NewSession);
        assert_eq!(
            dialog
                .new_session
                .as_ref()
                .and_then(|ns| ns.repo_project_id.clone()),
            None,
            "the repository is committed through the options response"
        );
    }

    #[test]
    fn remote_new_session_defaults_to_remote_root_and_shows_r006_limitation() {
        let mut state = state_with(snapshot(
            Vec::new(),
            Vec::new(),
            vec![remote_host_group(
                "rh_1",
                "Build box",
                "connected",
                None,
                vec![remote_repo_group("rp1", "beta", "rh_1", vec![])],
            )],
        ));
        state.set_config_defaults(ReposConfigDefaults {
            new_session_worktree: Some("new".to_string()),
            ..ReposConfigDefaults::default()
        });
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Repo {
            host_id: Some("rh_1".to_string()),
            project_id: "rp1".to_string(),
        });
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('n'))),
            Some(TuiMsg::ReposNewSessionOpen { project_id: Some(project_id) })
                if project_id == "rp1"
        ));
        deliver_options(&mut state, remote_options_for("rp1", "beta"));
        dialog.adopt(&mut state);
        assert_eq!(
            dialog.default_worktree_kind_for(&remote_options_for("rp1", "beta")),
            "local",
            "a configured new-worktree default must not select a missing remote option"
        );
        assert_eq!(
            dialog.new_session.as_ref().map(|ns| ns.worktree_cursor),
            Some(0)
        );
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('a'))),
            Some(TuiMsg::ReposStartNewSession {
                project_id,
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
            }) if project_id == "rp1"
                && worktree_kind == "local"
                && worktree_id.is_none()
                && base_branch.is_none()
                && target_branch.is_none()
        ));

        let repo_text = render_text(&mut dialog, 140, 24);
        assert!(repo_text.contains("beta"));
        assert!(repo_text.contains("· Build box"));
        assert!(repo_text.contains(
            "Remote branches and managed worktrees require remote Git support (R006); sessions start at the remote root."
        ));

        assert!(dialog.handle_key(key(KeyCode::Char('i'))).is_none());
        for character in "build".chars() {
            assert!(dialog.handle_key(key(KeyCode::Char(character))).is_none());
        }
        assert_eq!(
            dialog.new_session_list_len(NewSessionStep::Repo),
            1,
            "the new-session filter matches the remote host label"
        );
        for _ in 0.."build".len() {
            assert!(dialog.handle_key(key(KeyCode::Backspace)).is_none());
        }
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().expect("worktree step");
        assert_eq!(ns.step, NewSessionStep::Worktree);
        assert_eq!(ns.worktree_cursor, 0);
        let worktree_text = render_text(&mut dialog, 140, 24);
        assert!(worktree_text.contains("Remote root"));
        assert!(worktree_text.contains("remote root"));
        assert!(worktree_text.contains("Managed worktrees unavailable (R006)"));

        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().expect("branch step");
        assert_eq!(ns.step, NewSessionStep::Branch);
        assert_eq!(ns.committed_kind.as_deref(), Some("local"));
        let branch_text = render_text(&mut dialog, 140, 24);
        assert!(branch_text.contains("Current branch: unavailable (R006)"));
        assert!(branch_text.contains(
            "Remote branches and managed worktrees require remote Git support (R006); sessions start at the remote root."
        ));
        let started = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            started,
            Some(TuiMsg::ReposStartNewSession {
                project_id,
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
            }) if project_id == "rp1"
                && worktree_kind == "local"
                && worktree_id.is_none()
                && base_branch.is_none()
                && target_branch.is_none()
        ));
    }

    #[test]
    fn new_session_navigates_three_options_and_starts_on_base_branch() {
        let mut state = state_with(snapshot(
            vec![
                repo_group("p1", "alpha", vec![]),
                repo_group("p2", "beta", vec![]),
            ],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Repo {
            host_id: None,
            project_id: "p1".to_string(),
        });
        let opened = dialog.handle_key(key(KeyCode::Char('n')));
        assert!(matches!(
            opened,
            Some(TuiMsg::ReposNewSessionOpen { project_id: Some(project_id) })
                if project_id == "p1"
        ));
        assert_eq!(dialog.mode, ReposMode::NewSession);
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        deliver_options(&mut state, options_for("p1", "alpha", true));
        dialog.adopt(&mut state);
        let ns = dialog.new_session.as_ref().expect("new session state");
        assert_eq!(ns.repo_project_id.as_deref(), Some("p1"));
        assert_eq!(ns.step, NewSessionStep::Repo);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().expect("worktree step");
        assert_eq!(ns.step, NewSessionStep::Worktree);
        assert_eq!(ns.worktree_cursor, 1);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().expect("branch step");
        assert_eq!(ns.step, NewSessionStep::Branch);
        assert_eq!(ns.committed_kind.as_deref(), Some("new"));
        assert_eq!(ns.branch_cursor, 0);
        let started = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            started,
            Some(TuiMsg::ReposStartNewSession {
                project_id,
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
            }) if project_id == "p1"
                && worktree_kind == "new"
                && worktree_id.is_none()
                && base_branch.as_deref() == Some("main")
                && target_branch.is_none()
        ));
    }

    #[test]
    fn new_session_a_shortcut_on_repo_step_starts_with_defaults() {
        let mut state = state_with(snapshot(
            vec![
                repo_group("p1", "alpha", vec![]),
                repo_group("p2", "beta", vec![]),
            ],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Repo {
            host_id: None,
            project_id: "p1".to_string(),
        });
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('n'))),
            Some(TuiMsg::ReposNewSessionOpen { project_id: Some(project_id) })
                if project_id == "p1"
        ));
        deliver_options(&mut state, options_for("p1", "alpha", true));
        dialog.adopt(&mut state);
        let started = dialog.handle_key(key(KeyCode::Char('a')));
        assert!(matches!(
            started,
            Some(TuiMsg::ReposStartNewSession {
                project_id,
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
            }) if project_id == "p1"
                && worktree_kind == "new"
                && worktree_id.is_none()
                && base_branch.as_deref() == Some("main")
                && target_branch.is_none()
        ));
    }

    #[test]
    fn new_session_from_pinned_row_defers_to_default_project_resolution() {
        let pinned = PinnedSessionRowDto {
            ordinal: 0,
            label: Some("1".to_string()),
            session: {
                let mut row = session_row(
                    "s-pin",
                    "Pinned Alpha",
                    "p1",
                    SessionActivityStateDto::Open,
                    false,
                );
                row.pinned = true;
                row.pin_order = Some(0);
                row.pin_label = Some("1".to_string());
                row
            },
        };
        let mut state = state_with(snapshot(
            vec![
                repo_group("p1", "alpha", vec![]),
                repo_group("p2", "beta", vec![]),
            ],
            vec![pinned],
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        let opened = dialog.handle_key(key(KeyCode::Char('n')));
        assert!(matches!(
            opened,
            Some(TuiMsg::ReposNewSessionOpen { project_id: None })
        ));
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        dialog.select_key(&ReposRowKey::Repo {
            host_id: None,
            project_id: "p1".to_string(),
        });
        let from_repo = dialog.handle_key(key(KeyCode::Char('n')));
        assert!(matches!(
            from_repo,
            Some(TuiMsg::ReposNewSessionOpen { project_id: Some(project_id) })
                if project_id == "p1"
        ));
    }

    #[test]
    fn new_session_filter_typing_filters_repos_and_enter_keeps_filter() {
        let mut state = state_with(snapshot(
            vec![
                repo_group("p1", "alpha", vec![]),
                repo_group("p2", "beta", vec![]),
            ],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        assert!(matches!(
            dialog.handle_key(key(KeyCode::Char('n'))),
            Some(TuiMsg::ReposNewSessionOpen { .. })
        ));
        deliver_options(&mut state, options_for("p1", "alpha", false));
        dialog.adopt(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Char('i'))).is_none());
        let ns = dialog.new_session.as_ref().expect("insert mode");
        assert!(ns.repo_insert);
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::PreserveInsert
        );
        for character in "bet".chars() {
            assert!(dialog.handle_key(key(KeyCode::Char(character))).is_none());
        }
        let ns = dialog.new_session.as_ref().expect("filtered");
        assert_eq!(ns.repo_filter, "bet");
        assert_eq!(dialog.new_session_list_len(NewSessionStep::Repo), 1);
        assert!(dialog.handle_key(key(KeyCode::Backspace)).is_none());
        assert_eq!(dialog.new_session.as_ref().unwrap().repo_filter, "be");
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().expect("normal after filter");
        assert!(!ns.repo_insert);
        assert_eq!(ns.repo_filter, "be");
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            message,
            Some(TuiMsg::ReposNewSessionOptions { project_id }) if project_id == "p2"
        ));
        let ns = dialog.new_session.as_ref().expect("worktree step");
        assert_eq!(ns.step, NewSessionStep::Worktree);
        assert_eq!(ns.repo_project_id.as_deref(), Some("p2"));
        assert!(dialog.handle_key(key(KeyCode::Char('i'))).is_none());
        assert!(dialog.new_session.as_ref().unwrap().worktree_insert);
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        let ns = dialog.new_session.as_ref().expect("still worktree step");
        assert_eq!(ns.step, NewSessionStep::Worktree);
        assert!(!ns.worktree_insert);
    }

    #[test]
    fn new_session_new_branch_target_field_and_blank_fallback() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Char('n'))).is_some());
        deliver_options(&mut state, options_for("p1", "alpha", false));
        dialog.adopt(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(
            dialog.new_session.as_ref().unwrap().step,
            NewSessionStep::Branch
        );
        assert!(dialog.handle_key(shift(KeyCode::Char('G'))).is_none());
        assert_eq!(dialog.new_session.as_ref().unwrap().branch_cursor, 2);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(
            dialog
                .new_session
                .as_ref()
                .unwrap()
                .branch_target
                .as_deref(),
            Some("")
        );
        for character in "feat/x".chars() {
            assert!(dialog.handle_key(key(KeyCode::Char(character))).is_none());
        }
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            message,
            Some(TuiMsg::ReposStartNewSession {
                worktree_kind,
                base_branch,
                target_branch,
                ..
            }) if worktree_kind == "new"
                && base_branch.as_deref() == Some("main")
                && target_branch.as_deref() == Some("feat/x")
        ));
        assert!(dialog.new_session.as_ref().unwrap().branch_target.is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(
            dialog
                .new_session
                .as_ref()
                .unwrap()
                .branch_target
                .as_deref(),
            Some("")
        );
        let blank = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            blank,
            Some(TuiMsg::ReposStartNewSession {
                base_branch,
                target_branch,
                ..
            }) if base_branch.as_deref() == Some("main") && target_branch.is_none()
        ));
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        let ns = dialog.new_session.as_ref().unwrap();
        assert!(ns.branch_target.is_none());
        assert_eq!(ns.step, NewSessionStep::Branch);
    }

    #[test]
    fn new_session_local_and_existing_worktrees_start_without_branches() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Char('n'))).is_some());
        deliver_options(&mut state, options_for("p1", "alpha", true));
        dialog.adopt(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().unwrap();
        assert_eq!(ns.step, NewSessionStep::Worktree);
        assert_eq!(ns.worktree_cursor, 1);
        assert!(dialog.handle_key(key(KeyCode::Char('k'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().unwrap();
        assert_eq!(ns.committed_kind.as_deref(), Some("local"));
        assert_eq!(ns.step, NewSessionStep::Branch);
        let text = render_text(&mut dialog, 80, 20);
        assert!(text.contains("Current branch: main"));
        let message = dialog.handle_key(key(KeyCode::Enter));
        assert!(matches!(
            message,
            Some(TuiMsg::ReposStartNewSession {
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
                ..
            }) if worktree_kind == "local"
                && worktree_id.is_none()
                && base_branch.is_none()
                && target_branch.is_none()
        ));
        assert!(dialog.handle_key(key(KeyCode::Esc)).is_none());
        assert_eq!(
            dialog.new_session.as_ref().unwrap().step,
            NewSessionStep::Worktree
        );
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().unwrap();
        assert_eq!(ns.committed_kind.as_deref(), Some("existing"));
        assert_eq!(ns.committed_worktree_id.as_deref(), Some("wt-p1"));
        let existing = dialog.handle_key(key(KeyCode::Char('a')));
        assert!(matches!(
            existing,
            Some(TuiMsg::ReposStartNewSession {
                worktree_kind,
                worktree_id,
                base_branch,
                target_branch,
                ..
            }) if worktree_kind == "existing"
                && worktree_id.as_deref() == Some("wt-p1")
                && base_branch.is_none()
                && target_branch.is_none()
        ));
    }

    #[test]
    fn new_session_defaults_follow_repos_config() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        state.set_config_defaults(ReposConfigDefaults {
            new_session_worktree: Some("local".to_string()),
            new_session_branch: Some("dev".to_string()),
            default_repository: Some("alpha".to_string()),
        });
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Char('n'))).is_some());
        deliver_options(&mut state, options_for("p1", "alpha", false));
        dialog.adopt(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let ns = dialog.new_session.as_ref().unwrap();
        assert_eq!(ns.step, NewSessionStep::Worktree);
        assert_eq!(ns.worktree_cursor, 0);
        assert!(dialog.handle_key(key(KeyCode::Char('j'))).is_none());
        let started = dialog.handle_key(key(KeyCode::Char('a')));
        assert!(matches!(
            started,
            Some(TuiMsg::ReposStartNewSession {
                worktree_kind,
                base_branch,
                target_branch,
                ..
            }) if worktree_kind == "new"
                && base_branch.as_deref() == Some("dev")
                && target_branch.is_none()
        ));
    }

    #[test]
    fn activity_bubbles_use_policy_colors_and_spinner_stays_visible_when_narrow() {
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![
                    session_row(
                        "s-ok",
                        "Completed turn with a long descriptive title here",
                        "p1",
                        SessionActivityStateDto::Completed,
                        false,
                    ),
                    session_row(
                        "s-run",
                        "Running turn with another very long descriptive title",
                        "p1",
                        SessionActivityStateDto::Open,
                        true,
                    ),
                    session_row(
                        "s-err",
                        "Failed turn",
                        "p1",
                        SessionActivityStateDto::Error,
                        false,
                    ),
                    session_row(
                        "s-part",
                        "Partial turn",
                        "p1",
                        SessionActivityStateDto::Partial,
                        false,
                    ),
                ],
            )],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        let text = render_text(&mut dialog, 34, 12);
        assert!(text.contains("Completed turn"));
        let spinner_visible = text.lines().any(|line| {
            line.chars().any(|character| {
                spinner::SPINNER_FRAMES
                    .iter()
                    .any(|frame| frame.chars().next() == Some(character))
            })
        });
        assert!(spinner_visible, "active row keeps a spinner when narrow");
        let backend = TestBackend::new(34, 12);
        let mut terminal = Terminal::new(backend).unwrap();
        let theme = dialog.theme.clone();
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let colors: Vec<Color> = buffer
            .content
            .iter()
            .filter(|cell| cell.symbol() == "●")
            .map(|cell| cell.fg)
            .collect();
        assert!(colors.contains(&theme.success));
        assert!(colors.contains(&theme.error));
        assert!(colors.contains(&theme.primary));
    }

    #[test]
    fn activity_bubbles_keep_traffic_light_colors_under_cyber_red_theme() {
        let mut red_theme = Theme::dark();
        red_theme.background = Color::Rgb(10, 0, 0);
        red_theme.success = Color::Rgb(215, 5, 63);
        red_theme.error = Color::Rgb(193, 222, 255);
        red_theme.primary = Color::Rgb(193, 222, 255);
        red_theme.muted = Color::Rgb(131, 73, 89);
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![
                    session_row(
                        "s-ok",
                        "Completed turn",
                        "p1",
                        SessionActivityStateDto::Completed,
                        false,
                    ),
                    session_row(
                        "s-run",
                        "Running turn",
                        "p1",
                        SessionActivityStateDto::Open,
                        true,
                    ),
                    session_row(
                        "s-err",
                        "Failed turn",
                        "p1",
                        SessionActivityStateDto::Error,
                        false,
                    ),
                    session_row(
                        "s-part",
                        "Partial turn",
                        "p1",
                        SessionActivityStateDto::Partial,
                        false,
                    ),
                ],
            )],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = ReposDialog::new(Arc::new(red_theme), &mut state);
        let backend = TestBackend::new(64, 16);
        let mut terminal = Terminal::new(backend).unwrap();
        let theme = dialog.theme.clone();
        terminal
            .draw(|frame| dialog.render(frame, frame.area(), &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let colors: Vec<Color> = buffer
            .content
            .iter()
            .filter(|cell| cell.symbol() == "●")
            .map(|cell| cell.fg)
            .collect();
        let green = Color::Rgb(80, 200, 120);
        let blue = Color::Rgb(120, 180, 255);
        let red = Color::Rgb(255, 80, 80);
        let gray = Color::Rgb(100, 100, 110);
        assert!(colors.contains(&green), "completed bubble is green");
        assert!(colors.contains(&blue), "partial bubble is blue");
        assert!(colors.contains(&red), "error bubble is red");
        assert!(colors.contains(&gray), "open bubble is gray");
        assert_ne!(green, red);
        assert_ne!(blue, red);
    }

    #[test]
    fn remote_host_status_glyphs_use_traffic_light_policy_colors() {
        let theme = Theme::dark();
        assert_eq!(
            host_status_display("connected", &theme),
            ("●", Color::Rgb(80, 200, 120))
        );
        assert_eq!(
            host_status_display("error", &theme),
            ("✕", Color::Rgb(255, 80, 80))
        );
        assert_eq!(
            host_status_display("disconnected", &theme),
            ("○", Color::Rgb(100, 100, 110))
        );
        assert_eq!(host_status_display("anything", &theme).0, "○");

        let mut red_theme = Theme::dark();
        red_theme.background = Color::Rgb(10, 0, 0);
        red_theme.success = Color::Rgb(215, 5, 63);
        red_theme.error = Color::Rgb(193, 222, 255);
        red_theme.muted = Color::Rgb(131, 73, 89);
        assert_eq!(
            host_status_display("connected", &red_theme),
            ("●", Color::Rgb(80, 200, 120))
        );
        assert_eq!(
            host_status_display("error", &red_theme),
            ("✕", Color::Rgb(255, 80, 80))
        );
        assert_eq!(
            host_status_display("disconnected", &red_theme),
            ("○", Color::Rgb(100, 100, 110))
        );

        let light = Theme::light();
        assert_eq!(
            host_status_display("connected", &light),
            ("●", Color::Rgb(24, 128, 60))
        );
        assert_eq!(
            host_status_display("error", &light),
            ("✕", Color::Rgb(190, 36, 36))
        );
    }

    #[test]
    fn new_session_renders_three_columns_and_narrow_active_column() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Char('n'))).is_some());
        deliver_options(&mut state, options_for("p1", "alpha", true));
        dialog.adopt(&mut state);
        let wide_repo = render_text(&mut dialog, 90, 22);
        assert!(wide_repo.contains("Repositories"));
        assert!(wide_repo.contains("Worktree"));
        assert!(wide_repo.contains("Branch"));
        assert!(wide_repo.contains("Local root"));
        assert!(wide_repo.contains("New worktree"));
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let wide_branch = render_text(&mut dialog, 90, 22);
        assert!(wide_branch.contains("New branch…"));
        assert!(wide_branch.contains("main"));
        let narrow = render_text(&mut dialog, 40, 22);
        assert!(narrow.contains("Branch"));
        assert!(
            !narrow.contains("Repositories"),
            "narrow width draws only the active column"
        );
    }

    #[test]
    fn navigation_skips_headings_and_remote_hosts_collapse() {
        let remote_repo = RepoGroupDto {
            project_id: "rp1".to_string(),
            label: "remote-alpha".to_string(),
            root: "/remote/alpha".to_string(),
            root_workspace_id: None,
            kind: RepoKindDto::Remote,
            remote_host_id: Some("host-1".to_string()),
            sessions: vec![session_row(
                "rs1",
                "Remote session",
                "rp1",
                SessionActivityStateDto::Open,
                false,
            )],
        };
        let host = RemoteHostGroupDto {
            host_id: "host-1".to_string(),
            label: "buildbox".to_string(),
            status: "connected".to_string(),
            status_detail: None,
            repos: vec![remote_repo],
        };
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![session_row(
                    "s1",
                    "Local session",
                    "p1",
                    SessionActivityStateDto::Open,
                    false,
                )],
            )],
            Vec::new(),
            vec![host],
        ));
        let mut dialog = dialog_for(&mut state);
        assert_eq!(
            dialog.current_key(),
            Some(ReposRowKey::Repo {
                host_id: None,
                project_id: "p1".to_string(),
            })
        );
        assert!(dialog.handle_key(shift(KeyCode::Char('G'))).is_none());
        assert_eq!(
            dialog.current_key(),
            Some(ReposRowKey::Session {
                host_id: Some("host-1".to_string()),
                project_id: "rp1".to_string(),
                session_id: "rs1".to_string(),
            })
        );
        assert!(dialog.handle_key(key(KeyCode::Char('g'))).is_none());
        assert!(dialog.handle_key(key(KeyCode::Char('l'))).is_none());
        assert_eq!(
            dialog.current_key(),
            Some(ReposRowKey::Session {
                host_id: None,
                project_id: "p1".to_string(),
                session_id: "s1".to_string(),
            })
        );
        assert!(dialog.handle_key(key(KeyCode::Char('h'))).is_none());
        assert_eq!(
            dialog.current_key(),
            Some(ReposRowKey::Repo {
                host_id: None,
                project_id: "p1".to_string(),
            })
        );
        assert!(dialog.handle_key(key(KeyCode::Char('h'))).is_none());
        assert_eq!(
            dialog
                .rows
                .iter()
                .filter(|row| matches!(row.kind, ReposRowKind::Session(_)))
                .count(),
            1,
            "local session hidden while the remote session remains"
        );
        dialog.select_key(&ReposRowKey::Repo {
            host_id: Some("host-1".to_string()),
            project_id: "rp1".to_string(),
        });
        assert!(dialog.handle_key(key(KeyCode::Char('h'))).is_none());
        assert!(dialog.collapsed.contains("remote_repo:host-1:rp1"));
        assert!(dialog.handle_key(key(KeyCode::Char('h'))).is_none());
        assert_eq!(
            dialog.current_key(),
            Some(ReposRowKey::RemoteHost {
                host_id: "host-1".to_string(),
            })
        );
        let text = render_text(&mut dialog, 70, 20);
        assert!(text.contains("buildbox"));
        assert!(text.contains("●"));
        assert!(text.contains("▸"));
    }

    #[test]
    fn snapshot_error_is_rendered_and_previous_rows_remain() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        let generation = state
            .begin_snapshot_request(std::time::Instant::now())
            .expect("request");
        assert!(state.apply_snapshot(generation, None, Some("daemon offline".to_string())));
        dialog.adopt(&mut state);
        assert_eq!(dialog.snapshot_error.as_deref(), Some("daemon offline"));
        let text = render_text(&mut dialog, 70, 10);
        assert!(text.contains("Offline: daemon offline"));
        assert!(text.contains("alpha"));
    }

    #[test]
    fn flow_reset_returns_dialog_to_browse_and_clears_inline_fields() {
        let mut state = state_with(snapshot(
            vec![repo_group(
                "p1",
                "alpha",
                vec![session_row(
                    "s1",
                    "First",
                    "p1",
                    SessionActivityStateDto::Open,
                    false,
                )],
            )],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        dialog.select_key(&ReposRowKey::Session {
            host_id: None,
            project_id: "p1".to_string(),
            session_id: "s1".to_string(),
        });
        assert!(dialog.handle_key(key(KeyCode::Char('r'))).is_none());
        assert!(dialog.inline_rename.is_some());
        state.request_flow_reset();
        dialog.adopt(&mut state);
        assert_eq!(dialog.mode, ReposMode::Browse);
        assert!(dialog.inline_rename.is_none());
        assert_eq!(
            dialog.dialog_esc_disposition(),
            DialogEscDisposition::CloseInNormal
        );
    }

    #[test]
    fn new_session_start_error_is_shown_and_loading_blocks_duplicate_submit() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Char('n'))).is_some());
        deliver_options(&mut state, options_for("p1", "alpha", false));
        dialog.adopt(&mut state);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        let request_id = state
            .begin_slot(ReposMutationSlot::NewSession)
            .expect("slot");
        assert!(state.fail_slot(
            ReposMutationSlot::NewSession,
            request_id,
            "branch exists".to_string()
        ));
        dialog.adopt(&mut state);
        assert_eq!(dialog.new_session_error.as_deref(), Some("branch exists"));
        let text = render_text(&mut dialog, 80, 18);
        assert!(text.contains("Could not start session: branch exists"));
        let request_id = state
            .begin_slot(ReposMutationSlot::NewSession)
            .expect("slot");
        dialog.adopt(&mut state);
        assert!(dialog.new_session_loading);
        assert!(dialog.handle_key(key(KeyCode::Enter)).is_none());
        assert!(state.finish_slot(ReposMutationSlot::NewSession, request_id));
    }

    #[test]
    fn hosted_render_draws_rows_without_dialog_chrome() {
        let mut state = state_with(snapshot(
            vec![repo_group("p1", "alpha", vec![])],
            Vec::new(),
            Vec::new(),
        ));
        let mut dialog = dialog_for(&mut state);
        let backend = TestBackend::new(40, 10);
        let mut terminal = Terminal::new(backend).expect("terminal");
        let theme = dialog.theme.clone();
        terminal
            .draw(|frame| dialog.render_in_panel(frame, frame.area(), &theme))
            .expect("draw");
        let buffer = terminal.backend().buffer();
        let text = buffer
            .content
            .chunks(40)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Repositories"));
        assert!(text.contains("alpha"));
    }
}
