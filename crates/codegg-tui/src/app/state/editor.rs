//! TUI editor state.
//!
//! **Holds no document text.** Text reaches the render path only as a
//! scoped borrow of `DocumentController::try_snapshot()` inside a single
//! frame. `scripts/check_tui_editor_text_authority.py` enforces this.

use codegg_client::{DocumentControllerError, DocumentState};

use super::async_request::AsyncUiRequestState;
use crate::document_session::TuiDocumentSession;
use crate::editor::EditorMode;

/// Which lifecycle operation is in flight.
///
/// Drives the busy indicator and, on completion, the decision to clear
/// undo history. Every value except `None` corresponds to one
/// reconciliation transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorOperation {
    Open,
    Save,
    Reload,
    Resync,
    Close,
}

impl EditorOperation {
    /// Whether completing this operation invalidates frontend undo history.
    ///
    /// Reload, resync, and close can replace or drop the local replica, so
    /// inverse transactions recorded against the previous text no longer
    /// describe it. Open starts a fresh document. Save does not: it writes
    /// the same local text to disk, so undo stays meaningful.
    pub fn clears_undo_history(self) -> bool {
        !matches!(self, EditorOperation::Save)
    }
}

/// Presentation of one `DocumentState`.
///
/// Every `DocumentState` maps to a distinct, tested variant so a conflict
/// never renders like a transport failure and a read-only attachment never
/// renders like a writable one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorStatus {
    /// No document is attached.
    Closed,
    /// A document is being opened.
    Opening,
    /// Local replica matches the daemon.
    Synced,
    /// Local edits not yet accepted by the daemon.
    DirtyLocal,
    /// A local change is in flight.
    Flushing,
    /// The daemon reported something this replica cannot interpret; an
    /// explicit resync is required before editing.
    ResyncRequired,
    /// Disk changed under the document. The local draft is retained and
    /// surfaced; the editor never auto-resolves it.
    Conflict,
    /// Attached without a writer lease. Edits are refused.
    ReadOnly,
    /// Transport is down. The local draft is retained.
    Disconnected,
    /// The daemon no longer has this document. The local draft is retained.
    GoneWithDraft,
}

impl EditorStatus {
    /// Whether this state is a safety caveat rather than routine status.
    ///
    /// A conflict, a lost document, a dead transport, or a read-only
    /// attachment is something the reader must act on, so it outranks the
    /// chrome cluster's informational groups (including the server-state
    /// word). Routine states — synced, locally dirty, flushing — do not.
    pub fn is_caveat(&self) -> bool {
        matches!(
            self,
            EditorStatus::Conflict
                | EditorStatus::Disconnected
                | EditorStatus::GoneWithDraft
                | EditorStatus::ResyncRequired
                | EditorStatus::ReadOnly
        )
    }

    /// Map a controller state onto its presentation.
    pub fn from_state(state: &DocumentState) -> Self {
        match state {
            DocumentState::Closed => EditorStatus::Closed,
            DocumentState::Opening => EditorStatus::Opening,
            DocumentState::Synced => EditorStatus::Synced,
            DocumentState::DirtyLocal => EditorStatus::DirtyLocal,
            DocumentState::Flushing => EditorStatus::Flushing,
            DocumentState::ResyncRequired => EditorStatus::ResyncRequired,
            DocumentState::Conflict => EditorStatus::Conflict,
            DocumentState::ReadOnly => EditorStatus::ReadOnly,
            DocumentState::Disconnected => EditorStatus::Disconnected,
            DocumentState::GoneWithLocalDraft => EditorStatus::GoneWithDraft,
        }
    }

    /// Status-bar label. Distinct wording per state so a user can tell a
    /// retained-draft condition from a clean one without reading the banner.
    pub fn label(self) -> &'static str {
        match self {
            EditorStatus::Closed => "closed",
            EditorStatus::Opening => "opening…",
            EditorStatus::Synced => "synced",
            EditorStatus::DirtyLocal => "modified",
            EditorStatus::Flushing => "syncing…",
            EditorStatus::ResyncRequired => "resync required",
            EditorStatus::Conflict => "disk conflict — draft kept",
            EditorStatus::ReadOnly => "read-only",
            EditorStatus::Disconnected => "disconnected — draft kept",
            EditorStatus::GoneWithDraft => "document gone — draft kept",
        }
    }

    /// Whether the editor must refuse local edits in this state.
    pub fn blocks_edits(self) -> bool {
        matches!(
            self,
            EditorStatus::Closed
                | EditorStatus::Opening
                | EditorStatus::ReadOnly
                | EditorStatus::Conflict
                | EditorStatus::Disconnected
                | EditorStatus::ResyncRequired
                | EditorStatus::GoneWithDraft
        )
    }
}

/// Severity of a surfaced controller error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EditorNoticeSeverity {
    /// A transient condition. The user may simply try again.
    Transient,
    /// The request was refused. The document state is unchanged.
    Refused,
    /// The document needs a decision the editor will not make for the user.
    Actionable,
}

/// Presentation of one `DocumentControllerError`.
///
/// `LifecycleBusy` and the queue bounds are expected conditions under rapid
/// editing, not failures, and get their own wording so the user is not told
/// an edit "failed" when it was merely deferred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorNotice {
    /// A destructive phase (save, reload, resync, close) is in flight.
    Busy,
    /// The pending transaction queue is at its entry bound.
    QueueFull,
    /// The pending transaction queue is at its byte bound.
    QueueBytes,
    /// The attachment holds no writer lease.
    ReadOnly,
    /// No document is attached.
    NotOpen,
    /// Another attachment already owns this document.
    AlreadyOpen,
    /// The daemon reported a disk conflict.
    Conflict,
    /// The replica cannot proceed without an explicit resync.
    ResyncRequired,
    /// The edit was rejected by the document engine.
    Rejected(String),
    /// The daemon answered with something unexpected.
    UnexpectedResponse(String),
    /// The transport failed.
    Transport(String),
    /// A verb ran and reported what it did or why it did nothing.
    ///
    /// Not an error, and deliberately a separate variant rather than a
    /// `Rejected`: "nothing is selected" and "the pattern matched nothing"
    /// are answers, not failures, and rendering them in error wording would
    /// tell the reader their buffer is broken when it is fine.
    ///
    /// `Transient` severity because it describes one keystroke's outcome, not
    /// a condition that will still be true on the next frame.
    Note(String),
}

impl EditorNotice {
    /// Map a controller error onto its presentation.
    pub fn from_error(error: &DocumentControllerError) -> Self {
        match error {
            DocumentControllerError::LifecycleBusy => EditorNotice::Busy,
            DocumentControllerError::QueueFull => EditorNotice::QueueFull,
            DocumentControllerError::QueueBytes => EditorNotice::QueueBytes,
            DocumentControllerError::ReadOnly => EditorNotice::ReadOnly,
            DocumentControllerError::NotOpen => EditorNotice::NotOpen,
            DocumentControllerError::AlreadyOpen => EditorNotice::AlreadyOpen,
            DocumentControllerError::Conflict => EditorNotice::Conflict,
            DocumentControllerError::ResyncRequired => EditorNotice::ResyncRequired,
            DocumentControllerError::Edit(inner) => EditorNotice::Rejected(inner.to_string()),
            DocumentControllerError::Response(message) => {
                EditorNotice::UnexpectedResponse(message.clone())
            }
            DocumentControllerError::Transport(message) => EditorNotice::Transport(message.clone()),
        }
    }

    /// Map a bare transport string, for failures raised before the
    /// controller produced a typed error.
    pub fn from_transport(message: String) -> Self {
        EditorNotice::Transport(message)
    }

    pub fn severity(&self) -> EditorNoticeSeverity {
        match self {
            EditorNotice::Busy
            | EditorNotice::QueueFull
            | EditorNotice::QueueBytes
            | EditorNotice::Transport(_)
            | EditorNotice::UnexpectedResponse(_)
            | EditorNotice::Note(_) => EditorNoticeSeverity::Transient,
            EditorNotice::ReadOnly
            | EditorNotice::NotOpen
            | EditorNotice::AlreadyOpen
            | EditorNotice::Rejected(_) => EditorNoticeSeverity::Refused,
            EditorNotice::Conflict | EditorNotice::ResyncRequired => {
                EditorNoticeSeverity::Actionable
            }
        }
    }

    /// Single-line banner text.
    pub fn message(&self) -> String {
        match self {
            EditorNotice::Busy => {
                "Busy: another document operation is running — try again when it finishes"
                    .to_string()
            }
            EditorNotice::QueueFull => {
                "Edit queue is full — wait for pending changes to reach the daemon".to_string()
            }
            EditorNotice::QueueBytes => {
                "Edit queue byte limit reached — wait for pending changes to reach the daemon"
                    .to_string()
            }
            EditorNotice::ReadOnly => {
                "Read-only: this document is not attached as the writer".to_string()
            }
            EditorNotice::NotOpen => "No document is open".to_string(),
            EditorNotice::AlreadyOpen => {
                "This document is already open in another attachment".to_string()
            }
            EditorNotice::Conflict => {
                "Disk conflict: the file changed underneath this document. Your draft is kept — \
                 reload to take the disk version, which discards the draft"
                    .to_string()
            }
            EditorNotice::ResyncRequired => {
                "This replica is out of step with the daemon — run a resync before editing"
                    .to_string()
            }
            EditorNotice::Rejected(detail) => format!("Edit rejected: {detail}"),
            EditorNotice::UnexpectedResponse(detail) => {
                format!("Unexpected daemon response: {detail}")
            }
            EditorNotice::Transport(detail) => {
                format!("Daemon transport failed: {detail} — your draft is kept")
            }
            EditorNotice::Note(detail) => detail.clone(),
        }
    }
}

/// A window position to apply once, to the next successful open.
///
/// The restore path carries the persisted locator here while `DocumentOpen`
/// is in flight; `apply_editor_opened` takes it after `reset_for_open`, so a
/// stale completion can never apply it to a different document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorPendingPresentation {
    pub cursor_byte: usize,
    pub viewport_line: usize,
    pub view_scroll: Option<usize>,
}

/// One generation- and local-revision-bound idle completion schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorCompletionDebounce {
    pub generation: u64,
    pub local_revision: codegg_document::DocumentRevision,
    pub due_at: std::time::Instant,
}

/// The editor's frontend state for the current attachment.
pub struct EditorState {
    /// The attached document session, or `None` when nothing is open.
    ///
    /// One controller owns one attachment, so switching documents closes the
    /// previous controller before opening the next.
    pub session: Option<TuiDocumentSession>,
    /// Path currently open or being opened, relative to [`scope`].
    pub path: Option<String>,
    /// Which authority root `path` is relative to.
    ///
    /// Part of the open document's identity, not a display detail: a global
    /// agent `build.toml` and a workspace file `build.toml` are different
    /// documents, so this must travel with `path` when deciding whether the
    /// editor already holds what was asked for, and when deciding whether a
    /// successful save should refresh the agent registry.
    pub scope: codegg_protocol::document::DocumentScope,
    /// Request tracking for async lifecycle completions.
    pub request: AsyncUiRequestState,
    /// Bumped on close and on every document switch, so a completion for a
    /// previous attachment is discarded.
    pub generation: u64,
    /// The open generation for which the one-shot LSP sync settlement was
    /// already scheduled, if any. Prevents a second read for the same open.
    pub lsp_sync_settlement_generation: Option<u64>,
    /// Cancellation for the current one-shot settlement read.
    pub lsp_sync_settlement_cancel: Option<tokio_util::sync::CancellationToken>,
    /// One diagnostics refresh allowed after settlement reports Synced, if
    /// the initial diagnostics subscription completed before that witness.
    pub lsp_sync_settlement_diagnostics_retry: Option<u64>,
    /// Lifecycle operation in flight, if any.
    pub operation: Option<EditorOperation>,
    /// Last surfaced controller error, if any.
    pub notice: Option<EditorNotice>,
    /// Last observed controller state.
    pub status: EditorStatus,
    /// Whether the attachment was opened requesting the writer lease.
    pub wants_writer: bool,
    /// Set by `:wq` so the document closes once the preceding save is accepted:
    /// closing earlier would discard the draft the user asked to keep.
    pub close_after_save: bool,
    /// Whether this document is a provisional template draft: created but never
    /// saved, so closing it without a save removes the file the create wrote.
    /// The file does exist between create and close — the editor holds no text
    /// of its own — and this flag only bounds how long it may outlive intent.
    /// It rides the state, which is parked and restored with its file tab.
    pub provisional_create: bool,
    /// Set when the attached document was deleted, so the manifest stops
    /// recording a locator that no longer names a file. Cleared by the next
    /// open.
    pub locator_suppressed: bool,
    /// Diagnostics, read results, and semantic spans bound to this document
    /// generation. Contains no document text.
    pub lsp: crate::editor_lsp::EditorLspState,
    /// Completion popup state bound to this document generation. Typed
    /// candidates and presentation identity only; never document text.
    pub completion: crate::editor_completion::EditorCompletionState,
    /// A prefix leaf's effect, waiting for the App layer to run it.
    ///
    /// One hop, not a second grammar: the prefix resolver sets it and the App
    /// drains it on the very next statement, so a leaf can never leave a stale
    /// request armed.
    ///
    /// It lives on the editor state rather than on the LSP state because it is
    /// an **editor** fact, not a language-server one: a file picker and a
    /// clipboard verb are named here too, and neither is an LSP read. A scope
    /// change therefore no longer clears it — the document change below does.
    pub pending_effect: Option<crate::editor_effect::EditorPendingEffect>,
    /// When the quiet-period syntax-highlight re-request is due.
    ///
    /// See [`EditorState::arm_semantic_refresh`]. `None` means nothing is
    /// pending, so the render pump does no work at all in the common case.
    pub semantic_refresh_due_at: Option<std::time::Instant>,
    pub completion_debounce: Option<EditorCompletionDebounce>,
    pub inline_assist: crate::editor_inline_assist::InlineAssistState,
    pub keymap: crate::editor_keymap::EditorKeymap,
    /// Server-free syntax highlighting for the attached document.
    ///
    /// The always-available floor under the LSP semantic tokens: a bounded
    /// `syntect` scan keyed by path, theme and revision, so a machine with
    /// no language server installed still renders files coloured. Holds no
    /// document text — only byte ranges and colors.
    pub highlight: crate::editor_highlight::EditorHighlight,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            session: None,
            path: None,
            scope: codegg_protocol::document::DocumentScope::default(),
            request: AsyncUiRequestState::new(),
            generation: 0,
            lsp_sync_settlement_generation: None,
            lsp_sync_settlement_cancel: None,
            lsp_sync_settlement_diagnostics_retry: None,
            operation: None,
            notice: None,
            semantic_refresh_due_at: None,
            completion_debounce: None,
            status: EditorStatus::Closed,
            wants_writer: false,
            close_after_save: false,
            provisional_create: false,
            lsp: crate::editor_lsp::EditorLspState::default(),
            completion: crate::editor_completion::EditorCompletionState::default(),
            pending_effect: None,
            locator_suppressed: false,
            inline_assist: crate::editor_inline_assist::InlineAssistState::default(),
            keymap: crate::editor_keymap::EditorKeymap::defaults(),
            highlight: crate::editor_highlight::EditorHighlight::default(),
        }
    }
}

impl EditorState {
    /// Whether a document is attached.
    pub fn is_open(&self) -> bool {
        self.session.is_some()
    }

    /// Whether a lifecycle operation is in flight.
    pub fn is_busy(&self) -> bool {
        self.operation.is_some()
    }

    /// Whether the buffer owns keyboard input, given the route's mode.
    ///
    /// Takes the mode as a parameter rather than reading a second stored fact,
    /// because there is only one axis: `Insert` hands the keyboard to the
    /// document and `Normal` leaves it with the Helix verbs plus the bottom
    /// input box. Asking the state where "focus" is — the question this used
    /// to answer from a field that could disagree with the mode — is what made
    /// the editor look dead while rendering a file.
    pub fn buffer_focused(&self, mode: crate::input::InputMode) -> bool {
        mode == crate::input::InputMode::Insert && self.is_open()
    }

    /// Whether the attachment currently holds the writer lease.
    pub fn is_writer(&self) -> bool {
        self.session
            .as_ref()
            .and_then(|session| session.attachment_info())
            .is_some_and(|info| info.is_writer)
    }

    /// Current buffer mode, or `Normal` when no document is open.
    pub fn mode(&self) -> EditorMode {
        self.session
            .as_ref()
            .map(|session| session.presentation().mode)
            .unwrap_or(EditorMode::Normal)
    }

    /// Record a surfaced controller error.
    pub fn set_notice(&mut self, notice: EditorNotice) {
        self.notice = Some(notice);
    }

    /// Clear the surfaced error, for example after a successful retry.
    pub fn clear_notice(&mut self) {
        self.notice = None;
    }

    /// Arm a quiet-period re-request of this document's syntax highlighting.
    ///
    /// A local edit drops every semantic span, because they are bound to a
    /// replica revision that the edit has just moved past. Refusing to paint
    /// them is correct. Dropping them and *never asking again* is not: the
    /// editor went permanently colourless on the first keystroke of every
    /// session, and the only way back was reopening the file or pressing a key
    /// nothing on screen named.
    ///
    /// So the re-request is deferred, not dropped: each edit re-arms this
    /// timer, and the render pump issues **one** request once typing pauses.
    /// Per-keystroke requests would storm the server; no request at all
    /// strands the user with a monochrome file that looks broken.
    pub fn arm_semantic_refresh(&mut self, at: std::time::Instant) {
        self.semantic_refresh_due_at = Some(at);
    }

    /// Whether the quiet period has elapsed and the highlight is due.
    ///
    /// Pure over `now` so the timing rule is testable without a clock, and it
    /// consumes the arming so the pump cannot re-fire it every frame.
    pub fn take_semantic_refresh_due(&mut self, now: std::time::Instant) -> bool {
        match self.semantic_refresh_due_at {
            Some(due) if now >= due => {
                self.semantic_refresh_due_at = None;
                true
            }
            _ => false,
        }
    }

    /// Arm one idle completion request for the current local document revision.
    pub fn arm_completion_debounce(
        &mut self,
        local_revision: codegg_document::DocumentRevision,
        due_at: std::time::Instant,
    ) {
        self.completion_debounce = Some(EditorCompletionDebounce {
            generation: self.generation,
            local_revision,
            due_at,
        });
    }

    /// Consume the pending completion schedule only after its idle interval.
    pub fn take_completion_debounce_due(
        &mut self,
        now: std::time::Instant,
    ) -> Option<EditorCompletionDebounce> {
        if self
            .completion_debounce
            .is_some_and(|schedule| now >= schedule.due_at)
        {
            self.completion_debounce.take()
        } else {
            None
        }
    }

    pub fn completion_debounce_is_armed(&self) -> bool {
        self.completion_debounce.is_some()
    }

    pub fn cancel_completion_debounce(&mut self) {
        self.completion_debounce = None;
    }

    /// Disarm any armed multi-key prefix.
    ///
    /// Called wherever the surface the pending key was aimed at stops being the
    /// one on screen: leaving the editor route and moving focus to the tree
    /// pane. A `g` armed over one buffer and answered over another would jump
    /// the cursor somewhere the user never asked for, which is the same
    /// defect as resolving a relative path against the wrong root.
    pub fn disarm_prefix(&mut self) {
        if let Some(session) = self.session.as_mut() {
            session.presentation_mut().disarm_prefix();
        }
    }

    /// Invalidate every in-flight completion and detach the session.
    ///
    /// Called when the editor closes or switches documents. Bumping the
    /// generation means a completion that arrives afterwards is discarded
    /// rather than applied to the new attachment.
    /// Advance the editor attachment generation and cancel its one-shot LSP
    /// settlement, if one is in flight.
    pub fn bump_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cancel_completion_debounce();
        self.lsp_sync_settlement_generation = None;
        self.lsp_sync_settlement_diagnostics_retry = None;
        if let Some(cancel) = self.lsp_sync_settlement_cancel.take() {
            cancel.cancel();
        }
    }

    /// Claim the one allowed settlement read for this open generation.
    pub fn begin_lsp_sync_settlement(&mut self, generation: u64) -> bool {
        if self.generation != generation || self.lsp_sync_settlement_generation == Some(generation)
        {
            return false;
        }
        self.lsp_sync_settlement_generation = Some(generation);
        true
    }

    pub fn detach(&mut self) {
        self.bump_generation();
        self.request.cancel();
        self.operation = None;
        // A pending refresh belongs to the document being closed. Firing it
        // after the next open would highlight the wrong file.
        self.semantic_refresh_due_at = None;
        self.session = None;
        self.path = None;
        self.scope = codegg_protocol::document::DocumentScope::default();
        self.locator_suppressed = false;
        self.status = EditorStatus::Closed;
        self.notice = None;
        self.wants_writer = false;
        self.close_after_save = false;
        // A detached state owes no discard; a failed open must never delete.
        self.provisional_create = false;
        self.lsp.reset();
        self.completion.clear();
        self.inline_assist.clear();
        // A parked effect is aimed at the document the editor was showing.
        // A file picker opened against a document the editor no longer shows
        // is stale, so a document change discards it — the same fate it had
        // when the slot lived on the LSP state, but for a reason that no
        // longer depends on the language server.
        self.pending_effect = None;
        // The built-in highlighter keys on path, code theme, and revision —
        // and a fresh attachment to an unmodified file is *revision 0*, so
        // reopening the same path after discarding edits would otherwise
        // hand the new document the previous one's colors. Detaching is the
        // one point that unambiguously means "a different document".
        self.highlight.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_client::DocumentControllerError;

    #[test]
    fn every_controller_state_maps_to_a_distinct_status() {
        let states = [
            DocumentState::Closed,
            DocumentState::Opening,
            DocumentState::Synced,
            DocumentState::DirtyLocal,
            DocumentState::Flushing,
            DocumentState::ResyncRequired,
            DocumentState::Conflict,
            DocumentState::ReadOnly,
            DocumentState::Disconnected,
            DocumentState::GoneWithLocalDraft,
        ];
        let mut mapped: Vec<EditorStatus> = states.iter().map(EditorStatus::from_state).collect();
        let before = mapped.len();
        mapped.sort_by_key(|status| status.label());
        mapped.dedup();
        assert_eq!(mapped.len(), before, "each state needs distinct wording");
        assert!(states.iter().all(|state| {
            let label = EditorStatus::from_state(state).label();
            !label.is_empty()
        }));
    }

    #[test]
    fn only_writable_ready_states_allow_edits() {
        assert!(!EditorStatus::Synced.blocks_edits());
        assert!(!EditorStatus::DirtyLocal.blocks_edits());
        assert!(!EditorStatus::Flushing.blocks_edits());
        for blocked in [
            EditorStatus::Closed,
            EditorStatus::Opening,
            EditorStatus::ResyncRequired,
            EditorStatus::Conflict,
            EditorStatus::ReadOnly,
            EditorStatus::Disconnected,
            EditorStatus::GoneWithDraft,
        ] {
            assert!(blocked.blocks_edits(), "{blocked:?} must block edits");
        }
    }

    #[test]
    fn every_controller_error_maps_to_a_distinct_notice_message() {
        let errors = vec![
            DocumentControllerError::LifecycleBusy,
            DocumentControllerError::ReadOnly,
            DocumentControllerError::NotOpen,
            DocumentControllerError::AlreadyOpen,
            DocumentControllerError::QueueFull,
            DocumentControllerError::QueueBytes,
            DocumentControllerError::ResyncRequired,
            DocumentControllerError::Conflict,
            DocumentControllerError::Edit(codegg_document::DocumentError::OutOfBounds),
            DocumentControllerError::Response("weird".into()),
            DocumentControllerError::Transport("pipe closed".into()),
        ];
        let mut messages: Vec<String> = errors
            .iter()
            .map(|error| EditorNotice::from_error(error).message())
            .collect();
        let before = messages.len();
        messages.sort();
        messages.dedup();
        assert_eq!(
            messages.len(),
            before,
            "each error needs distinct presentation, got {messages:?}"
        );
    }

    #[test]
    fn queue_and_busy_are_transient_while_conflict_is_actionable() {
        assert_eq!(
            EditorNotice::from_error(&DocumentControllerError::LifecycleBusy).severity(),
            EditorNoticeSeverity::Transient
        );
        assert_eq!(
            EditorNotice::from_error(&DocumentControllerError::QueueFull).severity(),
            EditorNoticeSeverity::Transient
        );
        assert_eq!(
            EditorNotice::from_error(&DocumentControllerError::Conflict).severity(),
            EditorNoticeSeverity::Actionable
        );
        assert_eq!(
            EditorNotice::from_error(&DocumentControllerError::ResyncRequired).severity(),
            EditorNoticeSeverity::Actionable
        );
    }

    #[test]
    fn conflict_notice_states_the_draft_is_kept_and_is_never_auto_resolved() {
        let message = EditorNotice::from_error(&DocumentControllerError::Conflict).message();
        assert!(message.contains("draft is kept"), "{message}");
        assert!(!message.contains("automatically"), "{message}");
    }

    #[test]
    fn reconciliation_operations_clear_undo_history_but_save_does_not() {
        assert!(EditorOperation::Open.clears_undo_history());
        assert!(EditorOperation::Reload.clears_undo_history());
        assert!(EditorOperation::Resync.clears_undo_history());
        assert!(EditorOperation::Close.clears_undo_history());
        assert!(!EditorOperation::Save.clears_undo_history());
    }

    #[test]
    fn detach_invalidates_in_flight_completions() {
        let mut state = EditorState::default();
        let generation = state.generation;
        state.request.begin();
        state.operation = Some(EditorOperation::Open);
        state.path = Some("src/lib.rs".into());
        state.detach();
        assert_ne!(state.generation, generation);
        assert!(state.request.is_cancelled());
        assert!(state.operation.is_none());
        assert!(state.session.is_none());
        assert!(state.path.is_none());
        assert_eq!(state.status, EditorStatus::Closed);
    }

    #[test]
    fn settlement_is_one_shot_and_generation_bump_cancels_it() {
        let mut state = EditorState {
            generation: 7,
            ..Default::default()
        };
        let cancel = tokio_util::sync::CancellationToken::new();

        assert!(state.begin_lsp_sync_settlement(7));
        assert!(!state.begin_lsp_sync_settlement(7));
        state.lsp_sync_settlement_cancel = Some(cancel.clone());
        state.bump_generation();

        assert!(cancel.is_cancelled(), "a generation bump cancels the read");
        assert_eq!(state.lsp_sync_settlement_generation, None);
        assert!(
            !state.begin_lsp_sync_settlement(7),
            "the old generation is stale"
        );
        assert!(state.begin_lsp_sync_settlement(8));
        assert!(!state.begin_lsp_sync_settlement(8));
    }

    #[test]
    fn default_state_reports_no_document_and_no_focus() {
        let state = EditorState::default();
        assert!(!state.is_open());
        assert!(!state.is_busy());
        assert!(!state.buffer_focused(crate::input::InputMode::Insert));
        assert!(!state.buffer_focused(crate::input::InputMode::Normal));
        assert!(!state.is_writer());
        assert_eq!(state.mode(), EditorMode::Normal);
    }
}
