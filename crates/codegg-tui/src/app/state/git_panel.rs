//! Frontend view state for the hosted Git panel.
//!
//! The daemon owns every Git fact and the commit-message document; this state
//! caches only the bounded Change/History projections, request fences, staged
//! selection intent, the pending generated message candidate, and the panel's
//! view/model choices. No repository path is resolved and no file is read.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use codegg::protocol::core::ReasoningMode;
use codegg::protocol::git::{GitChangeRowDto, GitChangesDto, GitHistoryDto};

use crate::app::state::editor::EditorState;

/// Idle refresh cadence while a Git surface is open.
pub const GIT_PANEL_REFRESH_INTERVAL: Duration = Duration::from_millis(1000);

/// Delay after the staged selection settles before asking the daemon for a
/// commit message, so checking files one at a time does not send several
/// model requests.
pub const GIT_COMMIT_DEBOUNCE: Duration = Duration::from_millis(2000);

/// Bound on the pending generated candidate held until Tab activates it.
pub const MAX_PENDING_COMMIT_MESSAGE_BYTES: usize = 8 * 1024;

/// Bound on the visible status/notice line.
pub const MAX_GIT_NOTICE_CHARS: usize = 240;

/// Which of the panel's two views is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GitPanelView {
    #[default]
    Changes,
    History,
}

/// A panel overlay a command asked to open on the next frame.
///
/// The overlay itself stays local to the Git dialog; this carries only that
/// request from the command layer into the dialog's next adoption pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitPanelOverlay {
    CommitPreview,
    PushOptions,
}

/// Which push method the options box selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitPushChoice {
    Normal,
    SetUpstream,
    ForceWithLease,
    PullRequest,
}

impl GitPushChoice {
    pub const ALL: [GitPushChoice; 4] = [
        Self::Normal,
        Self::SetUpstream,
        Self::ForceWithLease,
        Self::PullRequest,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Push",
            Self::SetUpstream => "Push and set upstream",
            Self::ForceWithLease => "Push with force-with-lease",
            Self::PullRequest => "Push and open pull request",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Normal => "push the current branch",
            Self::SetUpstream => "push and record the upstream branch",
            Self::ForceWithLease => "push rewriting the remote branch safely",
            Self::PullRequest => "push, then open a pull request on the remote host",
        }
    }
}

/// One generated message candidate waiting for Tab to activate it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCommitMessage {
    pub message: String,
    pub model: String,
    pub reasoning: Option<String>,
}

/// Work queued for the commit-message document once its open completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingCommitAction {
    Activate(PendingCommitMessage),
    Blank,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingStageEntry {
    stage: bool,
    request_id: u64,
}

/// The App-owned Git panel state.
pub struct GitPanelState {
    key: Option<(String, String)>,
    changes: Option<GitChangesDto>,
    changes_generation: u64,
    changes_in_flight: bool,
    changes_error: Option<String>,
    changes_loaded: bool,
    changes_revision: u64,
    history: Option<GitHistoryDto>,
    history_generation: u64,
    history_in_flight: bool,
    history_error: Option<String>,
    history_loaded: bool,
    history_revision: u64,
    view: GitPanelView,
    view_revision: u64,
    stage_request_id: u64,
    next_action: u64,
    stage_in_flight: usize,
    pending_stage: BTreeMap<String, PendingStageEntry>,
    stage_error: Option<String>,
    stage_revision: u64,
    notice: Option<String>,
    notice_revision: u64,
    commit_model: Option<String>,
    commit_reasoning: Option<ReasoningMode>,
    active_model: Option<String>,
    active_reasoning: Option<String>,
    generation: u64,
    generation_in_flight: bool,
    debounce_due: Option<Instant>,
    pending_generated: Option<PendingCommitMessage>,
    generated_revision: u64,
    commit_in_flight: bool,
    push_in_flight: bool,
    last_refresh_at: Option<Instant>,
    retained_commit_editor: Option<EditorState>,
    pending_commit_action: Option<PendingCommitAction>,
    insert_after_open: bool,
    insert_mode: bool,
    overlay_request: Option<GitPanelOverlay>,
}

impl Default for GitPanelState {
    fn default() -> Self {
        Self {
            key: None,
            changes: None,
            changes_generation: 0,
            changes_in_flight: false,
            changes_error: None,
            changes_loaded: false,
            changes_revision: 0,
            history: None,
            history_generation: 0,
            history_in_flight: false,
            history_error: None,
            history_loaded: false,
            history_revision: 0,
            view: GitPanelView::Changes,
            view_revision: 0,
            stage_request_id: 0,
            next_action: 0,
            stage_in_flight: 0,
            pending_stage: BTreeMap::new(),
            stage_error: None,
            stage_revision: 0,
            notice: None,
            notice_revision: 0,
            commit_model: None,
            commit_reasoning: None,
            active_model: None,
            active_reasoning: None,
            generation: 0,
            generation_in_flight: false,
            debounce_due: None,
            pending_generated: None,
            generated_revision: 0,
            commit_in_flight: false,
            push_in_flight: false,
            last_refresh_at: None,
            retained_commit_editor: None,
            pending_commit_action: None,
            insert_after_open: false,
            insert_mode: false,
            overlay_request: None,
        }
    }
}

impl GitPanelState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear every projection while keeping counters monotonic so a late
    /// completion from before the reset cannot be accepted.
    pub fn reset(&mut self) {
        let changes_generation = self.changes_generation.wrapping_add(1);
        let history_generation = self.history_generation.wrapping_add(1);
        let stage_request_id = self.stage_request_id;
        let next_action = self.next_action;
        let generation = self.generation.wrapping_add(1);
        let changes_revision = self.changes_revision.wrapping_add(1);
        let history_revision = self.history_revision.wrapping_add(1);
        let stage_revision = self.stage_revision.wrapping_add(1);
        let notice_revision = self.notice_revision.wrapping_add(1);
        let generated_revision = self.generated_revision.wrapping_add(1);
        let view_revision = self.view_revision.wrapping_add(1);
        *self = Self::default();
        self.changes_generation = changes_generation;
        self.history_generation = history_generation;
        self.stage_request_id = stage_request_id;
        self.next_action = next_action;
        self.generation = generation;
        self.changes_revision = changes_revision;
        self.history_revision = history_revision;
        self.stage_revision = stage_revision;
        self.notice_revision = notice_revision;
        self.generated_revision = generated_revision;
        self.view_revision = view_revision;
    }

    pub fn key(&self) -> Option<&(String, String)> {
        self.key.as_ref()
    }

    /// Adopt a new workspace identity, clearing projections when it moved.
    /// Returns true when the key changed.
    pub fn sync_key(&mut self, key: (String, String)) -> bool {
        if self.key.as_ref() == Some(&key) {
            return false;
        }
        self.key = Some(key);
        self.changes = None;
        self.changes_loaded = false;
        self.changes_error = None;
        self.changes_in_flight = false;
        self.changes_generation = self.changes_generation.wrapping_add(1);
        self.changes_revision = self.changes_revision.wrapping_add(1);
        self.history = None;
        self.history_loaded = false;
        self.history_error = None;
        self.history_in_flight = false;
        self.history_generation = self.history_generation.wrapping_add(1);
        self.history_revision = self.history_revision.wrapping_add(1);
        self.stage_in_flight = 0;
        self.pending_stage.clear();
        self.stage_error = None;
        self.stage_revision = self.stage_revision.wrapping_add(1);
        self.view = GitPanelView::Changes;
        self.view_revision = self.view_revision.wrapping_add(1);
        self.generation = self.generation.wrapping_add(1);
        self.generation_in_flight = false;
        self.debounce_due = None;
        self.pending_generated = None;
        self.generated_revision = self.generated_revision.wrapping_add(1);
        self.active_model = None;
        self.active_reasoning = None;
        self.commit_in_flight = false;
        self.push_in_flight = false;
        self.last_refresh_at = None;
        self.pending_commit_action = None;
        self.insert_after_open = false;
        self.insert_mode = false;
        self.notice = None;
        self.notice_revision = self.notice_revision.wrapping_add(1);
        true
    }

    pub fn changes(&self) -> Option<&GitChangesDto> {
        self.changes.as_ref()
    }

    pub fn changes_revision(&self) -> u64 {
        self.changes_revision
    }

    pub fn changes_loaded(&self) -> bool {
        self.changes_loaded
    }

    pub fn changes_loading(&self) -> bool {
        self.changes_in_flight && !self.changes_loaded
    }

    pub fn changes_in_flight(&self) -> bool {
        self.changes_in_flight
    }

    pub fn changes_error(&self) -> Option<&str> {
        self.changes_error.as_deref()
    }

    pub fn history(&self) -> Option<&GitHistoryDto> {
        self.history.as_ref()
    }

    pub fn history_revision(&self) -> u64 {
        self.history_revision
    }

    pub fn history_loaded(&self) -> bool {
        self.history_loaded
    }

    pub fn history_loading(&self) -> bool {
        self.history_in_flight && !self.history_loaded
    }

    pub fn history_error(&self) -> Option<&str> {
        self.history_error.as_deref()
    }

    pub fn view(&self) -> GitPanelView {
        self.view
    }

    pub fn view_revision(&self) -> u64 {
        self.view_revision
    }

    pub fn set_view(&mut self, view: GitPanelView) {
        if self.view == view {
            return;
        }
        self.view = view;
        self.view_revision = self.view_revision.wrapping_add(1);
    }

    /// Ask the mounted Git dialog to open one of its overlays.
    pub fn request_overlay(&mut self, overlay: GitPanelOverlay) {
        self.overlay_request = Some(overlay);
    }

    /// Take the pending overlay request for the next dialog adoption.
    pub fn take_overlay_request(&mut self) -> Option<GitPanelOverlay> {
        self.overlay_request.take()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn notice_revision(&self) -> u64 {
        self.notice_revision
    }

    pub fn set_notice(&mut self, text: impl Into<String>) {
        self.notice = Some(truncate_chars(&text.into(), MAX_GIT_NOTICE_CHARS));
        self.notice_revision = self.notice_revision.wrapping_add(1);
    }

    pub fn clear_notice(&mut self) {
        if self.notice.take().is_some() {
            self.notice_revision = self.notice_revision.wrapping_add(1);
        }
    }

    pub fn stage_error(&self) -> Option<&str> {
        self.stage_error.as_deref()
    }

    pub fn stage_revision(&self) -> u64 {
        self.stage_revision
    }

    pub fn pending_stage_snapshot(&self) -> BTreeMap<String, bool> {
        self.pending_stage
            .iter()
            .map(|(path, entry)| (path.clone(), entry.stage))
            .collect()
    }

    pub fn is_pending_stage(&self, path: &str) -> bool {
        self.pending_stage.contains_key(path)
    }

    /// Checkbox state for one row: the optimistic pending intent wins until
    /// the daemon answers and the refreshed projection replaces it.
    pub fn effective_staged(&self, row: &GitChangeRowDto) -> bool {
        self.pending_stage
            .get(&row.path)
            .map_or(row.staged, |entry| entry.stage)
    }

    /// Paths currently checked for the next commit, in daemon row order.
    pub fn checked_paths(&self) -> Vec<String> {
        let Some(changes) = self.changes.as_ref() else {
            return Vec::new();
        };
        let mut seen = BTreeSet::new();
        let mut paths = Vec::new();
        for row in changes.tracked.iter().chain(changes.untracked.iter()) {
            if self.effective_staged(row) && seen.insert(row.path.clone()) {
                paths.push(row.path.clone());
            }
        }
        paths
    }

    pub fn has_staged_changes(&self) -> bool {
        self.changes.as_ref().is_some_and(|changes| {
            changes
                .tracked
                .iter()
                .chain(changes.untracked.iter())
                .any(|row| self.effective_staged(row))
        })
    }

    pub fn refresh_due(&self, now: Instant) -> bool {
        !self.changes_in_flight
            && self
                .last_refresh_at
                .is_none_or(|at| now.saturating_duration_since(at) >= GIT_PANEL_REFRESH_INTERVAL)
    }

    pub fn begin_changes_request(&mut self, key: (String, String), now: Instant) -> Option<u64> {
        if self.sync_key(key) {
            self.clear_notice();
        }
        if self.changes_in_flight {
            return None;
        }
        self.changes_generation = self.changes_generation.wrapping_add(1);
        self.changes_in_flight = true;
        self.last_refresh_at = Some(now);
        Some(self.changes_generation)
    }

    pub fn fail_changes_request(&mut self, generation: u64) {
        if self.changes_generation == generation {
            self.changes_in_flight = false;
        }
    }

    /// Apply one Changes completion. Returns true when accepted.
    pub fn apply_changes(
        &mut self,
        generation: u64,
        key: &(String, String),
        result: Option<GitChangesDto>,
        error: Option<String>,
        now: Instant,
    ) -> bool {
        if self.key.as_ref() != Some(key)
            || self.changes_generation != generation
            || !self.changes_in_flight
        {
            return false;
        }
        self.changes_in_flight = false;
        let Some(changes) = result else {
            self.changes_error =
                Some(error.unwrap_or_else(|| "git changes read failed".to_string()));
            self.changes_revision = self.changes_revision.wrapping_add(1);
            return true;
        };
        let was_loaded = self.changes_loaded;
        let old_staged = self
            .changes
            .as_ref()
            .map(staged_path_set)
            .unwrap_or_default();
        let new_staged = staged_path_set(&changes);
        let staged_changed = old_staged != new_staged;
        self.changes = Some(changes);
        self.changes_loaded = true;
        self.changes_error = None;
        self.changes_revision = self.changes_revision.wrapping_add(1);
        // The first load after a workspace switch records the baseline; only a
        // selection change the user made while watching arms generation.
        if staged_changed && was_loaded {
            self.on_staged_changed(now);
        }
        true
    }

    fn on_staged_changed(&mut self, now: Instant) {
        self.generation = self.generation.wrapping_add(1);
        self.generation_in_flight = false;
        self.pending_generated = None;
        self.generated_revision = self.generated_revision.wrapping_add(1);
        self.debounce_due = if self.has_staged_changes() {
            Some(now + GIT_COMMIT_DEBOUNCE)
        } else {
            None
        };
    }

    pub fn begin_history_request(&mut self, key: (String, String)) -> Option<u64> {
        self.sync_key(key);
        if self.history_in_flight {
            return None;
        }
        self.history_generation = self.history_generation.wrapping_add(1);
        self.history_in_flight = true;
        Some(self.history_generation)
    }

    pub fn fail_history_request(&mut self, generation: u64) {
        if self.history_generation == generation {
            self.history_in_flight = false;
        }
    }

    pub fn apply_history(
        &mut self,
        generation: u64,
        key: &(String, String),
        result: Option<GitHistoryDto>,
        error: Option<String>,
    ) -> bool {
        if self.key.as_ref() != Some(key)
            || self.history_generation != generation
            || !self.history_in_flight
        {
            return false;
        }
        self.history_in_flight = false;
        match result {
            Some(history) => {
                self.history = Some(history);
                self.history_loaded = true;
                self.history_error = None;
            }
            None => {
                self.history_error =
                    Some(error.unwrap_or_else(|| "git history read failed".to_string()));
            }
        }
        self.history_revision = self.history_revision.wrapping_add(1);
        true
    }

    pub fn begin_stage(&mut self, paths: &[String], stage: bool) -> Option<u64> {
        let mut inserted = false;
        let request_id = self.stage_request_id.wrapping_add(1);
        for path in paths {
            if path.is_empty() || self.pending_stage.contains_key(path) {
                continue;
            }
            self.pending_stage
                .insert(path.clone(), PendingStageEntry { stage, request_id });
            inserted = true;
        }
        if !inserted {
            return None;
        }
        self.stage_request_id = request_id;
        self.stage_in_flight = self.stage_in_flight.saturating_add(1);
        self.stage_error = None;
        self.stage_revision = self.stage_revision.wrapping_add(1);
        Some(request_id)
    }

    pub fn fail_stage_spawn(&mut self, request_id: u64, paths: &[String]) -> bool {
        self.finish_stage(
            request_id,
            paths,
            Some("TUI command channel unavailable".into()),
        )
    }

    pub fn finish_stage(
        &mut self,
        request_id: u64,
        paths: &[String],
        error: Option<String>,
    ) -> bool {
        let mut matched = false;
        for path in paths {
            let matches = self
                .pending_stage
                .get(path)
                .is_some_and(|entry| entry.request_id == request_id);
            if matches {
                self.pending_stage.remove(path);
                matched = true;
            }
        }
        if !matched && self.stage_in_flight == 0 {
            return false;
        }
        if matched {
            self.stage_in_flight = self.stage_in_flight.saturating_sub(1);
        }
        match error {
            Some(message) => {
                self.stage_error = Some(truncate_chars(&message, MAX_GIT_NOTICE_CHARS));
                self.set_notice(format!("Stage change failed: {message}"));
            }
            None => self.stage_error = None,
        }
        self.stage_revision = self.stage_revision.wrapping_add(1);
        true
    }

    /// Time until the debounce deadline, or None when nothing is armed.
    pub fn debounce_remaining(&self, now: Instant) -> Option<Duration> {
        self.debounce_due
            .map(|due| due.saturating_duration_since(now))
    }

    pub fn debounce_reached(&self, now: Instant) -> bool {
        self.debounce_due.is_some_and(|due| due <= now)
    }

    pub fn begin_generate(&mut self, now: Instant) -> Option<u64> {
        if self.generation_in_flight || !self.debounce_reached(now) {
            return None;
        }
        self.debounce_due = None;
        self.generation = self.generation.wrapping_add(1);
        self.generation_in_flight = true;
        Some(self.generation)
    }

    pub fn fail_generate_spawn(&mut self, generation: u64) {
        if self.generation == generation {
            self.generation_in_flight = false;
        }
    }

    pub fn apply_generated(
        &mut self,
        generation: u64,
        text: String,
        model: String,
        reasoning: Option<String>,
    ) -> bool {
        if self.generation != generation || !self.generation_in_flight {
            return false;
        }
        self.generation_in_flight = false;
        self.pending_generated = Some(PendingCommitMessage {
            message: truncate_bytes(&text, MAX_PENDING_COMMIT_MESSAGE_BYTES),
            model: model.clone(),
            reasoning: reasoning.clone(),
        });
        self.active_model = Some(model);
        self.active_reasoning = reasoning;
        self.generated_revision = self.generated_revision.wrapping_add(1);
        true
    }

    pub fn apply_generated_refused(&mut self, generation: u64, code: &str) -> bool {
        if self.generation != generation || !self.generation_in_flight {
            return false;
        }
        self.generation_in_flight = false;
        self.pending_generated = None;
        self.generated_revision = self.generated_revision.wrapping_add(1);
        self.set_notice(format!("Commit message unavailable: {code}"));
        true
    }

    pub fn apply_generated_error(&mut self, generation: u64, message: &str) -> bool {
        if self.generation != generation || !self.generation_in_flight {
            return false;
        }
        self.generation_in_flight = false;
        self.pending_generated = None;
        self.generated_revision = self.generated_revision.wrapping_add(1);
        self.set_notice(format!("Commit message generation failed: {message}"));
        true
    }

    /// Cancel any armed debounce and fence the request in flight.
    pub fn cancel_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.generation_in_flight = false;
        self.debounce_due = None;
    }

    /// Re-arm generation to run on the next service tick.
    pub fn arm_generation_now(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.generation_in_flight = false;
        self.pending_generated = None;
        self.generated_revision = self.generated_revision.wrapping_add(1);
        self.debounce_due = if self.has_staged_changes() {
            Some(Instant::now())
        } else {
            None
        };
    }

    /// Unique id for a commit or push request issued by the panel.
    pub fn next_action_id(&mut self) -> u64 {
        self.next_action = self.next_action.wrapping_add(1);
        self.next_action
    }

    pub fn generation_in_flight(&self) -> bool {
        self.generation_in_flight
    }

    pub fn pending_generated(&self) -> Option<&PendingCommitMessage> {
        self.pending_generated.as_ref()
    }

    pub fn take_pending_generated(&mut self) -> Option<PendingCommitMessage> {
        let message = self.pending_generated.take();
        if message.is_some() {
            self.generated_revision = self.generated_revision.wrapping_add(1);
        }
        message
    }

    pub fn generated_revision(&self) -> u64 {
        self.generated_revision
    }

    pub fn commit_model(&self) -> Option<&str> {
        self.commit_model.as_deref()
    }

    pub fn commit_reasoning(&self) -> Option<&ReasoningMode> {
        self.commit_reasoning.as_ref()
    }

    pub fn set_commit_model(&mut self, model: String, reasoning: Option<ReasoningMode>) {
        self.commit_model = Some(model.clone());
        self.commit_reasoning = reasoning.clone();
        self.active_model = Some(model);
        self.active_reasoning = reasoning.as_ref().map(|mode| mode.detail());
        self.arm_generation_now();
    }

    /// Model/reasoning labels shown in the panel footer.
    pub fn display_labels(
        &self,
        session_model: &str,
        session_reasoning: &ReasoningMode,
    ) -> (String, String) {
        let model = self
            .active_model
            .clone()
            .or_else(|| self.commit_model.clone())
            .unwrap_or_else(|| {
                if session_model.is_empty() {
                    "inherit".to_string()
                } else {
                    session_model.to_string()
                }
            });
        let reasoning = self
            .active_reasoning
            .clone()
            .or_else(|| self.commit_reasoning.as_ref().map(ReasoningMode::detail))
            .unwrap_or_else(|| {
                if matches!(session_reasoning, ReasoningMode::Inherit) {
                    "inherit".to_string()
                } else {
                    session_reasoning.detail()
                }
            });
        (model, reasoning)
    }

    pub fn push_in_flight(&self) -> bool {
        self.push_in_flight
    }

    pub fn commit_in_flight(&self) -> bool {
        self.commit_in_flight
    }

    pub fn begin_commit(&mut self) -> bool {
        if self.commit_in_flight {
            return false;
        }
        self.commit_in_flight = true;
        true
    }

    pub fn finish_commit(&mut self) {
        self.commit_in_flight = false;
    }

    pub fn begin_push(&mut self) -> bool {
        if self.push_in_flight {
            return false;
        }
        self.push_in_flight = true;
        true
    }

    pub fn finish_push(&mut self) {
        self.push_in_flight = false;
    }

    pub fn insert_mode(&self) -> bool {
        self.insert_mode
    }

    pub fn set_insert_mode(&mut self, insert: bool) {
        self.insert_mode = insert;
    }

    pub fn insert_after_open(&self) -> bool {
        self.insert_after_open
    }

    pub fn set_insert_after_open(&mut self, pending: bool) {
        self.insert_after_open = pending;
    }

    pub fn pending_commit_action(&self) -> Option<&PendingCommitAction> {
        self.pending_commit_action.as_ref()
    }

    pub fn set_pending_commit_action(&mut self, action: PendingCommitAction) {
        self.pending_commit_action = Some(action);
    }

    pub fn take_pending_commit_action(&mut self) -> Option<PendingCommitAction> {
        self.pending_commit_action.take()
    }

    pub fn has_retained_commit_editor(&self) -> bool {
        self.retained_commit_editor.is_some()
    }

    pub fn retained_commit_editor(&self) -> Option<&EditorState> {
        self.retained_commit_editor.as_ref()
    }

    pub fn retained_commit_editor_mut(&mut self) -> Option<&mut EditorState> {
        self.retained_commit_editor.as_mut()
    }

    pub fn set_retained_commit_editor(&mut self, editor: Option<EditorState>) {
        self.retained_commit_editor = editor;
    }

    pub fn take_retained_commit_editor(&mut self) -> Option<EditorState> {
        self.retained_commit_editor.take()
    }
}

fn staged_path_set(changes: &GitChangesDto) -> BTreeSet<String> {
    changes
        .tracked
        .iter()
        .chain(changes.untracked.iter())
        .filter(|row| row.staged)
        .map(|row| row.path.clone())
        .collect()
}

fn truncate_chars(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    let mut out = value
        .chars()
        .take(max.saturating_sub(1))
        .collect::<String>();
    out.push('…');
    out
}

fn truncate_bytes(value: &str, max: usize) -> String {
    if value.len() <= max {
        return value.to_string();
    }
    let mut end = max;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    use codegg::protocol::git::{
        GitChangeKindDto, GitChangeRowDto, GitChangesDto, GitCommitDto, GitHistoryDto,
        GitReadConsistencyDto,
    };

    fn key() -> (String, String) {
        ("project-1".to_string(), "workspace-1".to_string())
    }

    fn row(path: &str, staged: bool) -> GitChangeRowDto {
        GitChangeRowDto {
            path: path.to_string(),
            old_path: None,
            kind: GitChangeKindDto::Modified,
            staged,
            unstaged: !staged,
            conflicted: false,
        }
    }

    fn changes(tracked: Vec<GitChangeRowDto>, untracked: Vec<GitChangeRowDto>) -> GitChangesDto {
        GitChangesDto {
            branch: Some("main".to_string()),
            head: Some("abc1234".to_string()),
            detached: false,
            upstream: None,
            ahead: None,
            behind: None,
            tracked,
            untracked,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            conflicted_count: 0,
            total_files: 0,
            truncated: false,
            consistency: GitReadConsistencyDto::LiveMutable,
        }
    }

    fn history(subject: &str) -> GitHistoryDto {
        GitHistoryDto {
            commits: vec![GitCommitDto {
                oid: "0123456789abcdef".to_string(),
                short_oid: "0123456".to_string(),
                parents: Vec::new(),
                author_name: "A".to_string(),
                author_email: "a@example.com".to_string(),
                author_time: 1,
                committer_name: "A".to_string(),
                committer_email: "a@example.com".to_string(),
                committer_time: 1,
                subject: subject.to_string(),
                body: String::new(),
                decorations: None,
            }],
            total: 1,
            truncated: false,
            consistency: GitReadConsistencyDto::LiveMutable,
        }
    }

    #[test]
    fn changes_completion_requires_the_live_generation_and_workspace_key() {
        let mut state = GitPanelState::new();
        let now = Instant::now();
        let generation = state
            .begin_changes_request(key(), now)
            .expect("first request");
        assert!(state.changes_loading());
        assert!(!state.apply_changes(
            generation.wrapping_add(1),
            &key(),
            Some(changes(vec![], vec![])),
            None,
            now
        ));
        assert!(!state.apply_changes(
            generation,
            &("other-project".to_string(), "workspace-1".to_string()),
            Some(changes(vec![], vec![])),
            None,
            now
        ));
        assert!(state.changes_in_flight());
        assert!(state.apply_changes(
            generation,
            &key(),
            Some(changes(vec![row("src/lib.rs", false)], vec![])),
            None,
            now
        ));
        assert!(!state.changes_in_flight());
        assert!(state.changes_loaded());
        assert_eq!(
            state.changes().expect("loaded").tracked[0].path,
            "src/lib.rs"
        );
    }

    #[test]
    fn first_changes_load_records_the_baseline_without_arming_generation() {
        let mut state = GitPanelState::new();
        let now = Instant::now();
        let first = state.begin_changes_request(key(), now).expect("first");
        assert!(state.apply_changes(
            first,
            &key(),
            Some(changes(vec![row("a.rs", true)], vec![])),
            None,
            now
        ));
        assert!(
            state.debounce_remaining(now).is_none(),
            "the baseline load must not arm generation"
        );
        let second = state.begin_changes_request(key(), now).expect("second");
        assert!(state.apply_changes(
            second,
            &key(),
            Some(changes(vec![row("a.rs", true), row("b.rs", true)], vec![])),
            None,
            now
        ));
        assert_eq!(
            state.debounce_remaining(now),
            Some(GIT_COMMIT_DEBOUNCE),
            "a staged-set change arms the debounce"
        );
        assert!(state.begin_generate(now).is_none());
        let generation = state
            .begin_generate(now + GIT_COMMIT_DEBOUNCE)
            .expect("deadline reached");
        assert!(state.generation_in_flight());
        assert!(state.begin_generate(now + GIT_COMMIT_DEBOUNCE).is_none());
        assert!(!state.apply_generated(
            generation.wrapping_add(1),
            "stale".to_string(),
            "model-a".to_string(),
            None
        ));
        assert!(state.pending_generated().is_none());
        assert!(state.apply_generated(
            generation,
            "Add the panel".to_string(),
            "model-a".to_string(),
            Some("high".to_string())
        ));
        let pending = state.pending_generated().expect("candidate");
        assert_eq!(pending.message, "Add the panel");
        assert_eq!(pending.model, "model-a");
        assert_eq!(pending.reasoning.as_deref(), Some("high"));
        assert!(!state.generation_in_flight());
    }

    #[test]
    fn generated_candidate_is_byte_bounded_and_a_refusal_is_reported() {
        let mut state = GitPanelState::new();
        let now = Instant::now();
        let first = state.begin_changes_request(key(), now).expect("first");
        state.apply_changes(
            first,
            &key(),
            Some(changes(vec![row("a.rs", true)], vec![])),
            None,
            now,
        );
        let second = state.begin_changes_request(key(), now).expect("second");
        state.apply_changes(
            second,
            &key(),
            Some(changes(vec![row("a.rs", true), row("b.rs", true)], vec![])),
            None,
            now,
        );
        let generation = state
            .begin_generate(now + GIT_COMMIT_DEBOUNCE)
            .expect("generation starts");
        let long = "x".repeat(MAX_PENDING_COMMIT_MESSAGE_BYTES + 128);
        assert!(state.apply_generated(generation, long, "model-a".to_string(), None));
        let pending = state.pending_generated().expect("bounded candidate");
        assert_eq!(pending.message.len(), MAX_PENDING_COMMIT_MESSAGE_BYTES);

        state.arm_generation_now();
        let next = state
            .begin_generate(Instant::now() + Duration::from_millis(1))
            .expect("second generation");
        assert!(state.apply_generated_refused(next, "commit_message_no_staged_changes"));
        assert!(state.pending_generated().is_none());
        assert!(state
            .notice()
            .is_some_and(|notice| notice.contains("commit_message_no_staged_changes")));
    }

    #[test]
    fn pending_stage_overlay_wins_until_its_own_completion_clears_it() {
        let mut state = GitPanelState::new();
        let now = Instant::now();
        let generation = state.begin_changes_request(key(), now).expect("request");
        state.apply_changes(
            generation,
            &key(),
            Some(changes(
                vec![row("a.rs", false), row("b.rs", true)],
                vec![row("new.rs", false)],
            )),
            None,
            now,
        );
        assert_eq!(state.checked_paths(), vec!["b.rs".to_string()]);
        let request_id = state
            .begin_stage(&["a.rs".to_string(), "b.rs".to_string()], true)
            .expect("stage request");
        assert!(state.is_pending_stage("a.rs"));
        assert!(state.effective_staged(&row("a.rs", false)));
        assert_eq!(state.pending_stage_snapshot().get("a.rs"), Some(&true));
        assert_eq!(
            state.checked_paths(),
            vec!["a.rs".to_string(), "b.rs".to_string()]
        );
        assert!(
            state.begin_stage(&["a.rs".to_string()], false).is_none(),
            "a path already pending is not queued twice"
        );
        assert!(state.finish_stage(request_id, &["a.rs".to_string()], None));
        assert!(!state.is_pending_stage("a.rs"));
        assert!(!state.effective_staged(&row("a.rs", false)));
        assert!(state.stage_error().is_none());
        assert!(!state.finish_stage(request_id, &["a.rs".to_string()], None));
    }

    #[test]
    fn failed_stage_completion_clears_pending_and_records_the_error() {
        let mut state = GitPanelState::new();
        let request_id = state
            .begin_stage(&["src/lib.rs".to_string()], false)
            .expect("stage request");
        assert!(state.fail_stage_spawn(request_id, &["src/lib.rs".to_string()]));
        assert!(!state.is_pending_stage("src/lib.rs"));
        assert_eq!(state.stage_error(), Some("TUI command channel unavailable"));
        assert!(state
            .notice()
            .is_some_and(|notice| notice.starts_with("Stage change failed:")));
    }

    #[test]
    fn history_completion_keeps_previous_rows_on_an_error() {
        let mut state = GitPanelState::new();
        let generation = state.begin_history_request(key()).expect("request");
        assert!(state.apply_history(generation, &key(), Some(history("first")), None));
        assert_eq!(state.history().expect("loaded").commits[0].subject, "first");
        let next = state.begin_history_request(key()).expect("second request");
        assert!(state.apply_history(next, &key(), None, Some("git unavailable".to_string())));
        assert_eq!(state.history().expect("kept").commits[0].subject, "first");
        assert_eq!(state.history_error(), Some("git unavailable"));
        assert!(state.history_loaded());
    }

    #[test]
    fn view_switch_and_commit_model_are_recorded_without_arming_without_staged_rows() {
        let mut state = GitPanelState::new();
        let rev = state.view_revision();
        state.set_view(GitPanelView::History);
        assert_eq!(state.view(), GitPanelView::History);
        assert_eq!(state.view_revision(), rev + 1);
        state.set_view(GitPanelView::History);
        assert_eq!(state.view_revision(), rev + 1, "same view is a no-op");
        state.set_commit_model(
            "model-b".to_string(),
            Some(ReasoningMode::Effort("high".to_string())),
        );
        assert_eq!(state.commit_model(), Some("model-b"));
        assert_eq!(
            state.commit_reasoning(),
            Some(&ReasoningMode::Effort("high".to_string()))
        );
        let (model, reasoning) = state.display_labels("session-model", &ReasoningMode::Inherit);
        assert_eq!(model, "model-b");
        assert_eq!(reasoning, "high");
        assert!(
            state.debounce_remaining(Instant::now()).is_none(),
            "no staged rows means no debounce is armed"
        );
    }

    #[test]
    fn reset_keeps_generations_monotonic_so_pre_reset_completions_are_dropped() {
        let mut state = GitPanelState::new();
        let now = Instant::now();
        let first = state.begin_changes_request(key(), now).expect("first");
        state.reset();
        let second = state
            .begin_changes_request(key(), now)
            .expect("post-reset request");
        assert!(second > first);
        assert!(
            !state.apply_changes(
                first,
                &key(),
                Some(changes(vec![row("stale.rs", false)], vec![])),
                None,
                now
            ),
            "a completion from before reset is stale"
        );
        assert!(state.changes_in_flight());
        assert!(state.apply_changes(
            second,
            &key(),
            Some(changes(vec![row("fresh.rs", false)], vec![])),
            None,
            now
        ));
        assert_eq!(state.changes().expect("fresh").tracked[0].path, "fresh.rs");
    }
}
