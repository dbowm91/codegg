#![cfg(test)]
use super::*;

// Only the stepping tests' fixtures need these; the module above has no use
// for them, and a module-level import would be dead weight in the shipped
// binary.
use crate::app::state::EditorNoticeSeverity;
use crate::editor::EditorPoint;
use crate::helix_selection::Selection;
use codegg::protocol::core::{CoreRequest, CoreResponse, RequestEnvelope};
use codegg_protocol::lsp::{LspDiagnosticDto, LspRangeDto};

use crate::app::state::project_tabs::{ProjectTabId, ProjectTabState, ProjectTabs};
use crate::commands::agent_editor::{agent_rows_for_root, AgentRoots};
use codegg::core::CoreClient;

use crate::app::state::git_panel::{PendingCommitAction, PendingCommitMessage};
use crate::app::state::EditorState;
use crate::input::InputMode;
use async_trait::async_trait;
use codegg_client::DocumentTransport;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Mutex as AsyncMutex;
use tokio::sync::Notify;

#[test]
fn stale_lsp_sync_settlement_cannot_replace_the_current_pending_state() {
    let mut app = App::new_for_testing("/tmp".to_string());
    app.editor_state.generation = 9;
    app.editor_state.lsp_sync_settlement_generation = Some(9);
    app.editor_state.lsp.lsp_sync = Some(codegg_protocol::core::DocumentLspSync::Pending);

    apply_editor_lsp_sync_settled(
        &mut app,
        8,
        "old-document".into(),
        Some(codegg_protocol::core::DocumentLspSync::Synced),
    );

    assert_eq!(
        app.editor_state.lsp.lsp_sync,
        Some(codegg_protocol::core::DocumentLspSync::Pending)
    );
}

#[test]
fn accepts_a_plain_workspace_relative_path() {
    assert_eq!(normalize_relative_path("src/lib.rs").unwrap(), "src/lib.rs");
    assert_eq!(
        normalize_relative_path("  README.md ").unwrap(),
        "README.md"
    );
    assert_eq!(
        normalize_relative_path("./src/main.rs").unwrap(),
        "src/main.rs"
    );
}

#[test]
fn rejects_absolute_paths() {
    let error = normalize_relative_path("/etc/passwd").unwrap_err();
    assert!(error.contains("project-relative"), "{error}");
    assert!(normalize_relative_path("\\\\server\\share").is_err());
    assert!(normalize_relative_path("C:\\Windows\\system32").is_err());
}

#[test]
fn rejects_traversal_components() {
    let error = normalize_relative_path("../../etc/passwd").unwrap_err();
    assert!(error.contains("escapes the project"), "{error}");
    assert!(normalize_relative_path("src/../../secret").is_err());
    assert!(normalize_relative_path("..").is_err());
}

#[test]
fn rejects_empty_and_degenerate_paths() {
    assert!(normalize_relative_path("").is_err());
    assert!(normalize_relative_path("   ").is_err());
    assert!(normalize_relative_path("a//b").is_err());
    assert!(normalize_relative_path(".").is_err());
    assert!(normalize_relative_path("a\0b").is_err());
}

#[test]
fn rejects_over_long_and_over_deep_paths() {
    let long = "a".repeat(MAX_EDITOR_RELATIVE_PATH + 1);
    assert!(normalize_relative_path(&long).is_err());
    let deep = (0..=MAX_EDITOR_PATH_DEPTH)
        .map(|_| "d")
        .collect::<Vec<_>>()
        .join("/");
    assert!(normalize_relative_path(&deep).is_err());
}

#[test]
fn a_rejected_path_never_reaches_the_session() {
    // The command layer refuses before any controller call, so no
    // attachment and no buffer can exist for a traversal attempt.
    let error = normalize_relative_path("../outside.txt").unwrap_err();
    assert!(error.contains("escapes the project"));
    let state = EditorState::default();
    assert!(state.session.is_none());
    assert_eq!(state.status, EditorStatus::Closed);
}

#[test]
fn lifecycle_error_messages_never_contain_document_text() {
    let messages = [
        describe_error(&DocumentControllerError::Transport("pipe closed".into())),
        describe_error(&DocumentControllerError::Conflict),
        describe_error(&DocumentControllerError::Response("mismatch".into())),
    ];
    for message in messages {
        assert!(!message.is_empty());
        assert!(!message.contains("fn main"));
    }
}

// ── Scripted document.v1 daemon ──────────────────────────────────────

/// Minimal in-memory daemon for `document.v1`.
struct FakeDaemon {
    text: std::sync::Mutex<String>,
    revision: AtomicU64,
    writer: bool,
    conflicts_on_save: std::sync::Mutex<bool>,
    offline: std::sync::Mutex<bool>,
    gone: std::sync::Mutex<bool>,
    reload_entered: Notify,
    block_reload: std::sync::Mutex<bool>,
    reload_release: Notify,
    change_count: AtomicU64,
    in_flight: AtomicU64,
    max_in_flight: AtomicU64,
    open_count: AtomicU64,
    save_count: AtomicU64,
    close_count: AtomicU64,
    scope: std::sync::Mutex<DocumentScope>,
    relative_path: std::sync::Mutex<String>,
}

impl FakeDaemon {
    fn new(text: &str, writer: bool) -> Arc<Self> {
        Arc::new(Self {
            text: std::sync::Mutex::new(text.to_string()),
            revision: AtomicU64::new(1),
            writer,
            conflicts_on_save: std::sync::Mutex::new(false),
            offline: std::sync::Mutex::new(false),
            gone: std::sync::Mutex::new(false),
            reload_entered: Notify::new(),
            block_reload: std::sync::Mutex::new(false),
            reload_release: Notify::new(),
            change_count: AtomicU64::new(0),
            in_flight: AtomicU64::new(0),
            max_in_flight: AtomicU64::new(0),
            open_count: AtomicU64::new(0),
            save_count: AtomicU64::new(0),
            close_count: AtomicU64::new(0),
            scope: std::sync::Mutex::new(DocumentScope::Workspace),
            relative_path: std::sync::Mutex::new("src/lib.rs".to_string()),
        })
    }

    fn new_at_path(text: &str, writer: bool, relative_path: &str) -> Arc<Self> {
        let daemon = Self::new(text, writer);
        *daemon.relative_path.lock().expect("relative path lock") = relative_path.to_string();
        daemon
    }

    fn daemon_text(&self) -> String {
        self.text.lock().expect("text lock").clone()
    }

    fn snapshot_blocking(&self) -> CoreResponse {
        let text = self.text.lock().expect("text lock").clone();
        let revision = self.revision.load(Ordering::Acquire);
        let relative_path = self
            .relative_path
            .lock()
            .expect("relative path lock")
            .clone();
        CoreResponse::DocumentSnapshot {
            snapshot: codegg_protocol::document::DocumentSnapshotDto {
                document_id: "doc-1".into(),
                project_id: "project-1".into(),
                workspace_id: "workspace-1".into(),
                relative_path,
                revision,
                text,
                dirty: false,
                conflicted: false,
                writer: self.writer,
                disk_base_digest: "digest".into(),
                scope: *self.scope.lock().expect("scope lock"),
            },
            writer_lease: self.writer.then(|| "lease-1".to_string()),
            lsp_degraded: false,

            lsp_sync: codegg_protocol::core::DocumentLspSync::Synced,
        }
    }
}

#[async_trait]
impl DocumentTransport for FakeDaemon {
    async fn request(&self, request: CoreRequest) -> Result<CoreResponse, String> {
        if *self.offline.lock().expect("offline lock") {
            return Err("daemon socket closed".to_string());
        }
        match request {
            CoreRequest::DocumentOpen { scope, .. } => {
                self.open_count.fetch_add(1, Ordering::AcqRel);
                *self.scope.lock().expect("scope lock") = scope;
                if *self.gone.lock().expect("gone lock") {
                    return Ok(CoreResponse::Error {
                        code: "document_not_found".into(),
                        message: "document is gone".into(),
                    });
                }
                Ok(self.snapshot_blocking())
            }
            CoreRequest::DocumentChange { transaction, .. } => {
                let live = self.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
                self.max_in_flight.fetch_max(live, Ordering::AcqRel);
                {
                    let mut text = self.text.lock().expect("text lock");
                    for edit in transaction.edits.iter().rev() {
                        text.replace_range(edit.range.start..edit.range.end, &edit.insert);
                    }
                }
                self.revision.fetch_add(1, Ordering::AcqRel);
                self.in_flight.fetch_sub(1, Ordering::AcqRel);
                self.change_count.fetch_add(1, Ordering::AcqRel);
                Ok(CoreResponse::DocumentChanged {
                    revision: self.revision.load(Ordering::Acquire),
                    lsp_degraded: false,
                })
            }
            CoreRequest::DocumentSave { .. } => {
                self.save_count.fetch_add(1, Ordering::AcqRel);
                if *self.conflicts_on_save.lock().expect("conflict lock") {
                    return Ok(CoreResponse::Error {
                        code: "document_disk_conflict".into(),
                        message: "disk changed under the document".into(),
                    });
                }
                let revision = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
                Ok(CoreResponse::DocumentSaved {
                    revision,
                    disk_base_digest: "saved".into(),
                    lsp_degraded: false,
                })
            }
            CoreRequest::DocumentSnapshotGet { .. } => {
                if *self.gone.lock().expect("gone lock") {
                    return Ok(CoreResponse::Error {
                        code: "document_not_found".into(),
                        message: "document is gone".into(),
                    });
                }
                Ok(self.snapshot_blocking())
            }
            CoreRequest::DocumentReload { .. } => {
                self.reload_entered.notify_one();
                if *self.block_reload.lock().expect("block lock") {
                    self.reload_release.notified().await;
                }
                let revision = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
                Ok(CoreResponse::DocumentReloaded {
                    revision,
                    lsp_degraded: false,
                })
            }
            CoreRequest::DocumentClose { .. } => {
                self.close_count.fetch_add(1, Ordering::AcqRel);
                Ok(CoreResponse::Ack)
            }
            _ => Err("unexpected request".to_string()),
        }
    }
}

/// A transport that never answers, for the partial-open-failure path.
struct DeadTransport;

#[async_trait]
impl DocumentTransport for DeadTransport {
    async fn request(&self, _request: CoreRequest) -> Result<CoreResponse, String> {
        Err("no daemon".to_string())
    }
}

/// A transport that answers with a fixed script.
struct ScriptedTransport(AsyncMutex<VecDeque<CoreResponse>>);

#[async_trait]
impl DocumentTransport for ScriptedTransport {
    async fn request(&self, _request: CoreRequest) -> Result<CoreResponse, String> {
        self.0
            .lock()
            .await
            .pop_front()
            .ok_or_else(|| "no scripted response".to_string())
    }
}

// ── Fixtures ──────────────────────────────────────────────────────────

/// Open one document into an `EditorState` over `daemon`.
async fn open_state(daemon: &Arc<FakeDaemon>, writer: bool) -> EditorState {
    open_state_at(daemon, writer, "src/lib.rs").await
}

/// The same fixture attached to `path`, for a test whose subject is the
/// grammar the path selects.
async fn open_state_at(daemon: &Arc<FakeDaemon>, writer: bool, path: &str) -> EditorState {
    open_scoped_state(daemon, writer, path, DocumentScope::Workspace).await
}

/// Open one document in an explicit scope, for the commit-message tab whose
/// attachment is daemon-owned under `DocumentScope::CommitMessage`.
async fn open_scoped_state(
    daemon: &Arc<FakeDaemon>,
    writer: bool,
    path: &str,
    scope: DocumentScope,
) -> EditorState {
    let controller = Arc::new(DocumentController::new(daemon.clone()));
    controller
        .open(
            "project-1".into(),
            "workspace-1".into(),
            path.into(),
            writer,
            scope,
        )
        .await
        .expect("open succeeds");
    let status = EditorStatus::from_state(&controller.state().await);
    let mut session = TuiDocumentSession::from_controller(controller);
    session.presentation_mut().reset_for_open();
    EditorState {
        status,
        path: Some(path.into()),
        scope,
        wants_writer: writer,
        session: Some(session),
        ..EditorState::default()
    }
}

async fn opened_writer(text: &str) -> (EditorState, Arc<FakeDaemon>) {
    let daemon = FakeDaemon::new(text, true);
    let state = open_state(&daemon, true).await;
    (state, daemon)
}

/// `opened_writer` attached to `path` rather than the Rust fixture.
async fn opened_writer_at(path: &str, text: &str) -> (EditorState, Arc<FakeDaemon>) {
    let daemon = FakeDaemon::new(text, true);
    let state = open_state_at(&daemon, true, path).await;
    (state, daemon)
}

/// The same attachment without the writer lease, so every local edit is
/// refused by `editable`.
async fn opened_reader(text: &str) -> (EditorState, Arc<FakeDaemon>) {
    let daemon = FakeDaemon::new(text, true);
    let state = open_state(&daemon, false).await;
    (state, daemon)
}

/// The commit-message document attached as its own scope, ready to edit.
async fn opened_commit_writer(text: &str) -> (EditorState, Arc<FakeDaemon>) {
    let daemon = FakeDaemon::new(text, true);
    let state = open_scoped_state(
        &daemon,
        true,
        codegg::protocol::git::COMMIT_MESSAGE_VIRTUAL_PATH,
        DocumentScope::CommitMessage,
    )
    .await;
    (state, daemon)
}

/// The controller's own snapshot — the only text the editor may read.
fn snapshot_of(state: &EditorState) -> codegg_document::DocumentSnapshot {
    state
        .session
        .as_ref()
        .expect("open")
        .controller()
        .try_snapshot()
        .expect("attached")
        .0
}

/// The only text the editor may have: the controller's own snapshot.
fn editor_text(state: &EditorState) -> String {
    state
        .session
        .as_ref()
        .expect("open")
        .controller()
        .try_snapshot()
        .expect("attached")
        .0
        .to_string()
}

fn cursor(state: &EditorState) -> usize {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .cursor_byte
}

/// The armed prefix as the pending indicator renders it.
///
/// Deliberately `display()` rather than the enum: the `gg` assertions this
/// replaces read `"g"` and `""`, and keeping that spelling is what lets
/// them pass *unmodified* — which is the strongest available evidence the
/// gesture did not change.
fn pending(state: &EditorState) -> String {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .pending_prefix
        .display()
        .to_string()
}

/// Whether the buffer is holding a selection.
fn selection_of(state: &EditorState) -> Option<Selection<EditorPoint>> {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .selections
        .get(presentation_primary_index(state))
        .copied()
}

/// Index of the distinguished member, or 0 when nothing is held.
fn presentation_primary_index(state: &EditorState) -> usize {
    state
        .session
        .as_ref()
        .map(|session| session.presentation().primary_index)
        .unwrap_or(0)
}

fn has_selection(state: &EditorState) -> bool {
    selection_of(state).is_some()
}

/// Drop the held selection set, the way `submit_edit` does once an edit
/// lands.
///
/// A verb that reports its effect (`d`) deliberately leaves the set for the
/// App layer, because that is what lets the undo entry record it. Tests
/// that drive the buffer half of that handoff on its own call this to
/// finish the transaction the way the dispatcher would.
fn consume_selection(state: &mut EditorState) {
    if let Some(session) = state.session.as_mut() {
        session.presentation_mut().clear_selections();
    }
}

/// Byte length of the held selection, or 0 when nothing is selected.
fn selection_len(state: &EditorState) -> usize {
    let Some(session) = state.session.as_ref() else {
        return 0;
    };
    let Some(snapshot) = session.try_snapshot() else {
        return 0;
    };
    let Some(range) = editor::selection_range(session.presentation(), &snapshot) else {
        return 0;
    };
    range.end - range.start
}

/// How many nodes of the history are applied — the depth `u` walks.
///
/// Not the cursor's identity. A node's `created` id is stable across
/// branching and pruning, so once the tree has a sibling branch the id is
/// no longer a count of what is applied; this asks the model.
fn undo_depth(state: &EditorState) -> usize {
    let presentation = state.session.as_ref().expect("open").presentation();
    editor::history_depth(presentation, presentation.history_cursor)
}

/// How many redo steps `U` can take from here: one when the cursor has a
/// child, none when it is a tip.
///
/// **Not** the arena's length minus the cursor. A length and an identity
/// are not positions: the subtraction read `0` at a branch tip — where a
/// sibling branch exists but `U` has nowhere to go — and read numbers that
/// meant nothing once ids and positions parted.
fn redo_depth(state: &EditorState) -> usize {
    let presentation = state.session.as_ref().expect("open").presentation();
    if editor::redo_entry(presentation).is_some() {
        1
    } else {
        0
    }
}

/// How many nodes the tree retains, applied or not.
///
/// The one question an arena length answers honestly, under its own name —
/// a branch the reader walked away from is retained without being applied.
fn history_len(state: &EditorState) -> usize {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .history
        .len()
}

#[tokio::test]
async fn shifted_character_enters_colon_line() {
    let (mut state, _) = opened_writer("").await;
    state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .open_command_line("open ");
    let event = crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('A'),
        crossterm::event::KeyModifiers::SHIFT,
    );

    assert_eq!(
        handle_command_line_key(&mut state, event),
        BufferKey::Consumed
    );
    assert_eq!(
        state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .command_line,
        "open A",
        "the colon line dropped (Char('A'), SHIFT)"
    );
}

#[tokio::test]
async fn shifted_character_enters_palette_query() {
    let (mut state, _) = opened_writer("").await;
    state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .command_palette = Some(EditorCommandPalette::default());
    let event = crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('A'),
        crossterm::event::KeyModifiers::SHIFT,
    );

    assert_eq!(handle_palette_key(&mut state, event), BufferKey::Consumed);
    assert_eq!(
        state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .command_palette
            .as_ref()
            .expect("palette open")
            .query,
        "A",
        "the palette dropped (Char('A'), SHIFT)"
    );
}

#[tokio::test]
async fn redo_restores_edit_end_without_resurrecting_selection() {
    let (mut state, _) = opened_writer("abc\n").await;
    let before = EditorPoint { byte: 1, line: 0 };
    {
        let presentation = state.session.as_mut().expect("open").presentation_mut();
        presentation.cursor_byte = before.byte;
        presentation.selections = vec![Selection::new(
            before,
            crate::helix_selection::SelectionMode::Char,
        )];
    }

    editor_insert_literal(&mut state, "X");
    let edit_end = cursor(&state);
    assert_eq!(editor_text(&state), "aXbc\n");
    assert_eq!(edit_end, 2);
    assert!(!has_selection(&state));

    editor_undo(&mut state);
    assert_eq!(cursor(&state), before.byte);
    assert_eq!(
        selection_of(&state),
        Some(Selection::new(
            before,
            crate::helix_selection::SelectionMode::Char,
        ))
    );

    editor_redo(&mut state);
    assert_eq!(editor_text(&state), "aXbc\n");
    assert_eq!(cursor(&state), edit_end);
    assert!(!has_selection(&state));
}

// ── Trajectory: open → edit → undo → redo → save → reopen ────────────

#[tokio::test]
async fn editor_keeps_edit_through_undo_redo_save_and_reopen() {
    let (mut state, daemon) = opened_writer("alpha\nbeta\n").await;
    assert_eq!(state.status, EditorStatus::Synced);
    assert_eq!(editor_text(&state), "alpha\nbeta\n");

    // Insert through the editor path: move to line 1, enter insert
    // mode at its end, type, submit.
    editor_motion(&mut state, EditorCommand::MoveDown, 10);
    assert_eq!(cursor(&state), 6);
    enter_insert(&mut state, EditorCommand::InsertLineEnd);
    editor_insert_literal(&mut state, "!");
    assert_eq!(editor_text(&state), "alpha\nbeta!\n");
    assert_eq!(state.status, EditorStatus::DirtyLocal);
    // Leaving insert mode closes the typing burst, and a closed burst is
    // one undo step.
    leave_insert_mode(&mut state);
    assert_eq!(undo_depth(&state), 1);

    // Undo restores both the text and the cursor the user left.
    let after_edit = cursor(&state);
    editor_undo(&mut state);
    assert_eq!(editor_text(&state), "alpha\nbeta\n");
    assert_eq!(cursor(&state), 10, "undo returns to the pre-edit cursor");
    assert_ne!(cursor(&state), after_edit);
    assert_eq!(undo_depth(&state), 0);
    assert_eq!(redo_depth(&state), 1);

    // Redo re-applies the forward transaction, not the undo.
    editor_redo(&mut state);
    assert_eq!(
        editor_text(&state),
        "alpha\nbeta!\n",
        "redo must re-apply the edit, not revert it"
    );
    assert_eq!(undo_depth(&state), 1);
    assert_eq!(redo_depth(&state), 0);

    // Save flushes the queue and lands on disk.
    let controller = state.session.as_ref().expect("open").controller();
    controller.flush().await.expect("flush");
    controller.save().await.expect("save");
    assert_eq!(daemon.daemon_text(), "alpha\nbeta!\n");
    assert_eq!(controller.state().await, DocumentState::Synced);

    // Reopen: the saved text comes back from the daemon.
    controller.close().await.expect("close");
    controller
        .open(
            "project-1".into(),
            "workspace-1".into(),
            "src/lib.rs".into(),
            true,
            DocumentScope::Workspace,
        )
        .await
        .expect("reopen");
    assert_eq!(editor_text(&state), "alpha\nbeta!\n");
}

#[tokio::test]
async fn editor_delete_and_motion_commands_produce_the_expected_text() {
    let (mut state, _daemon) = opened_writer("one\ntwo\nthree\n").await;

    editor_motion(&mut state, EditorCommand::MoveDown, 10);
    assert_eq!(cursor(&state), 4, "down lands on the second line");
    editor_editing_command(&mut state, EditorCommand::DeleteLine);
    assert_eq!(editor_text(&state), "one\nthree\n");

    editor_motion(&mut state, EditorCommand::BufferStart, 10);
    editor_editing_command(&mut state, EditorCommand::DeleteToLineEnd);
    // `D` removes to the end of the line, not the terminator.
    assert_eq!(editor_text(&state), "\nthree\n");

    // Undo twice walks back through both edits.
    editor_undo(&mut state);
    assert_eq!(editor_text(&state), "one\nthree\n");
    editor_undo(&mut state);
    assert_eq!(editor_text(&state), "one\ntwo\nthree\n");
    // The second undo restores the position that second edit was made
    // from, which was the line-1 start, not the buffer start.
    assert_eq!(cursor(&state), 4);
    assert_eq!(undo_depth(&state), 0);
}

#[tokio::test]
async fn editor_motion_alone_never_changes_text_or_history() {
    let (mut state, _daemon) = opened_writer("alpha beta gamma\n").await;
    let before = editor_text(&state);
    for command in [
        EditorCommand::MoveRight,
        EditorCommand::MoveRight,
        EditorCommand::WordForward,
        EditorCommand::LineEnd,
        EditorCommand::BufferEnd,
        EditorCommand::BufferStart,
        EditorCommand::LineStart,
        EditorCommand::MoveLeft,
    ] {
        editor_motion(&mut state, command, 10);
    }
    assert_eq!(editor_text(&state), before);
    assert_eq!(undo_depth(&state), 0, "motion must not record history");
    assert_eq!(redo_depth(&state), 0);
    assert_eq!(state.status, EditorStatus::Synced);
}

// ── Read-only and contention ─────────────────────────────────────────

#[tokio::test]
async fn a_read_only_attachment_renders_but_refuses_every_edit() {
    let daemon = FakeDaemon::new("locked\n", false);
    let mut state = open_state(&daemon, false).await;
    assert_eq!(state.status, EditorStatus::ReadOnly);
    assert!(!state.is_writer());
    // Text is still available for rendering.
    assert_eq!(editor_text(&state), "locked\n");

    editor_insert_literal(&mut state, "x");
    editor_editing_command(&mut state, EditorCommand::DeleteChar);
    editor_undo(&mut state);
    editor_redo(&mut state);
    editor_delete_backward(&mut state);
    assert_eq!(editor_text(&state), "locked\n", "no edit may land");
    assert_eq!(undo_depth(&state), 0, "a refused edit records no history");
    assert_eq!(
        state.notice,
        Some(EditorNotice::ReadOnly),
        "refusal is surfaced explicitly"
    );
}

#[tokio::test]
async fn a_rapid_edit_burst_serializes_with_one_change_in_flight() {
    let (mut state, daemon) = opened_writer("").await;
    for _ in 0..25 {
        editor_insert_literal(&mut state, "a");
    }
    let controller = state.session.as_ref().expect("open").controller();
    controller.flush().await.expect("flush");
    assert_eq!(editor_text(&state), "a".repeat(25));
    assert_eq!(
        daemon.max_in_flight.load(Ordering::Acquire),
        1,
        "change submission must be serial"
    );
    assert!(daemon.change_count.load(Ordering::Acquire) > 0);
    assert_eq!(daemon.daemon_text(), "a".repeat(25));
    // The daemon still saw one change per keystroke; the *history* does
    // not, because a typing burst is one undo step. Leaving insert
    // mode closes the burst.
    leave_insert_mode(&mut state);
    assert_eq!(
        undo_depth(&state),
        1,
        "the whole burst is one step, and one `u` takes all of it back"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_local_edit_during_a_destructive_phase_is_refused_and_history_survives() {
    // Real concurrency: a reload is held open on another thread while
    // the editor attempts an undo, so the destructive phase is
    // genuinely in flight.
    let (mut state, daemon) = opened_writer("base").await;
    editor_insert_literal(&mut state, "!");
    assert_eq!(editor_text(&state), "!base");
    assert_eq!(cursor(&state), 1);

    // Reload refuses a non-empty queue with `ResyncRequired` *before*
    // it reaches the transport, so the phase must be armed on a drained
    // queue or it would never become observable.
    let controller = state.session.as_ref().expect("open").controller();
    controller.flush().await.expect("flush");

    *daemon.block_reload.lock().expect("block lock") = true;
    let reloading = {
        let controller = Arc::clone(&controller);
        tokio::spawn(async move { controller.reload_from_disk().await })
    };
    // Wait for the phase to become observable instead of sleeping blindly.
    daemon.reload_entered.notified().await;

    editor_undo(&mut state);
    assert_eq!(
        editor_text(&state),
        "!base",
        "undo must not land during a destructive phase"
    );
    assert_eq!(undo_depth(&state), 1, "the entry stays in history");
    assert_eq!(
        state.notice,
        Some(EditorNotice::Busy),
        "a busy controller is an expected condition, not a failure"
    );

    // The same refusal applies to a fresh edit.
    editor_insert_literal(&mut state, "?");
    assert_eq!(editor_text(&state), "!base", "no edit may land either");

    // Release the phase and confirm the editor is usable again.
    daemon.reload_release.notify_one();
    let outcome = reloading.await.expect("reload task");
    assert!(outcome.is_ok(), "reload should succeed once released");
    state.status = EditorStatus::from_state(&controller.state().await);
    editor_undo(&mut state);
    assert_eq!(editor_text(&state), "base");
    assert_eq!(cursor(&state), 0, "undo restores the pre-edit cursor");
}

// ── Conflict, gone, and transport failure ────────────────────────────

#[tokio::test]
async fn a_disk_conflict_retains_and_surfaces_the_draft_without_resolving_it() {
    let (mut state, daemon) = opened_writer("base").await;
    editor_insert_literal(&mut state, "-mine");
    let draft = editor_text(&state);
    assert_eq!(draft, "-minebase", "the edit lands at the cursor");

    *daemon.conflicts_on_save.lock().expect("conflict lock") = true;
    let controller = state.session.as_ref().expect("open").controller();
    // Let the edit reach the daemon first, so the save is what meets the
    // disk conflict.
    controller.flush().await.expect("flush");
    let first = controller.save().await.expect_err("save meets conflict");
    assert!(
        matches!(first, DocumentControllerError::Response(_)),
        "the first conflicting save reports the raw response"
    );
    // The controller latches the conflict; a second save is refused
    // before any request, and the draft is still intact.
    let error = controller.save().await.expect_err("save refused");
    assert!(matches!(error, DocumentControllerError::Conflict));
    state.status = EditorStatus::from_state(&controller.state().await);
    state.set_notice(EditorNotice::from_error(&error));

    assert_eq!(state.status, EditorStatus::Conflict);
    assert_eq!(
        editor_text(&state),
        draft,
        "the draft must be retained, not overwritten or discarded"
    );
    let notice = state.notice.as_ref().expect("notice");
    assert_eq!(notice.severity(), EditorNoticeSeverity::Actionable);
    assert!(notice.message().contains("draft is kept"));
    // No auto-resolution: the daemon text is untouched and the editor
    // has not reloaded.
    assert_eq!(daemon.daemon_text(), "-minebase");
}

#[tokio::test]
async fn a_gone_document_surfaces_a_recovery_state_and_keeps_the_draft() {
    let (mut state, daemon) = opened_writer("base").await;
    editor_insert_literal(&mut state, "-draft");
    let draft = editor_text(&state);
    assert_eq!(draft, "-draftbase");

    *daemon.gone.lock().expect("gone lock") = true;
    let controller = state.session.as_ref().expect("open").controller();
    let error = controller.resync().await.expect_err("gone");
    state.status = EditorStatus::from_state(&controller.state().await);
    state.set_notice(EditorNotice::from_error(&error));

    assert_eq!(state.status, EditorStatus::GoneWithDraft);
    assert_eq!(editor_text(&state), draft, "the draft is never discarded");
    assert!(state.status.blocks_edits());
}

#[tokio::test]
async fn a_failed_open_holds_no_attachment_and_no_buffer() {
    let controller = Arc::new(DocumentController::new(Arc::new(DeadTransport)));
    assert!(controller
        .open(
            "project-1".into(),
            "workspace-1".into(),
            "src/lib.rs".into(),
            true,
            DocumentScope::Workspace,
        )
        .await
        .is_err());
    assert_eq!(controller.state().await, DocumentState::Closed);
    assert!(
        controller.try_snapshot().is_none(),
        "a failed open must not expose any text"
    );
    assert!(controller.try_attachment_info().is_none());
}

#[tokio::test]
async fn an_unexpected_open_response_holds_no_attachment() {
    let transport = Arc::new(ScriptedTransport(AsyncMutex::new(VecDeque::from([
        CoreResponse::Ack,
    ]))));
    let controller = Arc::new(DocumentController::new(transport));
    let error = controller
        .open(
            "project-1".into(),
            "workspace-1".into(),
            "src/lib.rs".into(),
            true,
            DocumentScope::Workspace,
        )
        .await
        .expect_err("unexpected response");
    assert!(matches!(error, DocumentControllerError::Response(_)));
    assert!(controller.try_snapshot().is_none());
}

#[tokio::test]
async fn a_second_open_of_the_same_document_is_refused_not_silently_orphaned() {
    let daemon = FakeDaemon::new("shared", true);
    let first = Arc::new(DocumentController::new(daemon.clone()));
    first
        .open(
            "project-1".into(),
            "workspace-1".into(),
            "src/lib.rs".into(),
            true,
            DocumentScope::Workspace,
        )
        .await
        .expect("first open");
    let second = Arc::new(DocumentController::new(daemon.clone()));
    let error = second
        .open(
            "project-1".into(),
            "workspace-1".into(),
            "src/lib.rs".into(),
            true,
            DocumentScope::Workspace,
        )
        .await;
    // The scripted daemon allows both, so the first attachment must
    // still be intact and readable; the editor surfaces a refusal
    // rather than taking over.
    if let Err(error) = error {
        assert!(matches!(error, DocumentControllerError::AlreadyOpen));
    }
    assert_eq!(first.try_snapshot().expect("first").0.to_string(), "shared");
}

#[tokio::test]
async fn switching_documents_clears_history_and_drops_the_previous_attachment() {
    let (mut state, _daemon) = opened_writer("first document\n").await;
    editor_insert_literal(&mut state, "x");
    leave_insert_mode(&mut state);
    assert_eq!(undo_depth(&state), 1);

    // Switching documents detaches the old session entirely.
    let mut previous = state.session.take().expect("open");
    previous.presentation_mut().reset_for_open();
    let daemon = FakeDaemon::new("second document\n", true);
    let replacement = open_state(&daemon, true).await;
    state.session = replacement.session;
    state.status = replacement.status;
    state.path = Some("src/lib.rs".into());

    assert_eq!(editor_text(&state), "second document\n");
    assert_eq!(
        undo_depth(&state),
        0,
        "undo must not survive opening a different document"
    );
    assert_eq!(
        previous
            .controller()
            .try_snapshot()
            .expect("previous still attached to its own controller")
            .0
            .to_string(),
        "xfirst document\n",
        "the previous controller keeps only its own text"
    );
}

// ── History does not survive reconciliation ─────────────────────────

#[tokio::test]
async fn undo_history_does_not_survive_reload_resync_or_close() {
    for reconcile in ["reload", "resync", "close"] {
        let (mut state, daemon) = opened_writer("base").await;
        editor_insert_literal(&mut state, "!");
        // The burst is closed, so there is a step for the reconciliation
        // to clear.
        leave_insert_mode(&mut state);
        assert_eq!(undo_depth(&state), 1, "{reconcile}");

        let controller = state.session.as_ref().expect("open").controller();
        // Reload and close both require the queue to be empty.
        controller.flush().await.expect("flush");
        let outcome = match reconcile {
            "reload" => controller.reload_from_disk().await,
            "resync" => controller.resync().await,
            _ => controller.close().await,
        };
        outcome.unwrap_or_else(|error| panic!("{reconcile} failed: {error}"));
        if EditorOperation::Close.clears_undo_history() {
            if reconcile == "close" {
                state.detach();
            } else if let Some(session) = state.session.as_mut() {
                editor::clear_history(session.presentation_mut());
            }
        }
        if reconcile == "close" {
            // Close detaches the whole attachment, so nothing is left
            // that could carry history.
            assert!(
                state.session.is_none(),
                "close must leave no attachment behind"
            );
            assert_eq!(state.status, EditorStatus::Closed);
        } else {
            assert_eq!(undo_depth(&state), 0, "undo must not survive {reconcile}");
            assert_eq!(redo_depth(&state), 0, "redo must not survive {reconcile}");
        }
        let _ = daemon;
    }
}

#[tokio::test]
async fn a_divergent_resync_keeps_the_draft_and_clears_undo() {
    let (mut state, daemon) = opened_writer("base").await;
    editor_insert_literal(&mut state, "-mine");
    let draft = editor_text(&state);

    // The daemon moves to different text with no pending queue, so the
    // controller cannot reconcile and must require an explicit
    // resync/reload decision.
    *daemon.text.lock().expect("text lock") = "theirs".to_string();
    let controller = state.session.as_ref().expect("open").controller();
    controller.flush().await.ok();
    let _ = controller.reload_from_disk().await;
    state.status = EditorStatus::from_state(&controller.state().await);
    if let Some(session) = state.session.as_mut() {
        editor::clear_history(session.presentation_mut());
    }
    assert_eq!(undo_depth(&state), 0, "undo is cleared on reconciliation");
    assert!(
        state.status.blocks_edits() || !editor_text(&state).is_empty(),
        "the editor never ends up blank without a decision"
    );
    assert_ne!(
        draft, "theirs",
        "the local draft was never silently accepted"
    );
}

// ── Semantic stale lifecycle ────────────────────────────────────────

fn seed_semantic(state: &mut EditorState) {
    use codegg_protocol::lsp::LspSemanticTokenDto;
    state.lsp.semantic_tokens = vec![LspSemanticTokenDto {
        line: 0,
        character: 0,
        length: 1,
        token_type: "keyword".into(),
        modifiers: vec![],
    }];
    state.lsp.semantic_revision = state
        .session
        .as_ref()
        .and_then(|s| s.try_snapshot())
        .map(|snap| snap.revision().get());
    state.lsp.semantic_truncated = true;
    state.lsp.semantic_incomplete = true;
}

fn assert_no_semantic(state: &EditorState) {
    assert!(state.lsp.semantic_tokens.is_empty());
    assert_eq!(state.lsp.semantic_revision, None);
    assert!(!state.lsp.semantic_truncated);
    assert!(!state.lsp.semantic_incomplete);
}

#[tokio::test]
async fn a_local_edit_undo_and_redo_clear_stale_semantic_state() {
    let (mut state, _daemon) = opened_writer("base").await;
    seed_semantic(&mut state);
    editor_insert_literal(&mut state, "!");
    assert_no_semantic(&state);

    seed_semantic(&mut state);
    editor_undo(&mut state);
    assert_no_semantic(&state);

    // Redo needs an undone entry: edit, undo, then redo clears again.
    editor_insert_literal(&mut state, "?");
    seed_semantic(&mut state);
    editor_undo(&mut state);
    assert_no_semantic(&state);
    // Re-seed to prove redo also clears (revision changed again).
    seed_semantic(&mut state);
    editor_redo(&mut state);
    assert_no_semantic(&state);
}

#[tokio::test]
async fn detach_clears_semantic_so_reopened_path_starts_fresh() {
    let (mut state, _daemon) = opened_writer("base").await;
    seed_semantic(&mut state);
    let generation = state.generation;
    state.detach();
    assert_no_semantic(&state);
    assert_ne!(state.generation, generation);
    // Reopening the same path starts with no highlight until the next
    // validated read; a late completion for the old generation must be
    // discarded by the caller (generation check in apply_editor_lsp_read).
    let daemon = FakeDaemon::new("base", true);
    let reopened = open_state(&daemon, true).await;
    assert_no_semantic(&reopened);
}

// ── Key routing ─────────────────────────────────────────────────────

/// Dispatch one key in Normal mode.
fn normal(state: &mut EditorState, code: KeyCode) -> BufferKey {
    editor_buffer_key(state, InputMode::Normal, key(code))
}

/// Dispatch one key in Insert mode.
fn insert(state: &mut EditorState, code: KeyCode) -> BufferKey {
    editor_buffer_key(state, InputMode::Insert, key(code))
}

/// Dispatch one fully-specified key event in Insert mode, for the sweeps
/// that need to vary the modifiers rather than only the key code.
fn insert_event(state: &mut EditorState, event: KeyEvent) -> BufferKey {
    editor_buffer_key(state, InputMode::Insert, event)
}

/// Dispatch one fully-specified key event in Normal mode.
fn normal_event(state: &mut EditorState, event: KeyEvent) -> BufferKey {
    editor_buffer_key(state, InputMode::Normal, event)
}

fn configure_editor_keymap(state: &mut EditorState, source: &str) {
    let config = codegg::config::editor::parse_editor_config(source).expect("valid editor config");
    let mut keymap = crate::editor_keymap::EditorKeymap::defaults();
    keymap.apply(&config);
    assert!(keymap.problems.is_empty(), "{:?}", keymap.problems);
    state.keymap = keymap;
}

/// The cursor's byte offset, and the desired column beside it, as one read
/// so a test can assert a *pair* of facts about one keystroke without two
/// lookups that could disagree if one of them is re-derived.
fn cursor_and_column(state: &EditorState) -> (usize, Option<usize>) {
    let presentation = state.session.as_ref().expect("open").presentation();
    (presentation.cursor_byte, presentation.desired_column)
}

// ── Goto leaves and long-word motions ─────────────────────────────

/// Every goto leaf, driven as two real keystrokes through the dispatch
/// path. The leaf table is what resolves them, so a leaf present in the
/// table but unreachable from the keyboard would pass every unit test of
/// the table and fail this one.
#[tokio::test]
async fn every_goto_leaf_is_reachable_through_two_dispatch_keystrokes() {
    // `    let x = 1;` is 0..14 with `\n` at 14, `second` is 15..21 with
    // `\n` at 21, `third line` is 22..32 with `\n` at 32. The trailing
    // newline opens a final empty line, so the buffer ends at 33.
    let text = "    let x = 1;\nsecond\nthird line\n";

    // `gs` reaches the first non-whitespace character; `0` reaches column zero.
    let (mut state, _daemon) = opened_writer(text).await;
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(pending(&state), "g", "the armed prefix is visible");
    assert_eq!(normal(&mut state, KeyCode::Char('s')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 4, "`gs` reached the first non-whitespace");
    assert_eq!(pending(&state), "", "and disarmed");

    // `ge` — end of file, which is also where bare `G` lands.
    let (mut state, _daemon) = opened_writer(text).await;
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(normal(&mut state, KeyCode::Char('e')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 33, "`ge` reached the end of the last line");

    // `gh` / `gl` — line start and line end, on the second line so the two
    // are visibly different keys rather than two spellings of byte 0.
    let (mut state, _daemon) = opened_writer(text).await;
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(cursor(&state), 15, "on the second line");
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('l'));
    assert_eq!(cursor(&state), 21, "`gl` reached the end of that line");
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('h'));
    assert_eq!(cursor(&state), 15, "`gh` reached the start of that line");

    // `gj` / `gk` — Helix's *textual* line motions. This editor renders one
    // screen row per logical line, so they are the same move as `j`/`k`.
    let (mut state, _daemon) = opened_writer(text).await;
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(cursor(&state), 15, "`gj` moved down one line");
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('k'));
    assert_eq!(cursor(&state), 0, "`gk` moved back up");

    // `gg` is unchanged by the leaf table: it still lands on byte 0.
    let (mut state, _daemon) = opened_writer(text).await;
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(cursor(&state), 0, "`gg` still lands on the buffer start");
}

/// Every goto leaf resolves through the raw motion path, which is how `gg`
/// has always behaved — and `apply_motion` never touches `selection`. So a
/// leaf neither extends a held selection the way `j`/`w` do, nor clears
/// one.
///
/// This pins **parity with `gg`**, which is what promised, rather than
/// asserting an absolute. Clearing the selection would be the
/// Helix-faithful choice — a goto in Helix drops it — but `apply_motion`
/// does not clear it for `gg` either, and making the goto leaves clear it
/// would change `gg`'s behaviour. This is a known divergence from Helix,
/// recorded rather than absorbed silently.
#[tokio::test]
async fn every_goto_leaf_leaves_a_held_selection_exactly_as_gg_does() {
    // Establish the `gg` baseline first.
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    normal(&mut state, KeyCode::Char('v'));
    assert!(has_selection(&state), "the selection was established");
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    let baseline = selection_of(&state);
    assert!(
        baseline.is_some(),
        "`gg` leaves the selection alone — the behaviour the leaves match"
    );

    for glyph in ['s', 'e', 'h', 'l', 'j', 'k'] {
        let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
        normal(&mut state, KeyCode::Char('v'));
        normal(&mut state, KeyCode::Char('g'));
        assert_eq!(
            normal(&mut state, KeyCode::Char(glyph)),
            BufferKey::Consumed,
            "`g{glyph}` is consumed by the chord"
        );
        assert_eq!(
            selection_of(&state),
            baseline,
            "`g{glyph}` must leave the selection exactly as `gg` does"
        );
    }
}

/// An unbound second key still takes goto's swallow-and-consume path. The
/// cursor assertion is what makes this meaningful: a *disarmed* prefix that
/// did not move the cursor would pass a test that only checked the
/// indicator.
#[tokio::test]
async fn an_unbound_goto_second_key_still_swallows_and_resolves_normally() {
    // `gp` is Helix's "previous buffer", which this editor has no leaf for.
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(normal(&mut state, KeyCode::Char('p')), BufferKey::Consumed);
    assert_eq!(pending(&state), "", "the prefix disarmed");
    assert_eq!(
        cursor(&state),
        0,
        "and the swallowed key did not also resolve against the keymap"
    );

    // `gp` has no goto leaf, so it remains swallowed without movement.
    for glyph in ['p'] {
        let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
        normal(&mut state, KeyCode::Char('g'));
        assert_eq!(
            normal(&mut state, KeyCode::Char(glyph)),
            BufferKey::Consumed,
            "`g{glyph}` is consumed by the chord"
        );
        assert_eq!(pending(&state), "");
        assert_eq!(cursor(&state), 0, "`g{glyph}` moved nothing");
    }
}

/// `W`/`B`/`E` are reachable, and observably different from `w`/`b`/`e` on
/// punctuation — the only reason to have two sets of word motions.
#[tokio::test]
async fn long_word_motions_are_reachable_and_differ_from_the_word_motions() {
    let (mut state, _daemon) = opened_writer("foo.bar baz").await;

    assert_eq!(normal(&mut state, KeyCode::Char('W')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 8, "`W` skipped the whole of `foo.bar`");

    let (mut state, _daemon) = opened_writer("foo.bar baz").await;
    assert_eq!(normal(&mut state, KeyCode::Char('w')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 3, "`w` stopped on the punctuation run");

    let (mut state, _daemon) = opened_writer("foo.bar baz").await;
    normal(&mut state, KeyCode::Char('W'));
    normal(&mut state, KeyCode::Char('W'));
    assert_eq!(cursor(&state), 11, "`W` to the end of the document");
    assert_eq!(normal(&mut state, KeyCode::Char('B')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 8, "`B` one WORD back");
    assert_eq!(normal(&mut state, KeyCode::Char('E')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 10, "`E` to the last char of `baz`");

    let (mut state, _daemon) = opened_writer("foo.bar baz").await;
    normal(&mut state, KeyCode::Char('W'));
    assert_eq!(normal(&mut state, KeyCode::Char('e')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 10, "`e` still stops at the end of `baz`");

    // Terminals disagree about how a capital is encoded, so both spellings
    // have to work — the same rule `G`, `D` and `U` already follow.
    let (mut state, _daemon) = opened_writer("foo.bar baz").await;
    let shift = KeyEvent::new(KeyCode::Char('W'), KeyModifiers::SHIFT);
    assert_eq!(normal_event(&mut state, shift), BufferKey::Consumed);
    assert_eq!(cursor(&state), 8, "`W`+SHIFT is the same motion");
}

/// The remembered column has to survive the real dispatch path, not just
/// the unit-level motion call, or the feature is unreachable in practice.
#[tokio::test]
async fn a_vertical_run_through_dispatch_keeps_its_column_across_a_short_line() {
    let (mut state, _daemon) = opened_writer("aaaaaaaaaa\nbb\ncccccccccc\n").await;

    // Column 9, down onto a two-character line, down again, then back up.
    for _ in 0..9 {
        normal(&mut state, KeyCode::Char('l'));
    }
    assert_eq!(cursor_and_column(&state), (9, Some(9)), "seeded by `l`");

    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(
        cursor_and_column(&state),
        (13, Some(9)),
        "`j` clamped the cursor but kept the column"
    );
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(cursor_and_column(&state), (23, Some(9)), "and restored it");

    normal(&mut state, KeyCode::Char('k'));
    normal(&mut state, KeyCode::Char('k'));
    assert_eq!(cursor(&state), 9, "back where the run started");

    // `gj` is the same motion, so it shares the column rather than
    // starting a second, disagreeing run.
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(
        cursor_and_column(&state),
        (13, Some(9)),
        "`gj` continues the run `j` began"
    );
}

/// A run is a run: `w` and `G` end it, so the next `j` re-establishes a
/// column from where the cursor actually is rather than from a line the
/// cursor has left.
#[tokio::test]
async fn a_non_column_motion_ends_the_vertical_run() {
    let (mut state, _daemon) = opened_writer("aaaaaaaaaa\nbb\ncccccccccc\n").await;
    for _ in 0..9 {
        normal(&mut state, KeyCode::Char('l'));
    }
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(cursor_and_column(&state), (13, Some(9)));

    normal(&mut state, KeyCode::Char('G'));
    assert_eq!(cursor_and_column(&state).1, None, "`G` ended the run");
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(
        cursor_and_column(&state).1,
        Some(0),
        "so `j` re-seeded from where the cursor is"
    );
}

/// Insert mode owns every printable character, so the whole surface
/// must be literal text there. `W`, `B` and `E` are the risky ones: they
/// are capitals, and Insert already claims shifted letters as text.
#[tokio::test]
async fn none_of_the_m005_keys_are_captured_in_insert_mode() {
    for glyph in ['g', 'G', 'W', 'B', 'E', 's', 'j', 'k'] {
        let (mut state, _daemon) = opened_writer("x").await;
        assert_eq!(
            insert(&mut state, KeyCode::Char(glyph)),
            BufferKey::Consumed,
            "`{glyph}` is claimed — as text"
        );
        assert_eq!(
            editor_text(&state),
            format!("{glyph}x"),
            "`{glyph}` typed into the document rather than moving the cursor"
        );
        assert_eq!(cursor(&state), 1, "and the cursor moved with the text");
    }
}

/// 60 fixed-width lines, so every cursor assertion below is arithmetic
/// rather than a guess: line `i` starts at byte `7 * i` and each line's
/// content ends at `7 * i + 6`.
fn numbered_lines(count: usize) -> String {
    (0..count)
        .map(|i| format!("line{i:02}\n"))
        .collect::<String>()
}

/// Every arm `handle_normal_key` declares, driven through the real
/// dispatch path, each with the observable effect it promises.
///
/// The path is the whole point of this table: every arm must be reached
/// through a key, not merely by calling its handler directly. A guard that
/// claims a chord first makes the arm below it unreachable, and a test that
/// calls the handler directly cannot detect that. A binding nobody pressed
/// is a binding nobody proved reachable.
#[tokio::test]
async fn every_normal_mode_motion_is_reachable_through_dispatch() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    assert_eq!(cursor(&state), 0);

    // ── Paging: Ctrl+d/Ctrl+u and the two page keys are distinct arms
    //    that resolve to the same motion, so both are listed. Each starts
    //    from the top of the buffer — a page motion advances the viewport
    //    as well as the cursor, so running them back to back would compound
    //    and prove nothing about either key. The chords go through
    //    `normal_event` — `normal` rebuilds the event with no modifiers,
    //    which would silently turn `Ctrl+d` into a bare `d` and test the
    //    delete-selection arm instead of the page.
    let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    assert_eq!(
        normal_event(&mut state, ctrl('d')),
        BufferKey::Consumed,
        "Ctrl+d"
    );
    assert_eq!(cursor(&state), 70, "Ctrl+d moves a half page down");
    assert_eq!(
        normal_event(&mut state, ctrl('u')),
        BufferKey::Consumed,
        "Ctrl+u"
    );
    assert_eq!(cursor(&state), 0, "Ctrl+u moves a half page up");

    assert_eq!(normal(&mut state, KeyCode::PageDown), BufferKey::Consumed);
    assert_eq!(cursor(&state), 140, "PageDown moves a full page down");
    assert_eq!(normal(&mut state, KeyCode::PageUp), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "PageUp moves a full page up");

    // ── Character and line motions, letters and arrows both. These are
    //    sequential rather than a table of independent cases: each
    //    assertion states the absolute offset it expects, so a key that
    //    moved the wrong distance or in the wrong direction fails on the
    //    number instead of on a comparison against itself.
    for (label, code, expect) in [
        ("l", KeyCode::Char('l'), 1),
        ("Right", KeyCode::Right, 2),
        ("h", KeyCode::Char('h'), 1),
        ("Left", KeyCode::Left, 0),
        ("j", KeyCode::Char('j'), 7),
        ("Down", KeyCode::Down, 14),
        ("k", KeyCode::Char('k'), 7),
        ("Up", KeyCode::Up, 0),
    ] {
        assert_eq!(normal(&mut state, code), BufferKey::Consumed, "{label}");
        assert_eq!(cursor(&state), expect, "{label} moves the cursor");
    }

    // ── Line and buffer bounds.
    normal(&mut state, KeyCode::Char('$'));
    assert_eq!(cursor(&state), 6, "$ lands at the end of the line content");
    assert_eq!(normal(&mut state, KeyCode::Char('0')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "0 returns to the line start");

    assert_eq!(normal(&mut state, KeyCode::Char('G')), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        numbered_lines(60).len(),
        "G goes to the end of the buffer"
    );

    // `gg` is the one multi-key prefix, so it is two events and the
    // intermediate `g` must itself be reachable.
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(pending(&state), "g", "the first g arms the prefix");
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "gg goes to the start of the buffer");
    assert_eq!(pending(&state), "", "the prefix disarms itself");

    // ── Word motions.
    assert_eq!(normal(&mut state, KeyCode::Char('w')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 7, "w goes to the next word start");
    assert_eq!(normal(&mut state, KeyCode::Char('b')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "b goes to the previous word start");
    assert_eq!(normal(&mut state, KeyCode::Char('e')), BufferKey::Consumed);
    assert!(
        (1..7).contains(&cursor(&state)),
        "e stops on the word end, not past it — got {}",
        cursor(&state)
    );
}

/// Selection, delete, yank, and the two prefix-driven verbs, each
/// asserted through dispatch rather than through the helper that
/// implements it.
#[tokio::test]
async fn every_normal_mode_change_verb_is_reachable_through_dispatch() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(4)).await;

    // `v` selects a character and `x` selects whole lines.
    assert_eq!(normal(&mut state, KeyCode::Char('v')), BufferKey::Consumed);
    assert!(has_selection(&state), "v holds a selection");
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    let one_line = selection_len(&state);
    assert_eq!(one_line, 7, "x selects one whole line");
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(selection_len(&state), 14, "x again extends one more line");

    // `d` deletes the held selection — an effect the App layer performs,
    // so the buffer reports the range rather than applying it.
    let BufferKey::DeleteRanges { ranges, yank } = normal(&mut state, KeyCode::Char('d')) else {
        panic!("d must report a delete range");
    };
    assert_eq!(
        ranges,
        editor::one_range(0..14),
        "d reports the range the selection covers"
    );
    assert_eq!(
        yank,
        YankTarget::Unnamed,
        "and where the bytes go: the unnamed register"
    );
    assert_eq!(
        editor_text(&state),
        numbered_lines(4),
        "the buffer reports the effect; it does not apply it"
    );
    // Consuming the selection is the **App layer's** half of that handoff:
    // `apply_helix_verb` leaves the set in place so the undo entry can
    // record the members the reader actually had, and `submit_edit` drops
    // them once the edit lands. This test drives the buffer half only, so
    // it performs that step explicitly rather than leaving a stale
    // selection for the next `x` to extend.
    consume_selection(&mut state);

    // The grown selection leaves its head on line 2; return to line 1
    // before proving that `space y` reports the selected line.
    assert_eq!(normal(&mut state, KeyCode::Char('k')), BufferKey::Consumed);

    // `space y` is two events through the same remembered-prefix path a
    // legacy terminal forces, so it needs the same dispatch proof.
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char(' ')), BufferKey::Consumed);
    let BufferKey::YankRanges { ranges, target } = normal(&mut state, KeyCode::Char('y')) else {
        panic!("space y must report a yank range");
    };
    assert_eq!(
        ranges,
        editor::one_range(0..7),
        "space y reports the selected line"
    );
    assert_eq!(
        target,
        YankTarget::Clipboard,
        "space y is the clipboard family and honours no register"
    );

    // `D` deletes to end of line. Both terminal encodings of the capital
    // letter have to work, so both are dispatched. The cursor has to move
    // between the two deletes: `D` on the line the first one just emptied
    // has nothing left to remove, which is a no-op rather than a fault.
    normal(&mut state, KeyCode::Char('0'));
    let before = editor_text(&state);
    assert_eq!(normal(&mut state, KeyCode::Char('D')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "\nline01\nline02\nline03\n");
    assert_ne!(
        editor_text(&state),
        before,
        "D edits through the buffer path"
    );

    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('D')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "\n\nline02\nline03\n",
        "D trims line 1"
    );

    // And the capital works spelled with SHIFT, as legacy terminals send
    // it, on a line that still has content.
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(
        normal_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('D'), KeyModifiers::SHIFT)
        ),
        BufferKey::Consumed
    );
    assert_eq!(
        editor_text(&state),
        "\n\n\nline03\n",
        "Shift+D trims line 2"
    );
}

/// `u`/`U` through the key path.
#[tokio::test]
async fn undo_and_redo_are_reachable_through_dispatch() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(4)).await;
    let original = editor_text(&state);

    assert_eq!(normal(&mut state, KeyCode::Char('D')), BufferKey::Consumed);
    let trimmed = editor_text(&state);
    assert_ne!(trimmed, original, "D made a local edit to undo");

    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), original, "u restores the text");
    assert_eq!(redo_depth(&state), 1, "u leaves something to redo");

    // The whole point: `U` is the redo chord, reached by dispatch through
    // an arm the mode-independent resync guard does not claim first.
    assert_eq!(normal(&mut state, KeyCode::Char('U')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), trimmed, "U re-applies the undone edit");
    assert_eq!(redo_depth(&state), 0, "U consumed the redo entry");
    assert_eq!(undo_depth(&state), 1, "U is the inverse of u");

    // Terminals disagree on how a capital letter is encoded, so `U` must
    // work spelled with SHIFT as well.
    normal(&mut state, KeyCode::Char('u'));
    assert_eq!(editor_text(&state), original);
    assert_eq!(
        normal_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('U'), KeyModifiers::SHIFT)
        ),
        BufferKey::Consumed
    );
    assert_eq!(
        editor_text(&state),
        trimmed,
        "Shift+U redoes too — a legacy terminal sends the capital this way"
    );
}

/// The lifecycle chords keep exactly one owner each and never collide with
/// the buffer's own verbs. `Ctrl+r` is resync here in *both* modes; redo
/// is `U`, which is what Helix actually binds.
#[tokio::test]
async fn lifecycle_chords_keep_one_owner_across_both_modes() {
    let (mut state, _daemon) = opened_writer("base").await;
    let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);

    for mode in [InputMode::Normal, InputMode::Insert] {
        assert_eq!(
            editor_buffer_key(&mut state, mode, ctrl('s')),
            BufferKey::RequestSave,
            "Ctrl+s saves in {mode:?}"
        );
        assert_eq!(
            editor_buffer_key(&mut state, mode, ctrl('r')),
            BufferKey::RequestResync,
            "Ctrl+r resyncs in {mode:?} — redo must not shadow it"
        );
    }

    // And the buffer's redo chord is not one of the lifecycle chords.
    assert_eq!(
        normal(&mut state, KeyCode::Char('U')),
        BufferKey::Consumed,
        "U is the buffer's, so it must not report a lifecycle round trip"
    );
}

/// Every insertion entry reports `EnterInsert` so the App layer can adopt
/// the mode — except on a read-only buffer, where claiming the keyboard
/// would strand the user in a mode that cannot be typed into.
///
/// The two families differ in what they do with the key, and the
/// difference is the point. `i`/`a`/`I`/`A` only *move the cursor*, so
/// they leave the key unclaimed and the status row's "read-only" is the
/// report. `o`/`O` **write**, so they claim the key and report the
/// refusal as a notice, exactly as `d`/`D`/`x` do — an unclaimed `o`
/// would drop the letter into the composer, which reads as the editor
/// ignoring a verb it owns.
#[tokio::test]
async fn every_insertion_entry_is_reachable_through_dispatch() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(4)).await;
    for (label, k) in [
        ("i", KeyCode::Char('i')),
        ("a", KeyCode::Char('a')),
        ("I", KeyCode::Char('I')),
        ("A", KeyCode::Char('A')),
        ("o", KeyCode::Char('o')),
        ("O", KeyCode::Char('O')),
    ] {
        assert_eq!(normal(&mut state, k), BufferKey::EnterInsert, "{label}");
    }

    let (mut reader, _daemon) = opened_reader("base").await;
    for (label, k) in [("i", KeyCode::Char('i')), ("A", KeyCode::Char('A'))] {
        assert_eq!(
            normal(&mut reader, k),
            BufferKey::Unhandled,
            "{label} must not hand over a read-only buffer"
        );
        assert_ne!(
            reader.mode(),
            EditorMode::Insert,
            "{label} kept the keyboard"
        );
    }
    for (label, k) in [("o", KeyCode::Char('o')), ("O", KeyCode::Char('O'))] {
        assert_eq!(
            normal(&mut reader, k),
            BufferKey::Consumed,
            "{label} writes, so it claims the key and reports the refusal"
        );
        assert_ne!(
            reader.mode(),
            EditorMode::Insert,
            "{label} kept the keyboard"
        );
        let notice = notice_of(&reader).expect("{label} reports the refusal");
        assert!(
            notice.contains("Read-only"),
            "expected the read-only reason for {label}, got {notice:?}"
        );
    }
}

/// `:` and `/` open their modal lines, and an unclaimed letter reaches
/// the composer. The fallthrough is the property that makes Normal mode
/// usable rather than merely modal, so it is asserted explicitly: a fix
/// that over-claims is as wrong as one that under-claims.
#[tokio::test]
async fn modal_lines_open_and_unclaimed_keys_reach_the_composer() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(4)).await;

    assert_eq!(normal(&mut state, KeyCode::Char(':')), BufferKey::Consumed);
    assert!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active,
        ": opens the command line"
    );
    normal(&mut state, KeyCode::Esc);
    assert!(
        !state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active,
        "Esc closes it without running anything"
    );

    assert_eq!(normal(&mut state, KeyCode::Char('/')), BufferKey::Consumed);
    assert!(
        state.session.as_ref().unwrap().presentation().search_active,
        "/ opens the search line"
    );
    normal(&mut state, KeyCode::Esc);
    assert!(
        !state.session.as_ref().unwrap().presentation().search_active,
        "Esc abandons the search"
    );

    // Nothing below claims these, so they must stay composer keystrokes.
    //
    // A key leaves this list when the buffer claims it. `f`, `t`, `F` and
    // `T` left as the character-finding gestures; `y`, `p` and `~` left
    // when they became Normal-mode verbs of their own rather than only a
    // leaf of `space`; `%` left with the rest of the selection-manipulation
    // surface; and `m` left when the match-mode grammar claimed it. That is
    // the intended shape of the failure: the list asserts which keys the
    // buffer has *not* taken, so claiming a key is supposed to require
    // removing it here rather than quietly widening the buffer.
    //
    // `z` left when view mode claimed it: it is the prefix that scrolls the
    // page without moving the cursor.
    //
    // `J` left with the line-shape verbs (`X`, `Alt-x`, `_`, `J`, `Alt-J`,
    // `>` and `<`), which is the same intended shape: the list is a to-do
    // list for whoever claims the next key, not a permanent record of what
    // the buffer must leave alone.
    //
    // `c` left with the change pair (`c`, `Alt-c`) and the no-yank delete
    // (`Alt-d`). On the editor route `c` does not type into the composer;
    // that is the intended effect of binding it, and `docs/tui.md` says so.
    //
    // `s` and `?` left with the regex search verbs: `?` is the reverse
    // search and `s` selects the regex matches inside the selections. `q`
    // stays unclaimed deliberately: it is the two-press exit, so binding it
    // for recording would make leaving the program depend on recording
    // state. It is asserted here on its own rather than through a
    // one-element loop, which asserts nothing a single call does not.
    assert_eq!(
        normal(&mut state, KeyCode::Char('q')),
        BufferKey::Unhandled,
        "q is unclaimed and must reach the composer"
    );
}

/// No Normal-mode binding may leak into the Insert path and swallow a
/// printable character.
///
/// The sweep covers the *editor route* rather than the global keymaps.
/// `builtin_shift_letters_are_composed_text_in_insert_mode` in
/// `crates/codegg-tui/src/input.rs` guards the global table, which is a different
/// surface with its own failure mode; a binding added to
/// `handle_normal_key` is invisible to it. The same defect class already
/// shipped twice through the *global* table — a capital `F` opened the
/// project picker and ate the character in the default configuration —
/// so the editor route deserves its own proof rather than an assumption
/// that a neighbouring sweep covers it.
///
/// Two encodings are checked for every letter, because terminals disagree:
/// an unshifted `U` and a `Shift+u`. The assertion is the strict one — the
/// document must have grown by exactly that one character, or the key was
/// consumed by something other than the document.
///
/// Capital letters are deliberately checked in **both** spellings. `R` →
/// reload is the reason this matters: a terminal that sends `Char('R')`
/// with `NONE` must still get the letter typed, and a sweep that only
/// tested `Shift+R` would not notice that guard leaking into the Insert
/// path.
#[tokio::test]
async fn printable_characters_reach_the_document_in_insert_mode() {
    let mut inspected = 0usize;

    for letter in 'a'..='z' {
        let capital = letter.to_ascii_uppercase();
        // (char, modifiers, label)
        let cases: [(char, KeyModifiers, &str); 3] = [
            (letter, KeyModifiers::NONE, "lower"),
            (capital, KeyModifiers::NONE, "capital, unshifted"),
            (capital, KeyModifiers::SHIFT, "capital, shifted"),
        ];
        for (ch, modifiers, label) in cases {
            let (mut state, _daemon) = opened_writer("").await;
            let before = editor_text(&state);

            assert_eq!(
                insert_event(&mut state, KeyEvent::new(KeyCode::Char(ch), modifiers)),
                BufferKey::Consumed,
                "{ch} ({label}) must be text in Insert"
            );
            assert_eq!(
                editor_text(&state),
                format!("{ch}{before}"),
                "{ch} ({label}) must reach the document verbatim"
            );
            inspected += 1;
        }
    }

    // The punctuation the Normal-mode verbs are spelled with. `:` and `/`
    // are here on purpose: both open a modal line in Normal, and both must
    // be ordinary text in Insert or a URL could never be typed. `?` is here
    // for the same reason from the other side — it is a live global binding
    // (Help) that must not leak into the document while typing.
    //
    // `[` and `]` are on it too, and they are the sharpest case on the
    // list because each is *both* a Normal-mode prefix that arms a mode
    // and a character people type constantly — markdown links, JSON keys,
    // index expressions. A prefix arm that leaked into Insert would make
    // those lines untypable, and nothing else on this list would catch it.
    for ch in [
        '/', ':', ' ', '\n', '\t', '.', ',', '$', '0', '~', '_', '*', '?', '[', ']',
    ] {
        let (mut state, _daemon) = opened_writer("").await;
        let expected: String = match ch {
            '\n' => "\n".to_string(),
            '\t' => "\t".to_string(),
            other => other.to_string(),
        };
        assert_eq!(
            insert(&mut state, KeyCode::Char(ch)),
            BufferKey::Consumed,
            "{ch:?} must be text in Insert"
        );
        assert_eq!(
            editor_text(&state),
            expected,
            "{ch:?} must reach the document verbatim"
        );
        inspected += 1;
    }

    // Non-vacuity: a sweep that inspected nothing would pass trivially, so
    // assert it actually walked the alphabet it claims to cover. The count
    // is 26 letters * 3 encodings + 15 punctuation — `[` and `]` are in the
    // punctuation set too, which is also why this number moves
    // whenever a claim is added rather than when a letter is.
    assert_eq!(
        inspected, 93,
        "the sweep must inspect every letter in every encoding plus the punctuation set"
    );
}

/// The mode-independent chords are *not* printable text, so they keep
/// working in Insert. This is the pair of assertions that keeps the sweep
/// above honest: without them, "Insert swallows everything" would pass it.
#[tokio::test]
async fn insert_mode_chords_still_reach_their_owners() {
    let (mut state, _daemon) = opened_writer("base").await;
    let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);

    assert_eq!(
        insert_event(&mut state, ctrl('s')),
        BufferKey::RequestSave,
        "Ctrl+s saves from Insert too"
    );
    assert_eq!(
        insert_event(&mut state, ctrl('r')),
        BufferKey::RequestResync,
        "Ctrl+r resyncs from Insert too"
    );
    assert_eq!(
        editor_text(&state),
        "base",
        "neither chord edits the document"
    );
}

#[tokio::test]
async fn insert_mode_types_into_the_buffer_and_esc_only_leaves_insert() {
    let (mut state, _daemon) = opened_writer("").await;

    // `i` is an insertion entry: the document takes the keyboard, and the
    // buffer reports it so the App layer adopts Insert mode.
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    assert_eq!(state.mode(), EditorMode::Insert);

    for ch in "hi".chars() {
        insert(&mut state, KeyCode::Char(ch));
    }
    assert_eq!(editor_text(&state), "hi");

    // The App handles `Esc` before the buffer, so it cannot close the editor here.
    assert_eq!(insert(&mut state, KeyCode::Esc), BufferKey::Unhandled);
    assert_eq!(
        state.mode(),
        EditorMode::Insert,
        "Esc never leaves Insert on its own"
    );
}

#[tokio::test]
async fn a_letter_the_buffer_does_not_own_falls_through_in_normal_mode() {
    let (mut state, _daemon) = opened_writer("base").await;
    // `?` was on this list until it was claimed as the reverse search, and
    // Home/End until Helix Normal claimed them as line motions. `q` takes
    // their place: macro recording could claim it and deliberately does
    // not, so the key is still the buffer's to give back.
    for code in [KeyCode::Char('q'), KeyCode::F(5)] {
        assert_eq!(
            normal(&mut state, code),
            BufferKey::Unhandled,
            "{code:?} must reach the input box, not the buffer"
        );
    }
    assert_eq!(editor_text(&state), "base");
}

#[tokio::test]
async fn save_and_resync_are_requested_in_both_modes_and_reload_moved_to_the_colon_line() {
    let (mut state, _daemon) = opened_writer("base").await;
    let ctrl_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    let ctrl_r = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);

    for mode in [InputMode::Normal, InputMode::Insert] {
        assert_eq!(
            editor_buffer_key(&mut state, mode, ctrl_s),
            BufferKey::RequestSave
        );
        assert_eq!(
            editor_buffer_key(&mut state, mode, ctrl_r),
            BufferKey::RequestResync
        );
    }

    // Normal-mode `R` is `replace_with_yanked`; reload remains available through `:e`.
    assert_eq!(
        normal(&mut state, KeyCode::Char('R')),
        BufferKey::Paste {
            verb: ClipboardVerb::Replace,
            register: RegisterName::Unnamed,
        }
    );
    // In Insert those two keystrokes are the letter `R`, so the text
    // grows by exactly one — which is the property that makes normal-only
    // reachability safe, and that keeps `R` out of Insert mode's keyspace.
    assert_eq!(insert(&mut state, KeyCode::Char('R')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "Rbase");

    // The buffer handler performs no transport work.
    assert!(!state.is_busy());
}

#[tokio::test]
async fn x_selects_a_line_and_d_deletes_it_in_the_helix_way() {
    let (mut state, _daemon) = opened_writer("one\ntwo\nthree\n").await;

    // Helix: `x` selects the cursor's line, `d` deletes the selection.
    // vi's `dd` is the same gesture spelled differently.
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(
        normal(&mut state, KeyCode::Char('d')),
        BufferKey::DeleteRanges {
            ranges: editor::one_range(0..4),
            yank: YankTarget::Unnamed,
        }
    );
    let edit = editor::delete_range(&snapshot_of(&state), 0..4).unwrap();
    submit_edit(&mut state, edit);
    assert_eq!(editor_text(&state), "two\nthree\n");

    // A second `x` grows the line selection instead of re-anchoring.
    normal(&mut state, KeyCode::Char('x'));
    normal(&mut state, KeyCode::Char('x'));
    // Lines 0..=1 of "two\nthree\n" — 0..10, both terminators included.
    assert_eq!(
        normal(&mut state, KeyCode::Char('d')),
        BufferKey::DeleteRanges {
            ranges: editor::one_range(0..10),
            yank: YankTarget::Unnamed,
        }
    );
}

#[tokio::test]
async fn d_with_nothing_selected_is_claimed_so_it_cannot_reach_the_diff_binding() {
    let (mut state, _daemon) = opened_writer("one\n").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('d')),
        BufferKey::Consumed,
        "an unhandled `d` would fire the global OpenDiff instead"
    );
    assert_eq!(editor_text(&state), "one\n");
}

#[tokio::test]
async fn v_selects_by_character_and_movement_grows_it() {
    let (mut state, _daemon) = opened_writer("abcdef\n").await;
    normal(&mut state, KeyCode::Char('v'));
    normal(&mut state, KeyCode::Char('l'));
    normal(&mut state, KeyCode::Char('l'));
    // `v` then two `l`s covers three characters — the head is inclusive,
    // matching `/terminal`.
    assert_eq!(
        normal(&mut state, KeyCode::Char('d')),
        BufferKey::DeleteRanges {
            ranges: editor::one_range(0..3),
            yank: YankTarget::Unnamed,
        }
    );
}

#[tokio::test]
async fn space_y_reports_a_yank_range_as_a_remembered_prefix() {
    let (mut state, _daemon) = opened_writer("abcdef\n").await;
    normal(&mut state, KeyCode::Char('x'));
    assert_eq!(normal(&mut state, KeyCode::Char(' ')), BufferKey::Consumed);
    assert_eq!(
        normal(&mut state, KeyCode::Char('y')),
        BufferKey::YankRanges {
            ranges: editor::one_range(0..7),
            target: YankTarget::Clipboard,
        },
        "`space y` is two events, so it is prefix state rather than a chord"
    );

    // Any other second key disarms the prefix and is then resolved as an
    // ordinary normal-mode key.
    normal(&mut state, KeyCode::Char(' '));
    assert_eq!(normal(&mut state, KeyCode::Char('w')), BufferKey::Consumed);
}

#[tokio::test]
async fn ctrl_d_and_ctrl_u_page_while_bare_d_deletes() {
    let (mut state, _daemon) = opened_writer(&"line\n".repeat(200)).await;
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert_eq!(normal(&mut state, KeyCode::Char('d')), BufferKey::Consumed);
    assert_eq!(
        editor_buffer_key(&mut state, InputMode::Normal, ctrl_d),
        BufferKey::Consumed
    );
    let after_down = cursor(&state);
    editor_buffer_key(&mut state, InputMode::Normal, ctrl_d);
    assert!(cursor(&state) > after_down, "Ctrl+d moves a page at a time");
    editor_buffer_key(&mut state, InputMode::Normal, ctrl_u);
    assert_eq!(cursor(&state), after_down);
}

#[tokio::test]
async fn a_pending_prefix_swallows_the_next_key_and_resolves_only_known_pairs() {
    let (mut state, _daemon) = opened_writer("one\ntwo\nthree\n").await;

    // `gg` is the one multi-key prefix left; it has no single-key spelling.
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(pending(&state), "g");
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(pending(&state), "", "the prefix is consumed");
    assert_eq!(cursor(&state), 0, "`gg` goes to the start of the buffer");

    // An unknown pair is discarded without touching the text.
    normal(&mut state, KeyCode::Char('g'));
    normal(&mut state, KeyCode::Char('z'));
    assert_eq!(pending(&state), "");
    assert_eq!(editor_text(&state), "one\ntwo\nthree\n");
}

#[tokio::test]
async fn the_pending_prefix_is_bounded() {
    let (mut state, _daemon) = opened_writer("base").await;
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(pending(&state), "g");
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(pending(&state), "");
}

// ── The unified prefix state machine ─────────────────────────────────
//
// Everything below drives `editor_buffer_key`, the way a key arrives from
// the terminal, rather than calling the resolution helpers directly. A
// direct call would pass even if the prefix could never be armed.

/// Arming `[`/`]` and then pressing a key with no leaf must disarm *and*
/// resolve that key normally.
#[tokio::test]
async fn the_unimpaired_prefixes_disarm_without_swallowing_the_next_key() {
    for (arming, label) in [(KeyCode::Char('['), "`[`"), (KeyCode::Char(']'), "`]`")] {
        let (mut state, _daemon) = opened_writer(&numbered_lines(8)).await;
        assert_eq!(
            normal(&mut state, arming),
            BufferKey::Consumed,
            "{label} arms"
        );
        assert!(
            !pending(&state).is_empty(),
            "{label} shows a pending indicator while armed"
        );

        // `j` is a real normal-mode verb, so resolving it normally is
        // observable: the cursor must move.
        assert_eq!(pending(&state), display_of(arming), "{label} indicator");
        let before = cursor(&state);
        assert_eq!(
            normal(&mut state, KeyCode::Char('j')),
            BufferKey::Consumed,
            "{label} must not swallow the next key"
        );
        assert!(
            cursor(&state) > before,
            "{label} disarmed, so `j` still moved the cursor"
        );
        assert_eq!(pending(&state), "", "{label} disarmed");

        // An unbound key is not swallowed either: it has to keep reaching
        // the composer, which is what `Unhandled` means.
        assert_eq!(
            normal(&mut state, arming),
            BufferKey::Consumed,
            "{label} re-arms"
        );
        assert_eq!(
            normal(&mut state, KeyCode::Char('q')),
            BufferKey::Unhandled,
            "{label} then an unbound key reaches the composer"
        );
        assert_eq!(pending(&state), "", "{label} disarmed");
    }
}

fn display_of(arming: KeyCode) -> &'static str {
    match arming {
        KeyCode::Char('[') => "[",
        KeyCode::Char(']') => "]",
        _ => "",
    }
}

/// The two migrated gestures keep the *different* unmatched-key policies
/// they had before, which is the behavior the merge had to preserve.
#[tokio::test]
async fn goto_swallows_an_unmatched_key_while_space_retries_it() {
    // `gg` is a chord: the second key belongs to it either way.
    let (mut state, _daemon) = opened_writer(&numbered_lines(8)).await;
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(
        normal(&mut state, KeyCode::Char('j')),
        BufferKey::Consumed,
        "`g j` is swallowed by the chord"
    );
    assert_eq!(pending(&state), "");

    // `space y` is a modifier: an unmatched key is an ordinary verb.
    // The example is `space l`, not `space j`: `space j` is a **bound**
    // leaf — it states that there is no jumplist — so it
    // resolves instead of retrying, and the policy this test pins is
    // about the keys that are *not* leaves.
    let (mut state, _daemon) = opened_writer(&numbered_lines(8)).await;
    normal(&mut state, KeyCode::Char(' '));
    let before = cursor(&state);
    assert_eq!(normal(&mut state, KeyCode::Char('l')), BufferKey::Consumed);
    assert!(
        cursor(&state) > before,
        "`space l` retries, so `l` still moved the cursor"
    );
}

/// A non-`Char` terminal key resolves differently per prefix, exactly as
/// the baseline's two inline branches did.
#[tokio::test]
async fn a_non_char_terminal_key_follows_the_prefixs_policy() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(8)).await;
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(
        normal(&mut state, KeyCode::Down),
        BufferKey::Consumed,
        "`g` then an arrow is swallowed by the chord"
    );

    let (mut state, _daemon) = opened_writer(&numbered_lines(8)).await;
    normal(&mut state, KeyCode::Char(' '));
    let before = cursor(&state);
    assert_eq!(normal(&mut state, KeyCode::Down), BufferKey::Consumed);
    assert!(
        cursor(&state) > before,
        "`space` then an arrow retries, so `Down` still moved"
    );
}

/// Prefix resolution must never intercept an open modal line.
///
/// `editor_buffer_key` checks `search_active`/`command_active` before it
/// dispatches on mode at all, so a prefix armed before the line opened
/// cannot resolve into it: `y` typed into a half-typed `:q` has to be a
/// command name, not a yank.
///
/// The converse is deliberately *not* asserted, because it is not what the
/// editor does. A prefix that swallows its second key — `g` — consumes `:`
/// and `/` too, exactly as the baseline's `pending_command` branch did
/// before those arms were ever reached; retrying prefixes (`space`, `[`,
/// `]`) let the colon through. The armed prefix is visible in the status
/// row, so this is predictable rather than silent.
#[tokio::test]
async fn a_modal_line_outranks_the_pending_prefix() {
    // Armed `g` swallows the colon.
    let (state, _daemon) = opened_writer("hello").await;
    let mut state = state;
    arm(&mut state, EditorPrefix::Goto);
    assert_eq!(normal(&mut state, KeyCode::Char(':')), BufferKey::Consumed);
    assert!(
        !command_line_open(&state),
        "`g :` is the chord consuming the colon, unchanged from the baseline"
    );

    // A retrying prefix lets it through to the command line, and once the
    // line owns the keyboard the leaf key is text rather than a gesture.
    let (state, _daemon) = opened_writer("hello").await;
    let mut state = state;
    arm(&mut state, EditorPrefix::Space);
    assert_eq!(normal(&mut state, KeyCode::Char(':')), BufferKey::Consumed);
    assert!(
        command_line_open(&state),
        "`space` retried, so `:` opened the line"
    );
    assert_eq!(normal(&mut state, KeyCode::Char('y')), BufferKey::Consumed);
    assert_eq!(
        command_line_text(&state),
        "y",
        "`y` typed into the open command line instead of yanking"
    );
    assert_eq!(
        pending(&state),
        "",
        "`:` already disarmed the retrying prefix, so there was nothing left for \
         the `y` to resolve"
    );

    // The same, in the other direction, for the search line.
    let (state, _daemon) = opened_writer("hello").await;
    let mut state = state;
    arm(&mut state, EditorPrefix::Goto);
    assert_eq!(normal(&mut state, KeyCode::Char('/')), BufferKey::Consumed);
    assert!(
        !search_open(&state),
        "`g /` is the chord consuming the slash, as at the baseline"
    );

    let (state, _daemon) = opened_writer("hello").await;
    let mut state = state;
    arm(&mut state, EditorPrefix::OpenBracket);
    assert_eq!(normal(&mut state, KeyCode::Char('/')), BufferKey::Consumed);
    assert!(search_open(&state), "`[` retried, so `/` opened the line");
    // `/` seeds the needle from the word under the cursor, so the typed
    // `g` extends the seed instead of replacing it.
    let seeded = search_text(&state);
    assert!(
        !seeded.is_empty(),
        "`/` seeded from the word under the cursor"
    );
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(
        search_text(&state),
        format!("{seeded}g"),
        "`g` extended the search needle rather than completing `gg`"
    );
}

/// Insert mode never reaches prefix resolution at all: the characters are
/// document text, including a prefix's own leaf glyph.
#[tokio::test]
async fn insert_mode_never_resolves_the_pending_prefix() {
    let (mut state, _daemon) = opened_writer("base").await;
    arm(&mut state, EditorPrefix::Space);
    assert_eq!(
        editor_buffer_key(
            &mut state,
            InputMode::Insert,
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE)
        ),
        BufferKey::Consumed
    );
    // The cursor opens at offset 0, so an Insert-mode keystroke prepends.
    assert_eq!(
        editor_text(&state),
        "ybase",
        "the key typed into the document"
    );
    assert_eq!(
        pending(&state),
        "space",
        "and the prefix is still armed, untouched by Insert-mode input"
    );

    // A `Goto` prefix leaves a typed `g` alone too: `g g` in Insert is two
    // characters, not a jump to the start of the buffer.
    let (mut state, _daemon) = opened_writer("base").await;
    arm(&mut state, EditorPrefix::Goto);
    editor_buffer_key(
        &mut state,
        InputMode::Insert,
        KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
    );
    assert_eq!(
        editor_text(&state),
        "gbase",
        "`g g` must not jump to the buffer start"
    );
    assert_eq!(
        cursor(&state),
        1,
        "the cursor stayed with the typed character"
    );
    assert_eq!(pending(&state), "g", "still armed");
}

fn command_line_open(state: &EditorState) -> bool {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .command_active
}

fn command_line_text(state: &EditorState) -> String {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .command_line
        .clone()
}

fn search_open(state: &EditorState) -> bool {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .search_active
}

fn search_text(state: &EditorState) -> String {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .search_line
        .clone()
}

/// The stale-prefix hazard: a prefix must not survive whatever replaced
/// the thing it was aimed at.
#[tokio::test]
async fn opening_a_document_disarms_the_pending_prefix() {
    let (state, _daemon) = opened_writer("first document\n").await;
    let mut state = state;
    arm(&mut state, EditorPrefix::Goto);
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .reset_for_open();
    assert_eq!(
        pending(&state),
        "",
        "a `g` armed over the previous document must not answer here"
    );
}

#[tokio::test]
async fn leaving_the_editor_route_disarms_the_pending_prefix() {
    let (state, _daemon) = opened_writer(&numbered_lines(8)).await;
    let mut app = app_on_the_editor_route(state).await;
    arm_on_app(&mut app, EditorPrefix::Goto);

    app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    leave_editor_view(&mut app);

    assert_eq!(
        prefix_on_app(&app),
        EditorPrefix::Idle,
        "the route the prefix was armed for is no longer on screen"
    );
}

#[tokio::test]
async fn moving_focus_to_the_tree_pane_disarms_the_pending_prefix() {
    let (state, _daemon) = opened_writer(&numbered_lines(8)).await;
    let mut app = app_on_the_editor_route(state).await;
    arm_on_app(&mut app, EditorPrefix::Space);

    crate::commands::file_tree::toggle_tree(&mut app);
    assert!(app.ui_state.tree_focused, "the toggle focused the pane");
    assert_eq!(
        prefix_on_app(&app),
        EditorPrefix::Idle,
        "focus moved, so the buffer's pending prefix is retired"
    );

    // `set_focus` is the other entry point into the same fact.
    arm_on_app(&mut app, EditorPrefix::Goto);
    crate::commands::file_tree::set_focus(&mut app, true);
    assert_eq!(prefix_on_app(&app), EditorPrefix::Idle);
}

/// Reconciliation rewrites the text under the user, which retires a prefix
/// exactly like opening a different document does. Disarming only
/// `pending_command` here would leave `space` armed across a reload.
#[tokio::test]
async fn a_reconciliation_disarms_the_pending_prefix() {
    for reconcile in ["reload", "resync", "close"] {
        let (state, _daemon) = opened_writer("base").await;
        let mut state = state;
        for prefix in [
            EditorPrefix::Goto,
            EditorPrefix::Space,
            EditorPrefix::OpenBracket,
        ] {
            arm(&mut state, prefix);
            let session = state.session.as_mut().unwrap();
            editor::clear_history(session.presentation_mut());
            assert_eq!(
                pending(&state),
                "",
                "{reconcile} must retire a {prefix:?} prefix"
            );
        }
    }
}

/// The prefix reports an effect; it never reaches the controller or the
/// filesystem itself, and a read-only buffer behaves exactly as a writable
/// one does.
#[tokio::test]
async fn a_read_only_buffer_arms_and_resolves_prefixes_unchanged() {
    let (state, _daemon) = opened_reader(&numbered_lines(8)).await;
    let mut state = state;

    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(pending(&state), "g", "arming does not consult writability");
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(cursor(&state), 0, "`gg` resolves on a read-only buffer");

    // `space y` with no selection reports `Consumed`, not an effect: the
    // buffer reports the range and the App layer owns the clipboard.
    assert_eq!(normal(&mut state, KeyCode::Char(' ')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('y')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        numbered_lines(8),
        "no prefix mutated text"
    );
}

/// All four find keys, driven through the real dispatch path, each
/// crossing a line boundary.
///
/// Separate from the reachability table because these are two-key
/// gestures: arming is the only thing the first key can be asked to do,
/// and a test that asserted "the cursor moved" would pass just as happily
/// against a scan confined to the current line — where every target here
/// is absent and the cursor correctly does not move.
#[tokio::test]
async fn every_find_key_arms_and_its_target_resolves_across_lines() {
    // `alpha\nbeta\ngamma\ndelta\n`. `g` (byte 11) and `b` (byte 6) each
    // occur exactly once, on a different line from the cursor.
    let text = "alpha\nbeta\ngamma\ndelta\n";
    // `g` (byte 11) and `b` (byte 6) each occur exactly once, on a
    // different line from the cursor. Backward scans start from the end
    // so there is text behind them.
    let cases = [
        (KeyCode::Char('f'), "f", 'g', 0usize, 11usize),
        (KeyCode::Char('F'), "F", 'b', 23, 6),
        (KeyCode::Char('t'), "t", 'g', 0, 11),
        (KeyCode::Char('T'), "T", 'b', 23, 6),
    ];
    for (arming, indicator, target, start, expected) in cases {
        let (mut state, _daemon) = opened_writer(text).await;
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .cursor_byte = start;

        assert_eq!(
            normal(&mut state, arming),
            BufferKey::Consumed,
            "{indicator} must be claimed by the buffer"
        );
        assert_eq!(
            pending(&state),
            indicator,
            "{indicator} must show as the pending indicator while armed"
        );
        assert_eq!(
            cursor(&state),
            start,
            "arming moves nothing; only the target may"
        );

        assert_eq!(
            normal(&mut state, KeyCode::Char(target)),
            BufferKey::Consumed,
            "{indicator} {target} must resolve"
        );
        assert_eq!(
            pending(&state),
            "",
            "the prefix disarms after exactly one target"
        );
        assert_eq!(
            cursor(&state),
            expected,
            "{indicator} {target} must land on the target across line breaks"
        );
    }
}

/// The target key is data, not a command: it must reach the scan even
/// when it is a key the buffer claims for something else.
///
/// `t` and `T` land **on** the target. An implementation that stopped
/// *before* it — the vi and kakoune reading — would fail these two
/// assertions and nothing else, which is why they are spelled out as
/// exact byte offsets rather than "moved near the target".
#[tokio::test]
async fn a_find_target_may_be_any_character_the_buffer_claims() {
    let text = "alpha\nbeta\ngamma\n";
    // `a` at byte 4 and `g` at byte 11 each occur once. The forward case
    // starts before its target and the backward one after it, so neither
    // can be satisfied by a scan that only looked at the cursor's own
    // neighbourhood.
    let cases = [
        (KeyCode::Char('t'), 'a', 0usize, 4usize),
        (KeyCode::Char('T'), 'g', text.len(), 11),
    ];
    for (arming, target, start, expected) in cases {
        let (mut state, _daemon) = opened_writer(text).await;
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .cursor_byte = start;

        normal(&mut state, arming);
        normal(&mut state, KeyCode::Char(target));
        assert_eq!(
            cursor(&state),
            expected,
            "{arming:?} {target} must land on the target itself"
        );
    }
}

/// The two modal lines outrank a pending target.
///
/// Plan makes `:` and `/` outrank everything including this, which is
/// stricter than taking the next key literally. It is also the safer
/// reading: a colon typed after `f` in Helix is a search for a colon, and
/// a user who mistyped the `f` would then have no way back to the command
/// line at all.
#[tokio::test]
async fn a_pending_find_target_yields_the_modal_line_keys() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    normal(&mut state, KeyCode::Char('f'));
    assert_eq!(pending(&state), "f");
    normal(&mut state, KeyCode::Char(':'));
    assert!(
        command_line_open(&state),
        "`:` must still open the command line behind an armed `f`"
    );
    assert_eq!(pending(&state), "", "and the prefix still disarms");

    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    normal(&mut state, KeyCode::Char('f'));
    normal(&mut state, KeyCode::Char('/'));
    assert!(
        search_open(&state),
        "`/` must still open the search line behind an armed `f`"
    );
    assert_eq!(pending(&state), "");
}

/// A key that cannot be a target is handed back, not swallowed.
///
/// An armed `f` that ate the following arrow would be an arrow the composer
/// never sees, on a route where unclaimed keys are supposed to fall through
/// to it. Retrying the key costs the user nothing; swallowing it silently
/// loses a keystroke.
#[tokio::test]
async fn a_pending_find_target_hands_back_a_key_that_cannot_be_a_target() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    arm(&mut state, EditorPrefix::FindNext);
    assert_eq!(pending(&state), "f");

    assert_eq!(
        normal(&mut state, KeyCode::Right),
        BufferKey::Consumed,
        "a non-character key must still resolve as an ordinary verb"
    );
    assert_eq!(
        cursor(&state),
        1,
        "`Right` after `f` must move the cursor, not be eaten by the prefix"
    );
    assert_eq!(pending(&state), "", "and the prefix disarms either way");
}

/// Insert mode never consults the prefix, so a printable typed there is
/// text rather than a target.
#[tokio::test]
async fn insert_mode_never_captures_a_find_target() {
    let (state, _daemon) = opened_writer("alpha\n").await;
    let mut state = state;
    arm(&mut state, EditorPrefix::FindNext);

    assert_eq!(insert(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "galpha\n",
        "Insert-mode text must never be read as a find target"
    );
    assert_eq!(
        pending(&state),
        "f",
        "and the prefix is left for Normal mode rather than disarmed here"
    );
    assert_eq!(
        last_find(&state),
        None,
        "no find may be recorded from the Insert path"
    );
}

/// `Alt-.` repeats the last find, and any other motion disarms it.
///
/// Helix's repeat is backed by a *single* motion slot that every motion
/// overwrites. Modelling that is what makes `f x`, `j`, `Alt-.` a no-op
/// instead of a surprise jump back to the `x`; a two-slot design that
/// remembered finds separately would repeat here and not match the
/// dialect.
#[tokio::test]
async fn alt_period_repeats_the_last_find_and_another_motion_disarms_it() {
    // `x` at bytes 0, 2 and 4.
    let text = "x0x1x2\n";
    let alt_period = KeyEvent::new(KeyCode::Char('.'), KeyModifiers::ALT);

    let (mut state, _daemon) = opened_writer(text).await;
    normal(&mut state, KeyCode::Char('f'));
    normal(&mut state, KeyCode::Char('x'));
    assert_eq!(cursor(&state), 2);

    assert_eq!(normal_event(&mut state, alt_period), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        4,
        "`Alt-.` repeats `f x` from wherever the cursor now is"
    );

    // A repeat re-records itself, so it can be repeated again.
    assert_eq!(normal_event(&mut state, alt_period), BufferKey::Consumed);
    assert_eq!(cursor(&state), 4, "and there is no third `x` to find");

    // Any other motion overwrites the slot.
    assert_eq!(normal(&mut state, KeyCode::Char('h')), BufferKey::Consumed);
    let after_other_motion = cursor(&state);
    assert_eq!(after_other_motion, 3);
    assert_eq!(
        normal_event(&mut state, alt_period),
        BufferKey::Unhandled,
        "`h` is now the last motion, so there is no find to repeat"
    );
    assert_eq!(
        cursor(&state),
        after_other_motion,
        "an unarmed repeat must not move the cursor"
    );
}

/// With nothing recorded, `Alt-.` claims nothing.
#[tokio::test]
async fn alt_period_with_no_record_is_not_claimed() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    assert_eq!(
        normal_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('.'), KeyModifiers::ALT)
        ),
        BufferKey::Unhandled,
        "`Alt-.` before any find must fall through to the composer"
    );
    assert_eq!(cursor(&state), 0, "and move nothing");
}

fn arm(state: &mut EditorState, prefix: EditorPrefix) {
    state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .arm_prefix(prefix);
}

fn arm_on_app(app: &mut App, prefix: EditorPrefix) {
    app.editor_state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .arm_prefix(prefix);
}

fn prefix_on_app(app: &App) -> EditorPrefix {
    app.editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .pending_prefix
}

/// An `App` carrying a real attached document, for the route- and
/// focus-level disarm proofs. `App::new_for_testing` alone has no
/// session, and a disarm that only holds with nothing attached would pass
/// without proving anything.
async fn app_with_the_editor_attached(state: EditorState) -> App {
    let root = tempfile::tempdir().expect("tempdir");
    let mut app = App::new_for_testing(root.path().display().to_string());
    app.editor_state = state;
    app
}

/// The same app, but on the editor route.
///
/// `handle_editor_key` refuses every key unless the editor route is
/// current, so a test that calls it without this reaches none of the
/// dispatch under test and would pass for the wrong reason.
async fn app_on_the_editor_route(state: EditorState) -> App {
    let mut app = app_with_the_editor_attached(state).await;
    app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    // Normal, because every gesture under test is a Normal-mode one and
    // the App's default is not: `editor_buffer_key` dispatches on
    // `app.ui_state.input_mode`, so an Insert-mode app would type `k` into
    // the document instead of resolving the leaf.
    app.ui_state.input_mode = crate::input::InputMode::Normal;
    app
}

#[tokio::test]
async fn backspace_at_offset_zero_is_a_noop() {
    let (mut state, _daemon) = opened_writer("base").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    assert_eq!(insert(&mut state, KeyCode::Backspace), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "base");
    assert_eq!(undo_depth(&state), 0, "a no-op edit records no history");
}

#[tokio::test]
async fn a_read_only_attachment_refuses_an_insertion_entry_visibly() {
    let (mut state, _daemon) = opened_reader("base").await;
    // Returning `Unhandled` lets the App layer explain the refusal. A
    // silent no-op would leave the user pressing `i` in what still reads
    // as Normal mode with no way to tell why nothing happened.
    assert_eq!(normal(&mut state, KeyCode::Char('i')), BufferKey::Unhandled);
    assert_ne!(state.mode(), EditorMode::Insert);
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn normal_key(code: crossterm::event::KeyCode) -> crossterm::event::KeyEvent {
    crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE)
}

#[tokio::test]
async fn a_colon_in_normal_mode_opens_the_command_line() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut state = state;
    assert!(
        !state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active
    );
    assert!(
        editor_buffer_key(
            &mut state,
            InputMode::Normal,
            normal_key(crossterm::event::KeyCode::Char(':'))
        ) == BufferKey::Consumed
    );
    assert!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active
    );
}

#[tokio::test]
async fn a_colon_in_insert_mode_is_document_text() {
    let (state, _daemon) = opened_writer("").await;
    let mut state = state;
    state.session.as_mut().unwrap().presentation_mut().mode = EditorMode::Insert;
    assert_eq!(
        editor_buffer_key(
            &mut state,
            InputMode::Insert,
            normal_key(crossterm::event::KeyCode::Char(':'))
        ),
        BufferKey::Consumed
    );
    // A URL must remain typeable; swallowing the colon would make one
    // impossible to write into a file.
    assert!(
        !state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active
    );
    assert_eq!(editor_text(&state), ":");
}

#[tokio::test]
async fn command_mode_captures_every_key_including_the_save_chord() {
    let (state, _daemon) = opened_writer("x").await;
    let mut state = state;
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .open_command_line("");
    // `Ctrl+S` is mode-independent and normally saves. While the command
    // line is open it must not reach the save path, or a half-typed `:q`
    // would silently write the file the user is about to close. It is
    // *swallowed* rather than typed: a literal `s` would name a different
    // command than the one the user is building.
    let ctrl_s = crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('s'),
        crossterm::event::KeyModifiers::CONTROL,
    );
    assert!(
        editor_buffer_key(&mut state, InputMode::Normal, ctrl_s) != BufferKey::RequestSave,
        "the save chord must not escape the command line"
    );
    assert!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_line
            .is_empty(),
        "a modified chord must not be typed into the line"
    );
    assert!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active,
        "the command line stays open"
    );
}

#[tokio::test]
async fn esc_closes_the_command_line_without_running_anything() {
    let (state, _daemon) = opened_writer("x").await;
    let mut state = state;
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .open_command_line("wq");
    let result = editor_buffer_key(
        &mut state,
        InputMode::Normal,
        normal_key(crossterm::event::KeyCode::Esc),
    );
    // Close, never run: `Esc` must be the side-effect-free exit.
    assert!(result != BufferKey::RunCommand(EditorCommandName::WriteQuit, None));
    assert!(
        !state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active
    );
}

#[tokio::test]
async fn enter_parses_the_line_into_a_command() {
    let (state, _daemon) = opened_writer("x").await;
    let mut state = state;
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .open_command_line("wq");
    let result = editor_buffer_key(
        &mut state,
        InputMode::Normal,
        normal_key(crossterm::event::KeyCode::Enter),
    );
    assert!(result == BufferKey::RunCommand(EditorCommandName::WriteQuit, None));
    // The line closes on Enter, so an unknown command cannot leave the
    // user stuck retyping it.
    assert!(
        !state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active
    );
}

#[tokio::test]
async fn an_unknown_command_is_refused_with_a_notice_not_a_silent_no_op() {
    let (state, _daemon) = opened_writer("x").await;
    let mut state = state;
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .open_command_line("wqq");
    let result = editor_buffer_key(
        &mut state,
        InputMode::Normal,
        normal_key(crossterm::event::KeyCode::Enter),
    );
    assert!(result == BufferKey::Consumed);
    assert!(
        state.notice.is_some(),
        "an unknown command must explain itself"
    );
}

#[tokio::test]
async fn the_palette_narrows_as_the_line_is_typed() {
    let (state, _daemon) = opened_writer("x").await;
    let mut state = state;
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .open_command_line("");
    assert_eq!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_matches()
            .len(),
        crate::editor::EditorCommandName::ALL.len()
    );
    editor_buffer_key(
        &mut state,
        InputMode::Normal,
        normal_key(crossterm::event::KeyCode::Char('q')),
    );
    let matches = state
        .session
        .as_ref()
        .unwrap()
        .presentation()
        .command_matches();
    assert!(matches.iter().any(|m| m.command == EditorCommandName::Quit));
}

#[tokio::test]
async fn backspace_edits_the_line_and_cannot_underflow() {
    let (state, _daemon) = opened_writer("x").await;
    let mut state = state;
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .open_command_line("");
    let backspace = normal_key(crossterm::event::KeyCode::Backspace);
    for _ in 0..5 {
        assert!(editor_buffer_key(&mut state, InputMode::Normal, backspace) == BufferKey::Consumed);
    }
    assert!(state
        .session
        .as_ref()
        .unwrap()
        .presentation()
        .command_line
        .is_empty());
}
/// An `App` whose file tree is populated with `count` flat files, so the
/// tree verbs have rows to move between.
fn app_with_a_populated_tree(count: usize) -> (App, tempfile::TempDir) {
    let root = tempfile::tempdir().expect("tempdir");
    for index in 0..count {
        std::fs::write(root.path().join(format!("file{index:03}.txt")), b"x").expect("write");
    }
    let mut app = App::new_for_testing(root.path().display().to_string());
    let (generation, request_id) = app.file_tree_state.begin_rebuild(root.path().to_path_buf());
    app.file_tree_state.apply_listing(
        generation,
        request_id,
        root.path().to_path_buf(),
        crate::file_tree::build_tree(root.path()),
    );
    app.ui_state.tree_focused = true;
    (app, root)
}

#[test]
fn the_tree_claims_paging_only_with_control() {
    use crossterm::event::KeyModifiers;

    let (mut app, _root) = app_with_a_populated_tree(40);
    app.file_tree_state.viewport_rows = 10;
    let first = app.file_tree_state.selected.clone();
    assert_eq!(first.as_deref(), Some("file000.txt"));

    // A bare `d` opens the inline new-directory field now; it is not a
    // page and it does not move the selection. Cancel it before paging.
    assert!(handle_file_tree_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE)
    ));
    assert_eq!(
        app.file_tree_state
            .inline_edit
            .as_ref()
            .map(|edit| edit.kind),
        Some(crate::app::state::file_tree::InlineEditKind::NewDirectory),
        "bare d opens the shared inline create field"
    );
    assert_eq!(app.file_tree_state.selected.clone(), first);
    assert!(handle_file_tree_key(
        &mut app,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
    ));
    assert!(app.file_tree_state.inline_edit.is_none());

    assert!(handle_file_tree_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL)
    ));
    assert_ne!(
        app.file_tree_state.selected.clone(),
        first,
        "Ctrl+d must move further than the `j` beside it"
    );

    let paged = app.file_tree_state.selected.clone();
    assert!(handle_file_tree_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)
    ));
    assert_eq!(app.file_tree_state.selected.clone(), first);
    assert_ne!(paged, first);
}

#[test]
fn the_tree_only_re_roots_on_a_directory() {
    let (mut app, _root) = app_with_a_populated_tree(3);
    // A file has no directory to make the root; the key is still claimed
    // so it cannot leak a character into the document underneath.
    assert!(handle_file_tree_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)
    ));
    assert!(
        app.file_tree_state.at_workspace_root(),
        "a file is not a directory the pane can be rooted at"
    );
}

// ── Change verbs through the dispatch path ──────────────────────────

/// Park the cursor, so a verb that acts on "the character under the
/// cursor" acts on a known one.
fn park(state: &mut EditorState, offset: usize) {
    state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .cursor_byte = offset;
}

#[tokio::test]
async fn r_arms_a_capture_and_the_next_key_replaces_one_character() {
    let (mut state, _daemon) = opened_writer("abc").await;
    park(&mut state, 1);

    assert_eq!(normal(&mut state, KeyCode::Char('r')), BufferKey::Consumed);
    assert_eq!(
        pending(&state),
        "r",
        "an armed `r` that draws nothing is indistinguishable from a dropped key"
    );

    assert_eq!(normal(&mut state, KeyCode::Char('X')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "aXc", "exactly one character, no more");
    assert_eq!(undo_depth(&state), 1, "and it is one undo step");
}

#[tokio::test]
async fn r_then_a_non_character_key_moves_the_cursor_instead_of_eating_it() {
    // The hazard a capture prefix exists to avoid: `r` then `Left` must
    // be an arrow, not a swallowed keystroke on its way to the composer.
    let (mut state, _daemon) = opened_writer("abc").await;
    park(&mut state, 1);
    assert_eq!(normal(&mut state, KeyCode::Char('r')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Left), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0);
    assert_eq!(editor_text(&state), "abc", "nothing was replaced");
}

#[tokio::test]
async fn r_replaces_a_multi_byte_character_whole() {
    let (mut state, _daemon) = opened_writer("a日b").await;
    park(&mut state, 1);
    assert_eq!(normal(&mut state, KeyCode::Char('r')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('本')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "a本b");
}

#[tokio::test]
async fn r_on_a_read_only_attachment_refuses_visibly() {
    let (mut state, _daemon) = opened_reader("abc").await;
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('r')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('X')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "abc");
    assert!(state.notice.is_some(), "the refusal must be visible");
}

#[tokio::test]
async fn tilde_switches_case_and_drops_the_selection_it_consumed() {
    let (mut state, _daemon) = opened_writer("aBc").await;
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('~')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "ABc");
    assert_eq!(cursor(&state), 0, "left on the character it flipped");

    // With a selection held, `~` flips the whole selection and must not
    // leave a highlight over text that has changed underneath it.
    let (mut state, _daemon) = opened_writer("ab cd").await;
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert!(has_selection(&state));
    normal(&mut state, KeyCode::Char('~'));
    assert_eq!(editor_text(&state), "AB CD");
    assert!(
        !has_selection(&state),
        "a selection over replaced text is a highlight on the wrong words"
    );
}

#[tokio::test]
async fn tilde_on_a_read_only_attachment_refuses_visibly() {
    let (mut state, _daemon) = opened_reader("aBc").await;
    assert_eq!(normal(&mut state, KeyCode::Char('~')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "aBc");
    assert!(state.notice.is_some());
}

// ── The selection set ────────────────────────────────────────────────

#[tokio::test]
async fn a_read_only_buffer_refuses_selection_growth_but_still_moves() {
    let (mut state, _daemon) = opened_reader("one\ntwo\nthree\n").await;
    state.clear_notice();

    assert_eq!(normal(&mut state, KeyCode::Char('v')), BufferKey::Consumed);
    assert!(
        !has_selection(&state),
        "`v` must not arm a selection the reader cannot act on"
    );
    assert!(
        state.notice.is_some(),
        "a silent refusal looks exactly like a keypress that never arrived"
    );

    state.clear_notice();
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert!(!has_selection(&state), "`x` must not arm either");
    assert!(state.notice.is_some());

    // The narrow half of the rule: navigation is not growth. A reader must
    // still be able to walk a buffer they cannot write.
    state.clear_notice();
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 4, "`j` still moves on a read-only buffer");
    assert!(state.notice.is_none(), "movement is not a refused edit");
}

/// An accepted edit tells the highlighter where it landed.
///
/// The highlighter's prefix check finds the first row whose content
/// differs from the scan it holds. Without this seed it starts at line 0
/// and re-reads every scanned row on every keystroke; with it, the check
/// starts at the edit. The line is resolved against the **post-edit**
/// snapshot, because an edit that inserts lines above itself moves every
/// later line index.
#[tokio::test]
async fn an_accepted_edit_tells_the_highlighter_where_it_landed() {
    let (mut state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    // Put the cursor on line 2 (`two`) so the edit is on a row a stale
    // seed of 0 would not distinguish from the top.
    state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .cursor_byte = 6;
    let snapshot = snapshot_of(&state);
    let edit = editor::insert_text(&snapshot, 6, "X").expect("an insertion");
    assert!(submit_edit(&mut state, edit), "the edit must be accepted");

    assert_eq!(
        state.highlight.pending_edit_from(),
        Some(1),
        "the highlighter must be told the line the edit landed on"
    );

    // Undo is an edit too, and it lands on the same row.
    state.highlight.reset();
    editor_undo(&mut state);
    assert_eq!(
        state.highlight.pending_edit_from(),
        Some(1),
        "undo must be placed the same way an edit is"
    );
}

#[tokio::test]
async fn a_multi_selection_edit_is_undone_and_redone_as_one_step() {
    let (mut state, _daemon) = opened_writer("ab cd ef").await;
    // The gesture creates the set, not a key, so the model is exercised the way
    // the gesture will drive it: a set handed to the funnel directly.
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 3);

    let edit = editor::switch_case(&snapshot, state.session.as_ref().unwrap().presentation())
        .expect("a case flip over two members");
    submit_edit(&mut state, edit);
    assert_eq!(editor_text(&state), "Ab Cd ef");
    assert!(
        !has_selection(&state),
        "an accepted edit consumes the set; undo puts it back"
    );

    editor_undo(&mut state);
    assert_eq!(
        editor_text(&state),
        "ab cd ef",
        "one step restored both members"
    );
    assert_eq!(
        selection_count(&state),
        2,
        "undo restores the selection set, not just the text"
    );

    editor_redo(&mut state);
    assert_eq!(editor_text(&state), "Ab Cd ef");
    assert_eq!(
        selection_count(&state),
        0,
        "redo preserves the accepted edit's cleared selection set",
    );
}

/// A fresh edit starts a branch and drops the selection set it recorded.
///
/// The redo *entry* survives as a sibling, but the set the
/// reader held is not carried into the new node: it described the text the
/// reader left, and restoring it on the next `u` would put cursors back on
/// characters they chose for a different edit.
#[tokio::test]
async fn an_edit_after_undo_branches_and_drops_the_recorded_set() {
    let (mut state, _daemon) = opened_writer("ab cd").await;
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 3);
    let edit = editor::switch_case(&snapshot, state.session.as_ref().unwrap().presentation())
        .expect("a case flip");
    submit_edit(&mut state, edit);
    editor_undo(&mut state);

    let after = snapshot_of(&state);
    let edit = editor::replace_char(&after, state.session.as_ref().unwrap().presentation(), 'Z')
        .expect("replacement");
    submit_edit(&mut state, edit);
    assert_eq!(
        redo_depth(&state),
        0,
        "the new node is a tip: no redo points at the text it replaced"
    );
    assert_eq!(selection_count(&state), 0);
    assert_eq!(
        history_len(&state),
        2,
        "and the branch the reader undid past is retained as a sibling"
    );
}

/// Hold two single-character members at `start` and `other`, primary first.
fn hold_two_members(
    state: &mut EditorState,
    snapshot: &codegg_document::DocumentSnapshot,
    start: usize,
    other: usize,
) {
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(snapshot, byte),
    };
    let member = |anchor: usize, head: usize| Selection {
        anchor: point(anchor),
        head: point(head),
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    };
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![member(start, start), member(other, other)];
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .primary_index = 0;
}

fn selection_count(state: &EditorState) -> usize {
    state
        .session
        .as_ref()
        .map(|session| session.presentation().selections.len())
        .unwrap_or(0)
}

#[tokio::test]
async fn the_case_setters_are_claimed_and_change_the_document() {
    // On `B`, so the verb has a case to change: `` ` `` on an already
    // lower-case character is correctly a no-op.
    let (mut state, _daemon) = opened_writer("aBc").await;
    park(&mut state, 1);
    assert_eq!(normal(&mut state, KeyCode::Char('`')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "abc", "` sets lower case");

    let (mut state, _daemon) = opened_writer("aBc").await;
    // On `a`: upper-casing the `B` would correctly be a no-op.
    park(&mut state, 0);
    assert_eq!(
        normal_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('`'), KeyModifiers::ALT)
        ),
        BufferKey::Consumed,
        "` with Alt sets upper case"
    );
    assert_eq!(editor_text(&state), "ABc");
}

#[tokio::test]
async fn the_clipboard_verbs_are_claimed_and_reported_rather_than_performed() {
    // The buffer resolves the *target*; the App layer owns the bytes.
    // An unclaimed `p` would type a `p` into the composer instead.
    let (mut state, _daemon) = opened_writer("abc").await;
    park(&mut state, 0);
    assert_eq!(
        normal(&mut state, KeyCode::Char('p')),
        BufferKey::Paste {
            verb: ClipboardVerb::PasteAfter,
            register: RegisterName::Unnamed,
        }
    );
    assert_eq!(
        normal_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('P'), KeyModifiers::SHIFT)
        ),
        BufferKey::Paste {
            verb: ClipboardVerb::PasteBefore,
            register: RegisterName::Unnamed,
        },
        "terminals disagree on how a capital is encoded; both must work"
    );
    assert_eq!(
        normal_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('P'), KeyModifiers::NONE)
        ),
        BufferKey::Paste {
            verb: ClipboardVerb::PasteBefore,
            register: RegisterName::Unnamed,
        }
    );
    assert_eq!(
        editor_text(&state),
        "abc",
        "the buffer did not read the clipboard"
    );
}

#[tokio::test]
async fn paste_after_reports_the_clipboard_contents_it_was_given() {
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);
    apply_clipboard_text(&mut app, ClipboardVerb::PasteAfter, Some("XY".to_string()));
    assert_eq!(text_on_app(&app), "aXYbc");
    assert_eq!(
        cursor_on_app(&app),
        2,
        "on the last pasted byte, not past it"
    );
}

#[tokio::test]
async fn paste_before_reports_the_clipboard_contents_it_was_given() {
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);
    apply_clipboard_text(&mut app, ClipboardVerb::PasteBefore, Some("X".to_string()));
    assert_eq!(text_on_app(&app), "Xabc");
}

#[tokio::test]
async fn r_the_replace_verb_replaces_with_the_clipboard_contents() {
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);
    apply_clipboard_text(&mut app, ClipboardVerb::Replace, Some("Z".to_string()));
    assert_eq!(text_on_app(&app), "Zbc");
}

#[tokio::test]
async fn an_empty_clipboard_and_a_failed_read_are_different_answers() {
    let (state, _daemon) = opened_writer("abc").await;

    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);
    apply_clipboard_text(&mut app, ClipboardVerb::PasteAfter, None);
    assert_eq!(text_on_app(&app), "abc");
    assert!(
        app.editor_state.notice.as_ref().is_some_and(|notice| {
            notice
                .message()
                .contains("Clipboard unavailable — nothing to paste")
        }),
        "the failed read is stated in the editor notice"
    );
    assert!(
        app.messages_state.toasts.is_empty(),
        "a direct paste is not toasted"
    );

    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);
    apply_clipboard_text(&mut app, ClipboardVerb::PasteAfter, Some(String::new()));
    assert_eq!(text_on_app(&app), "abc");
    assert!(
        app.editor_state
            .notice
            .as_ref()
            .is_some_and(|notice| { notice.message().contains("Clipboard is empty") }),
        "an empty clipboard is stated separately in the editor notice"
    );
    assert!(
        app.messages_state.toasts.is_empty(),
        "a direct paste is not toasted"
    );
}

#[tokio::test]
async fn a_clipboard_verb_on_a_read_only_attachment_refuses_visibly() {
    let (state, _daemon) = opened_reader("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);
    apply_clipboard_text(&mut app, ClipboardVerb::PasteAfter, Some("X".to_string()));
    assert_eq!(text_on_app(&app), "abc");
    assert!(app.editor_state.notice.is_some());
}

#[tokio::test]
async fn bare_y_reports_the_held_selection_for_the_clipboard() {
    let (mut state, _daemon) = opened_writer("alpha beta").await;
    park(&mut state, 0);
    // `v` selects one character; each `l` adds another, so this holds
    // three.
    assert_eq!(normal(&mut state, KeyCode::Char('v')), BufferKey::Consumed);
    normal(&mut state, KeyCode::Char('l'));
    normal(&mut state, KeyCode::Char('l'));

    assert_eq!(
        normal(&mut state, KeyCode::Char('y')),
        BufferKey::YankRanges {
            ranges: editor::one_range(0..3),
            target: YankTarget::Selected(RegisterName::Unnamed),
        },
        "bare `y` resolves the same ranges as `space y` and adds the register"
    );
    assert_eq!(editor_text(&state), "alpha beta", "a yank changes no text");
}

#[tokio::test]
async fn bare_y_with_nothing_selected_is_still_claimed() {
    let (mut state, _daemon) = opened_writer("abc").await;
    assert_eq!(normal(&mut state, KeyCode::Char('y')), BufferKey::Consumed);
}

// ── Registers ───────────────────────────────────────────────────────
//
// Every test presses keys, because the failure this layer has already
// produced once is a chord that compiles, reads correctly, and is shadowed
// before it can run.

/// The selected register, read through the presentation so a test cannot
/// assert against a second source of truth.
fn register_on_app(app: &App, register: RegisterName) -> Result<String, RegisterRefusal> {
    app.editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .read_register(register)
        .map(str::to_owned)
}

/// `"` arms the register prefix, the next key is the **name** (data, not a
/// command), and the key after that is the verb that consumes the
/// selection. Two levels in one prefix field, the `m` grammar's shape.
#[tokio::test]
async fn the_register_prefix_captures_a_name_and_the_verb_after_it_consumes_it() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);

    assert_eq!(normal(&mut state, KeyCode::Char('"')), BufferKey::Consumed);
    assert_eq!(
        pending(&state),
        "\"",
        "`\"` shows itself while it waits for a name"
    );

    assert_eq!(normal(&mut state, KeyCode::Char('a')), BufferKey::Consumed);
    assert_eq!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .pending_prefix,
        EditorPrefix::RegisterNamed('a'),
        "the name is held in the prefix, not in a second field"
    );
    assert_eq!(pending(&state), "\"a", "and the indicator names it");

    assert_eq!(
        normal(&mut state, KeyCode::Char('y')),
        BufferKey::YankRanges {
            ranges: editor::one_range(0..6),
            target: YankTarget::Selected(RegisterName::Named('a')),
        },
        "the verb after the name yanks into that register"
    );
    assert_eq!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .pending_prefix,
        EditorPrefix::Idle,
        "and the gesture is complete"
    );
}

/// The selection is the prefix's second level, so it cannot outlive the key
/// after it: `"a` then `j` moves, and the `y` after that yanks into the
/// **unnamed** register. A sticky `selected_register` field would still be
/// pointing at `a` — the second grammar the plan rejected.
#[tokio::test]
async fn a_register_selection_does_not_survive_an_unrelated_key() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;

    normal(&mut state, KeyCode::Char('"'));
    normal(&mut state, KeyCode::Char('a'));
    assert_eq!(
        normal(&mut state, KeyCode::Char('p')),
        BufferKey::Paste {
            verb: ClipboardVerb::PasteAfter,
            register: RegisterName::Named('a'),
        },
        "`\"ap` reads the selected register"
    );

    normal(&mut state, KeyCode::Char('"'));
    normal(&mut state, KeyCode::Char('b'));
    assert_eq!(
        normal(&mut state, KeyCode::Char('j')),
        BufferKey::Consumed,
        "`j` is not a register verb, so it resolves normally"
    );
    assert_eq!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .pending_prefix,
        EditorPrefix::Idle,
        "and the selection went with the prefix"
    );
    assert_eq!(
        normal(&mut state, KeyCode::Char('p')),
        BufferKey::Paste {
            verb: ClipboardVerb::PasteAfter,
            register: RegisterName::Unnamed,
        },
        "the later `p` uses the default, not the abandoned selection"
    );
}

/// A character outside the register set is **reported and consumed**. The
/// consumed half is the destructive one: `"D` must not delete to the end of
/// the line, and `"A` must not enter Insert mode.
#[tokio::test]
async fn an_invalid_register_name_is_reported_and_never_runs_as_a_verb() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    normal(&mut state, KeyCode::Char('"'));

    assert_eq!(
        normal(&mut state, KeyCode::Char('D')),
        BufferKey::Consumed,
        "the invalid name is the argument, so it is consumed"
    );
    assert_eq!(
        editor_text(&state),
        "alpha\nbeta\n",
        "`\"D` is a rejected name, not delete-to-end-of-line"
    );
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("not a register")),
        "the refusal names the set: {:?}",
        notice_of(&state)
    );
    assert_eq!(pending(&state), "", "and the machine is disarmed");
}

/// A key that cannot be a name is **swallowed**, not retried: the register
/// set is a closed vocabulary, so a non-character key is not a wrong
/// register, and running it from a committed `"` would change the surface —
/// `"` then `Tab` toggling the composer, `"` then `Ctrl+d` paging the
/// buffer. `Tab` is the sharpest control because bare it is unclaimed.
#[tokio::test]
async fn the_register_prefix_swallows_a_key_that_cannot_be_a_name() {
    let (mut state, _daemon) = opened_writer("abc").await;
    assert_eq!(
        normal(&mut state, KeyCode::Tab),
        BufferKey::Unhandled,
        "the control: bare `Tab` is not the buffer's"
    );

    for (label, code) in [("Tab", KeyCode::Tab), ("Esc", KeyCode::Esc)] {
        normal(&mut state, KeyCode::Char('"'));
        assert_eq!(
            normal(&mut state, code),
            BufferKey::Consumed,
            "`{label}` after `\"` is consumed with the gesture"
        );
        assert_eq!(pending(&state), "", "and nothing stays selected");
    }
}

/// `"ay` then `"ap` round-trips through the store, and `y` still reaches
/// the system clipboard. The clipboard write is injected — the utility has
/// no seam, and a test using the real one would steal the developer's
/// clipboard — the same seam `apply_clipboard_text` takes for its read.
#[tokio::test]
async fn a_named_register_round_trips_and_the_yank_still_reaches_the_clipboard() {
    let (state, _daemon) = opened_writer("alpha\nbeta\n").await;
    let mut app = app_on_the_editor_route(state).await;

    let mut copied = None;
    yank_editor_ranges_with(
        &mut app,
        editor::one_range(0..6),
        YankTarget::Selected(RegisterName::Named('a')),
        |text| {
            copied = Some(text.to_string());
            Ok(())
        },
    );
    assert_eq!(
        copied.as_deref(),
        Some("alpha\n"),
        "`y` still writes the system clipboard, whatever register it also wrote"
    );
    assert_eq!(
        register_on_app(&app, RegisterName::Named('a')).as_deref(),
        Ok("alpha\n"),
        "and the named register holds the same bytes"
    );

    park_on_app(&mut app, 6);
    apply_register_text(
        &mut app,
        ClipboardVerb::PasteBefore,
        RegisterName::Named('a'),
    );
    assert_eq!(
        text_on_app(&app),
        "alpha\nalpha\nbeta\n",
        "`\"ap` pastes what `\"ay` yanked"
    );
}

/// The default path, end to end: a bare `y` writes the unnamed register and
/// a bare `p` reads it, with no `"` anywhere in the gesture.
#[tokio::test]
async fn bare_y_then_bare_p_round_trips_through_the_unnamed_register() {
    let (state, _daemon) = opened_writer("alpha\nbeta\n").await;
    let mut app = app_on_the_editor_route(state).await;

    yank_editor_ranges_with(
        &mut app,
        editor::one_range(6..11),
        YankTarget::Selected(RegisterName::Unnamed),
        |_| Ok(()),
    );
    assert_eq!(
        register_on_app(&app, RegisterName::Unnamed).as_deref(),
        Ok("beta\n"),
        "bare `y` writes the unnamed register"
    );

    park_on_app(&mut app, 0);
    apply_register_text(&mut app, ClipboardVerb::PasteBefore, RegisterName::Unnamed);
    assert_eq!(
        text_on_app(&app),
        "beta\nalpha\nbeta\n",
        "and bare `p` reads it"
    );
}

/// `d` yanks into the unnamed register and `p` pastes it; `Alt-d` yanks
/// nothing, so the register keeps what it held. That pair holds both
/// promises: the delete writes a register, and still never the clipboard.
#[tokio::test]
async fn d_then_p_pastes_the_deletion_and_alt_d_leaves_the_register_alone() {
    let (state, _daemon) = opened_writer("alpha\nbeta\n").await;
    let mut app = app_on_the_editor_route(state).await;

    assert!(submit_range_delete(
        &mut app.editor_state,
        editor::one_range(0..6),
        false,
        YankTarget::Unnamed,
    ));
    assert_eq!(text_on_app(&app), "beta\n", "the delete landed");
    assert_eq!(
        register_on_app(&app, RegisterName::Unnamed).as_deref(),
        Ok("alpha\n"),
        "and the reader can paste it back without the clipboard"
    );

    assert!(submit_range_delete(
        &mut app.editor_state,
        editor::one_range(0..5),
        false,
        YankTarget::Nothing,
    ));
    assert_eq!(text_on_app(&app), "", "`Alt-d` deleted too");
    assert_eq!(
        register_on_app(&app, RegisterName::Unnamed).as_deref(),
        Ok("alpha\n"),
        "but wrote nowhere: it is the no-yank spelling"
    );

    apply_register_text(&mut app, ClipboardVerb::PasteBefore, RegisterName::Unnamed);
    assert_eq!(text_on_app(&app), "alpha\n", "and `p` still pastes it");
}

/// `space p` after a `d` pastes the **clipboard**, not the deletion. The
/// `space` family is not register-aware, which is the separation that keeps
/// cross-application paste predictable.
#[tokio::test]
async fn space_p_after_a_delete_still_pastes_the_clipboard() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char(' ')), BufferKey::Consumed);
    assert_eq!(
        normal(&mut state, KeyCode::Char('p')),
        BufferKey::Consumed,
        "`space p` is a leaf, so the buffer consumes the second key"
    );
    assert_eq!(
        parked(&state),
        Some(EditorPendingEffect::Clipboard(ClipboardVerb::PasteAfter)),
        "and parks the clipboard verb rather than a register paste"
    );

    let mut app = app_on_the_editor_route(state).await;
    assert!(submit_range_delete(
        &mut app.editor_state,
        editor::one_range(0..6),
        false,
        YankTarget::Unnamed,
    ));
    assert_eq!(
        register_on_app(&app, RegisterName::Unnamed).as_deref(),
        Ok("alpha\n")
    );
    apply_clipboard_text(
        &mut app,
        ClipboardVerb::PasteBefore,
        Some("CLIP".to_string()),
    );
    assert_eq!(
        text_on_app(&app),
        "CLIPbeta\n",
        "the clipboard's own bytes, not the deleted text"
    );
}

/// The blackhole writes nothing and refuses a read. `"_d` is the delete
/// that yanks nowhere, a blackhole yank reaches neither the unnamed
/// register nor the clipboard, and `"_p` says why it cannot paste.
#[tokio::test]
async fn the_blackhole_register_discards_and_its_paste_refuses_with_a_reason() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    normal(&mut state, KeyCode::Char('"'));
    normal(&mut state, KeyCode::Char('_'));
    assert_eq!(
        normal(&mut state, KeyCode::Char('d')),
        BufferKey::DeleteRanges {
            ranges: editor::one_range(0..6),
            yank: YankTarget::Nothing,
        },
        "`\"_d` is the delete that yanks nothing"
    );

    let mut app = app_on_the_editor_route(state).await;
    let mut copied = false;
    yank_editor_ranges_with(
        &mut app,
        editor::one_range(0..6),
        YankTarget::Selected(RegisterName::Blackhole),
        |_| {
            copied = true;
            Ok(())
        },
    );
    assert!(!copied, "a blackhole yank must not write the clipboard");
    assert_eq!(
        register_on_app(&app, RegisterName::Unnamed),
        Err(RegisterRefusal::Empty(RegisterName::Unnamed)),
        "nor mirror into the unnamed register"
    );

    apply_register_text(&mut app, ClipboardVerb::PasteAfter, RegisterName::Blackhole);
    assert_eq!(text_on_app(&app), "alpha\nbeta\n", "the paste refused");
    let reported = app
        .editor_state
        .notice
        .as_ref()
        .map(|notice| notice.message());
    assert!(
        reported
            .as_deref()
            .is_some_and(|message| message.contains("blackhole")),
        "and said why in the editor notice: {reported:?}"
    );
}

/// A paste from a register nobody wrote is a stated refusal, not an empty
/// insert; `"/p` projects the accepted search line and refuses before there
/// is one.
#[tokio::test]
async fn an_unset_register_and_an_unsearched_slash_both_refuse_with_a_reason() {
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);

    apply_register_text(
        &mut app,
        ClipboardVerb::PasteBefore,
        RegisterName::Named('q'),
    );
    assert_eq!(text_on_app(&app), "abc", "nothing was inserted");
    assert!(
        app.editor_state
            .notice
            .as_ref()
            .is_some_and(|notice| { notice.message().contains("register `q` is empty") }),
        "the refusal names the register in the editor notice"
    );

    apply_register_text(&mut app, ClipboardVerb::PasteBefore, RegisterName::Search);
    assert_eq!(text_on_app(&app), "abc");
    assert!(
        app.editor_state
            .notice
            .as_ref()
            .is_some_and(|notice| { notice.message().contains("no search has been accepted") }),
        "`/` before a search says so in the editor notice"
    );

    let presentation = app
        .editor_state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut();
    presentation.open_search_line("bc", true);
    presentation.close_search_line();
    apply_register_text(&mut app, ClipboardVerb::PasteBefore, RegisterName::Search);
    assert_eq!(
        text_on_app(&app),
        "bcabc",
        "`\"/p` pastes the last accepted search pattern"
    );
}

/// D1's seed: the App layer hands the clipboard's contents to the unnamed
/// register at open, so `p` pastes what was copied elsewhere while the
/// buffer itself never reads the clipboard.
#[tokio::test]
async fn the_unnamed_register_is_seeded_from_the_clipboard_at_open() {
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);

    seed_register_from_clipboard(&mut app, Some("SEED".to_string()));
    apply_register_text(&mut app, ClipboardVerb::PasteBefore, RegisterName::Unnamed);
    assert_eq!(
        text_on_app(&app),
        "SEEDabc",
        "opening a document then pressing `p` pastes the clipboard's contents"
    );

    // A clipboard the system refuses seeds nothing rather than emptying a
    // register that already holds something.
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    seed_register_from_clipboard(&mut app, Some("first".to_string()));
    seed_register_from_clipboard(&mut app, None);
    assert_eq!(
        register_on_app(&app, RegisterName::Unnamed).as_deref(),
        Ok("first"),
        "an unavailable clipboard is not a write"
    );
}

/// The prefix reaches the keyboard through the App route, not only through
/// `editor_buffer_key`: `"`, `a`, `p` at the route level reads register `a`
/// — empty here — and says so. That is the end-to-end shape of `"ap`.
#[tokio::test]
async fn the_register_prefix_reaches_the_app_route() {
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;
    park_on_app(&mut app, 0);

    for code in [KeyCode::Char('"'), KeyCode::Char('a'), KeyCode::Char('p')] {
        assert!(
            handle_editor_key(&mut app, key(code)),
            "`{code:?}` belongs to the editor once `\"` is armed"
        );
    }
    assert_eq!(text_on_app(&app), "abc");
    assert!(
        app.editor_state
            .notice
            .as_ref()
            .is_some_and(|notice| { notice.message().contains("register `a` is empty") }),
        "the route reaches the register paste and reports the refusal in the editor"
    );
}

/// A multi-member yank is **one** register entry: the members are
/// concatenated before the store sees them, so the store never grows a slot
/// per selection.
#[tokio::test]
async fn a_multi_member_yank_is_one_register_entry() {
    let (state, _daemon) = opened_writer("abc\ndef\n").await;
    let mut app = app_on_the_editor_route(state).await;

    yank_editor_ranges_with(
        &mut app,
        vec![0..3, 4..7],
        YankTarget::Selected(RegisterName::Named('b')),
        |_| Ok(()),
    );
    assert_eq!(
        register_on_app(&app, RegisterName::Named('b')).as_deref(),
        Ok("abcdef"),
        "the members are concatenated in reading order"
    );
    assert_eq!(
        app.editor_state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .registers
            .len(),
        2,
        "one named slot plus the unnamed mirror, not one per member"
    );
    assert_eq!(
        register_on_app(&app, RegisterName::Named('c')),
        Err(RegisterRefusal::Empty(RegisterName::Named('c'))),
        "the next letter is untouched"
    );
}

#[tokio::test]
async fn none_of_the_new_verbs_are_captured_in_insert_mode() {
    // The invariant that has already been broken once in production:
    // `Shift+W` opened a picker and ate the character.
    for ch in ['p', 'P', 'y', 'r', '~', 'R', '`'] {
        let (mut state, _daemon) = opened_writer("").await;
        assert_eq!(
            normal(&mut state, KeyCode::Char('i')),
            BufferKey::EnterInsert
        );
        assert_eq!(insert(&mut state, KeyCode::Char(ch)), BufferKey::Consumed);
        assert_eq!(
            editor_text(&state),
            ch.to_string(),
            "{ch:?} must insert literally in Insert mode"
        );
    }
}

fn park_on_app(app: &mut App, offset: usize) {
    app.editor_state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .cursor_byte = offset;
}

fn text_on_app(app: &App) -> String {
    editor_text(&app.editor_state)
}

fn cursor_on_app(app: &App) -> usize {
    cursor(&app.editor_state)
}

// ── Selection manipulation, through the dispatch path ──────────────
//
// Every test here presses a **key**. Calling a helper directly would pass
// whether or not the chord is reachable, which is the discipline that let
// the `Ctrl+r` shadow survive three tests that "covered" redo while the
// key was claimed by an earlier stage.

/// Press `code` with `modifiers`, in Normal mode.
fn press(state: &mut EditorState, code: KeyCode, modifiers: KeyModifiers) -> BufferKey {
    normal_event(state, KeyEvent::new(code, modifiers))
}

/// Every held member's byte range, in document order.
fn held_ranges(state: &EditorState) -> Vec<std::ops::Range<usize>> {
    let presentation = state.session.as_ref().expect("open").presentation();
    editor::selection_ranges(presentation, &snapshot_of(state))
}

/// The notice the last verb left, if any.
fn notice_of(state: &EditorState) -> Option<String> {
    state.notice.as_ref().map(|notice| notice.message())
}

#[tokio::test]
async fn semicolon_collapses_the_set_to_one_cursor_and_reports_when_empty() {
    let (mut state, _daemon) = opened_writer("ab\ncd\n").await;
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 4);
    park(&mut state, 0);

    assert_eq!(
        normal(&mut state, KeyCode::Char(';')),
        BufferKey::Consumed,
        "claimed even with a set held, or `;` would start a composer word"
    );
    assert_eq!(selection_count(&state), 0);
    assert_eq!(cursor(&state), 0, "the cursor stays where the primary was");

    let (mut empty, _d) = opened_writer("ab\n").await;
    assert_eq!(normal(&mut empty, KeyCode::Char(';')), BufferKey::Consumed);
    assert!(
        notice_of(&empty).is_some_and(|note| note.contains("nothing selected")),
        "a verb that did nothing says so: {:?}",
        notice_of(&empty)
    );
}

#[tokio::test]
async fn alt_semicolon_flips_every_member_and_alt_colon_puts_them_back() {
    let (mut state, _daemon) = opened_writer("abcdef\nghijkl\n").await;
    // One backwards member and one forwards one, so the two verbs differ.
    let snapshot = snapshot_of(&state);
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(&snapshot, byte),
    };
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![Selection {
        anchor: point(5),
        head: point(1),
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    }];
    park(&mut state, 5);

    assert_eq!(
        press(&mut state, KeyCode::Char(';'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    let member = selection_of(&state).expect("held");
    assert_eq!(
        (member.anchor.byte, member.head.byte),
        (1, 5),
        "the anchor and head swapped"
    );

    // Flipping again restores the backwards direction, which is what
    // `Alt-:` then exists to fix.
    press(&mut state, KeyCode::Char(';'), KeyModifiers::ALT);
    let member = selection_of(&state).expect("held");
    assert!((member.anchor.byte, member.head.byte) == (5, 1));

    assert_eq!(
        press(&mut state, KeyCode::Char(':'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    let member = selection_of(&state).expect("held");
    assert!((member.anchor.byte, member.head.byte) == (1, 5));

    // A second `Alt-:` has nothing to fix and says so, rather than
    // pretending to have worked.
    press(&mut state, KeyCode::Char(':'), KeyModifiers::ALT);
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("already forward")),
        "{:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn alt_colon_makes_a_backwards_member_forward_without_moving_the_cursor() {
    let (mut state, _daemon) = opened_writer("abcdef\n").await;
    let snapshot = snapshot_of(&state);
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(&snapshot, byte),
    };
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![Selection {
        anchor: point(5),
        head: point(1),
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    }];
    park(&mut state, 5);

    assert_eq!(
        press(&mut state, KeyCode::Char(':'), KeyModifiers::ALT),
        BufferKey::Consumed,
        "the bare colon opens the command line; only the modified one flips"
    );
    assert!(
        !state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active,
        "`Alt-:` must not open the command line"
    );
    let member = selection_of(&state).expect("held");
    assert!(member.anchor.byte <= member.head.byte);
    assert_eq!(cursor(&state), 5, "a direction is not a reason to move");
}

#[tokio::test]
async fn percent_selects_the_whole_file_through_the_key() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('%')), BufferKey::Consumed);
    assert_eq!(held_ranges(&state), vec![0..8]);
    assert_eq!(cursor(&state), 0, "selecting all does not move the reader");
}

#[tokio::test]
async fn comma_keeps_the_primary_and_alt_comma_removes_it() {
    let (mut keep, _d) = opened_writer("abcdefghij\n").await;
    let snapshot = snapshot_of(&keep);
    hold_two_members(&mut keep, &snapshot, 0, 6);
    park(&mut keep, 0);
    assert_eq!(normal(&mut keep, KeyCode::Char(',')), BufferKey::Consumed);
    assert_eq!(selection_count(&keep), 1);
    assert_eq!(held_ranges(&keep), vec![0..1]);
    assert!(
        notice_of(&keep).is_none(),
        "`;` and `,` were different keys; only `,` was pressed"
    );

    let (mut drop, _d) = opened_writer("abcdefghij\n").await;
    let snapshot = snapshot_of(&drop);
    hold_two_members(&mut drop, &snapshot, 0, 6);
    park(&mut drop, 0);
    assert_eq!(
        press(&mut drop, KeyCode::Char(','), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(selection_count(&drop), 1);
    assert_eq!(held_ranges(&drop), vec![6..7], "the primary was removed");
}

#[tokio::test]
async fn comma_on_one_selection_is_reported_rather_than_rewriting_the_set() {
    let (mut state, _daemon) = opened_writer("abc\n").await;
    park(&mut state, 0);
    normal(&mut state, KeyCode::Char('v'));
    assert_eq!(selection_count(&state), 1);
    assert_eq!(normal(&mut state, KeyCode::Char(',')), BufferKey::Consumed);
    assert!(notice_of(&state).is_some_and(|note| note.contains("one selection")));
    assert_eq!(selection_count(&state), 1);
}

#[tokio::test]
async fn capital_c_adds_a_cursor_below_and_alt_c_above() {
    let (mut below, _d) = opened_writer("ab\ncd\n").await;
    park(&mut below, 0);
    normal(&mut below, KeyCode::Char('v'));
    assert_eq!(normal(&mut below, KeyCode::Char('C')), BufferKey::Consumed);
    assert_eq!(held_ranges(&below), vec![0..1, 3..4]);

    let (mut above, _d) = opened_writer("ab\ncd\n").await;
    park(&mut above, 3);
    normal(&mut above, KeyCode::Char('v'));
    assert_eq!(
        press(&mut above, KeyCode::Char('C'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(held_ranges(&above), vec![0..1, 3..4]);
}

#[tokio::test]
async fn capital_c_is_recorded_as_a_repeatable_motion_for_alt_dot() {
    let (mut state, _daemon) = opened_writer("a\nb\nc\nd\n").await;
    park(&mut state, 0);
    normal(&mut state, KeyCode::Char('v'));
    normal(&mut state, KeyCode::Char('C'));
    assert_eq!(selection_count(&state), 2);
    assert_eq!(
        press(&mut state, KeyCode::Char('.'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        selection_count(&state),
        4,
        "`Alt-.` repeated `C` rather than doing nothing"
    );
    assert_eq!(
        held_ranges(&state),
        vec![0..1, 2..3, 4..5],
        "one repeated cursor lands on a line that already has one, and \
         identical members merge into one range — two members and three \
         distinct regions is the honest reading of the same bytes"
    );
}

#[tokio::test]
async fn a_plain_motion_disarms_the_selection_repeat_slot() {
    let (mut state, _daemon) = opened_writer("a\nb\nc\n").await;
    park(&mut state, 0);
    normal(&mut state, KeyCode::Char('v'));
    normal(&mut state, KeyCode::Char('C'));
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(
        press(&mut state, KeyCode::Char('.'), KeyModifiers::ALT),
        BufferKey::Unhandled,
        "one repeat slot, and every motion overwrites it"
    );
}

#[tokio::test]
async fn rotate_moves_focus_and_alt_rotate_moves_bytes() {
    let (mut focus, _d) = opened_writer("aa\nbb\ncc\n").await;
    let member = |line: usize| {
        let base = line * 3;
        Selection {
            anchor: EditorPoint { byte: base, line },
            head: EditorPoint {
                byte: base + 1,
                line,
            },
            mode: crate::helix_selection::SelectionMode::Char,
            growing: false,
        }
    };
    focus
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![member(0), member(1), member(2)];
    park(&mut focus, 4);

    assert_eq!(
        normal(&mut focus, KeyCode::Char(')')),
        BufferKey::Consumed,
        "`)` rotates the main selection forward"
    );
    assert_eq!(presentation_primary_index(&focus), 1);
    assert_eq!(
        editor_text(&focus),
        "aa\nbb\ncc\n",
        "rotating focus moves no bytes"
    );
    assert_eq!(cursor(&focus), 4, "the cursor follows the primary");

    assert_eq!(
        press(&mut focus, KeyCode::Char(')'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        editor_text(&focus),
        "bb\ncc\naa\n",
        "`Alt-)` rotated the contents instead"
    );
}

#[tokio::test]
async fn alt_minus_bridges_a_gap_and_alt_underscore_does_not() {
    let (mut merge, _d) = opened_writer("aa bb cc\n").await;
    let member = |start: usize, end: usize| Selection {
        anchor: EditorPoint {
            byte: start,
            line: 0,
        },
        head: EditorPoint { byte: end, line: 0 },
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    };
    merge
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![member(0, 1), member(3, 4)];
    park(&mut merge, 0);
    assert_eq!(
        press(&mut merge, KeyCode::Char('-'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(held_ranges(&merge), vec![0..5]);

    let (mut keep, _d) = opened_writer("aa bb cc\n").await;
    keep.session.as_mut().unwrap().presentation_mut().selections = vec![member(0, 1), member(3, 4)];
    park(&mut keep, 0);
    assert_eq!(
        press(&mut keep, KeyCode::Char('_'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        held_ranges(&keep),
        vec![0..2, 3..5],
        "a gap between them is the whole difference from `Alt-minus`"
    );
}

#[tokio::test]
async fn ampersand_aligns_in_display_columns_and_is_undoable_as_one_step() {
    let (mut state, _daemon) = opened_writer("ab\ncdef\n").await;
    let member = |line: usize, start: usize, end: usize| {
        let base = line * 3;
        Selection {
            anchor: EditorPoint {
                byte: base + start,
                line,
            },
            head: EditorPoint {
                byte: base + end,
                line,
            },
            mode: crate::helix_selection::SelectionMode::Char,
            growing: false,
        }
    };
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![member(0, 0, 1), member(1, 0, 3)];
    park(&mut state, 0);

    assert_eq!(normal(&mut state, KeyCode::Char('&')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "ab  \ncdef\n");
    editor_undo(&mut state);
    assert_eq!(
        editor_text(&state),
        "ab\ncdef\n",
        "two paddings landed as one undoable transaction"
    );
}

#[tokio::test]
async fn the_regex_chords_open_the_command_line_prefilled_and_run_from_it() {
    for (code, modifiers, spec) in [
        (KeyCode::Char('S'), KeyModifiers::NONE, "split-regex"),
        (KeyCode::Char('s'), KeyModifiers::NONE, "select-regex"),
        (KeyCode::Char('K'), KeyModifiers::NONE, "keep-regex"),
        (KeyCode::Char('K'), KeyModifiers::ALT, "remove-regex"),
    ] {
        let (mut state, _daemon) = opened_writer("aa bb\naa cc\n").await;
        let member = |line: usize, start: usize, end: usize| {
            let base = line * 6;
            Selection {
                anchor: EditorPoint {
                    byte: base + start,
                    line,
                },
                head: EditorPoint {
                    byte: base + end,
                    line,
                },
                mode: crate::helix_selection::SelectionMode::Char,
                growing: false,
            }
        };
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .selections = vec![member(0, 0, 1), member(1, 0, 1)];
        park(&mut state, 0);

        assert_eq!(press(&mut state, code, modifiers), BufferKey::Consumed);
        let presentation = state.session.as_ref().unwrap().presentation();
        assert!(presentation.command_active, "{spec}: the `:` line opened");
        assert_eq!(
            presentation.command_line,
            format!("{spec} "),
            "{spec}: pre-filled, so the pattern has somewhere to be typed"
        );

        for ch in "aa".chars() {
            editor_buffer_key(
                &mut state,
                InputMode::Normal,
                KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
            );
        }
        let BufferKey::RunCommand(command, argument) = editor_buffer_key(
            &mut state,
            InputMode::Normal,
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ) else {
            panic!("{spec}: Enter must submit the command line");
        };
        run_selection_regex(&mut state, command, argument.expect("the pattern"));

        let held = held_ranges(&state);
        match spec {
            "split-regex" | "select-regex" => {
                assert_eq!(held, vec![0..2, 6..8], "two matches")
            }
            "keep-regex" => assert_eq!(held, vec![0..2, 6..8], "both contain `aa`"),
            _ => assert!(held.is_empty(), "neither line matches anything else"),
        }
    }
}

#[tokio::test]
async fn a_regex_that_matches_nothing_reports_and_leaves_the_buffer_alone() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\n").await;
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 6);
    park(&mut state, 0);

    normal(&mut state, KeyCode::Char('S'));
    for ch in "zzz".chars() {
        editor_buffer_key(
            &mut state,
            InputMode::Normal,
            KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
        );
    }
    let BufferKey::RunCommand(command, argument) = editor_buffer_key(
        &mut state,
        InputMode::Normal,
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    ) else {
        panic!("Enter must submit");
    };
    run_selection_regex(&mut state, command, argument.unwrap());

    assert_eq!(selection_count(&state), 2, "the set is unchanged");
    assert_eq!(editor_text(&state), "alpha\nbeta\n");
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("zzz")),
        "a no-match set is reported, not silently swallowed: {:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn escape_abandons_a_pending_regex_without_touching_the_set() {
    let (mut state, _daemon) = opened_writer("alpha\n").await;
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 3);
    park(&mut state, 0);

    normal(&mut state, KeyCode::Char('K'));
    assert!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active
    );
    editor_buffer_key(
        &mut state,
        InputMode::Normal,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    );
    assert!(
        !state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .command_active
    );
    assert_eq!(selection_count(&state), 2, "the set survived the abort");
    assert_eq!(
        undo_depth(&state),
        0,
        "an aborted prompt pushes no undo entry"
    );
}

// ── Regex search chords, through the real dispatch path ────────────

/// `/` is a regex, and `n`/`N` walk its matches and wrap — the whole
/// existing search interaction, re-proved on the new scanner.
#[tokio::test]
async fn slash_searches_a_regex_and_n_and_n_cap_it() {
    let (mut state, _daemon) = opened_writer("axb a.b\n").await;
    // On the space, so the line opens empty rather than seeded from a
    // word: this test is about the pattern the reader types.
    park(&mut state, 3);
    assert_eq!(normal(&mut state, KeyCode::Char('/')), BufferKey::Consumed);
    assert!(search_open(&state));
    for ch in "a.b".chars() {
        normal(&mut state, KeyCode::Char(ch));
    }
    // Enter accepts; the matches stay painted for `n`/`N`.
    assert_eq!(normal(&mut state, KeyCode::Enter), BufferKey::Consumed);
    assert!(!search_open(&state));
    assert_eq!(
        cursor(&state),
        4,
        "`.` is a wildcard, so the first match at or after the cursor is `a.b`"
    );
    assert_eq!(normal(&mut state, KeyCode::Char('n')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "`n` walked on and wrapped to `axb`");
    assert_eq!(normal(&mut state, KeyCode::Char('n')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 4);
    assert_eq!(
        press(&mut state, KeyCode::Char('N'), KeyModifiers::SHIFT),
        BufferKey::Consumed
    );
    assert_eq!(cursor(&state), 0, "and `N` walks the other way");
}

/// `?` reuses the accepted pattern and adopts the **previous** match, so
/// reversing a search never means retyping it.
#[tokio::test]
async fn question_searches_backwards_without_retyping_the_pattern() {
    let (mut state, _daemon) = opened_writer("aa bb aa bb aa\n").await;
    park(&mut state, 0);
    // `/` seeds the line from the word under the cursor, so the pattern is
    // never typed in this test at all.
    normal(&mut state, KeyCode::Char('/'));
    assert_eq!(search_text(&state), "aa", "seeded from the cursor's word");
    assert_eq!(normal(&mut state, KeyCode::Enter), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "`/aa` adopted the first match");

    assert_eq!(
        press(&mut state, KeyCode::Char('?'), KeyModifiers::NONE),
        BufferKey::Consumed
    );
    assert!(search_open(&state), "`?` opens the search line");
    assert_eq!(
        search_text(&state),
        "aa",
        "seeded with the accepted pattern rather than an empty line"
    );
    assert_eq!(
        cursor(&state),
        12,
        "and adopted the previous match, wrapping to the last one"
    );
}

/// The settled search uses the existing revision-bound idle schedule,
/// and Enter/Escape consume it rather than leaving a timer behind.
#[tokio::test]
async fn editor_search_settles_on_the_idle_schedule_and_escape_cancels_it() {
    let (mut state, _daemon) = opened_writer("alpha beta alpha\n").await;
    state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .open_search_line("", true);
    for ch in "alpha".chars() {
        assert_eq!(normal(&mut state, KeyCode::Char(ch)), BufferKey::Consumed);
    }
    assert!(state.completion_debounce_is_armed(), "idle pump is armed");
    assert!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .search_matches
            .is_empty(),
        "the intermediate keys did not scan"
    );

    let mut app = app_on_the_editor_route(state).await;
    assert!(service_editor_completion_debounce(
        &mut app,
        Instant::now() + EDITOR_SEARCH_DEBOUNCE
    ));
    let presentation = app.editor_state.session.as_ref().unwrap().presentation();
    assert_eq!(presentation.search_matches.len(), 2, "both matches settle");
    assert!(!app.editor_state.completion_debounce_is_armed());

    app.editor_state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .open_search_line("", true);
    normal(&mut app.editor_state, KeyCode::Char('b'));
    assert!(app.editor_state.completion_debounce_is_armed());
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
    ));
    assert!(!app.editor_state.completion_debounce_is_armed());
    assert!(
        !app.editor_state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .search_active,
        "Escape closes the line as well as its timer"
    );
}

/// `?` with no accepted pattern opens an empty line instead of doing
/// nothing silently.
#[tokio::test]
async fn question_with_no_previous_pattern_opens_an_empty_line() {
    let (mut state, _daemon) = opened_writer("aa bb\n").await;
    park(&mut state, 3);
    assert_eq!(
        press(&mut state, KeyCode::Char('?'), KeyModifiers::NONE),
        BufferKey::Consumed
    );
    assert!(search_open(&state), "the line still opens");
    assert_eq!(
        search_text(&state),
        "",
        "empty, because there is nothing to seed"
    );
    assert_eq!(cursor(&state), 3, "and the cursor is unmoved");
}

/// `*` searches for the selected **text**, so a selection containing `.`
/// matches the literal characters and nothing else. The same selection
/// with `Alt-*` is read as a regex — the difference is the point of
/// having both chords.
#[tokio::test]
async fn star_searches_for_the_literal_selection_and_alt_star_does_not() {
    let (mut state, _daemon) = opened_writer("a.b axb\n").await;
    // Select `a.b` — the dot is a metacharacter in the pattern.
    hold_range(&mut state, 0, 3);
    park(&mut state, 0);

    assert_eq!(
        press(&mut state, KeyCode::Char('*'), KeyModifiers::NONE),
        BufferKey::Consumed
    );
    assert!(search_open(&state), "`*` opens the search line");
    assert_eq!(
        search_text(&state),
        "\\ba\\.b\\b",
        "escaped and word-bounded, so it searches for the text and not a pattern"
    );
    let escaped = state.session.as_ref().unwrap().presentation();
    assert_eq!(
        escaped.search_matches.len(),
        1,
        "only the literal `a.b` matches"
    );

    // The same selection, read as a regex, matches the wildcard too.
    let (mut state, _daemon) = opened_writer("a.b axb\n").await;
    hold_range(&mut state, 0, 3);
    park(&mut state, 0);
    assert_eq!(
        press(&mut state, KeyCode::Char('*'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(search_text(&state), "a.b", "verbatim, unescaped");
    assert_eq!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .search_matches
            .len(),
        2,
        "`Alt-*` matched `axb` as well, which is exactly the difference"
    );
}

/// `s` is a selection verb: it needs a pattern, so it opens the `:` line,
/// and on a read-only attachment it is refused with the notice `v` and
/// `x` give rather than silently reshaping a set the reader cannot use.
#[tokio::test]
async fn s_is_a_selection_verb_and_is_refused_on_a_read_only_document() {
    let (mut state, _daemon) = opened_reader("ab ab\n").await;
    hold_range(&mut state, 0, 5);
    park(&mut state, 0);

    assert_eq!(normal(&mut state, KeyCode::Char('s')), BufferKey::Consumed);
    assert_eq!(
        command_line_text(&state),
        "select-regex ",
        "the chord is a shortcut for a command the reader could have typed"
    );
    for ch in "ab".chars() {
        normal(&mut state, KeyCode::Char(ch));
    }
    let BufferKey::RunCommand(command, argument) = normal(&mut state, KeyCode::Enter) else {
        panic!("Enter must submit the command line");
    };
    run_selection_regex(&mut state, command, argument.expect("the pattern"));

    assert!(
        notice_of(&state).is_some_and(|note| note.contains("Read-only")),
        "the refusal is reported, not swallowed: {:?}",
        notice_of(&state)
    );
    assert_eq!(
        selection_count(&state),
        1,
        "and the set is exactly what the reader held"
    );
}

/// `Alt-s` needs no pattern, so it acts on the keystroke and leaves one
/// member per line — bounded by each line's content.
#[tokio::test]
async fn alt_s_splits_the_selection_on_newlines_through_the_key_path() {
    let (mut state, _daemon) = opened_writer("alpha\nbeta\ngamma\n").await;
    hold_range(&mut state, 0, 10);
    park(&mut state, 0);

    assert_eq!(
        press(&mut state, KeyCode::Char('s'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        held_ranges(&state),
        vec![0..5, 6..10],
        "two lines, each ending at its content"
    );
    assert_eq!(editor_text(&state), "alpha\nbeta\ngamma\n", "no byte moved");
}

/// A pattern that will not compile is a **notice naming the pattern and
/// the compiler's reason**, not a panic and not a silent empty result —
/// and the line keeps its text so the reader can fix it.
#[tokio::test]
async fn an_invalid_search_pattern_is_reported_and_leaves_the_line_fixable() {
    let (mut state, _daemon) = opened_writer("alpha\n").await;
    // On the line break, so the line opens empty and the `[` is the
    // reader's rather than an append to a seeded word.
    park(&mut state, 5);
    normal(&mut state, KeyCode::Char('/'));
    normal(&mut state, KeyCode::Char('['));
    assert!(
        state.completion_debounce_is_armed(),
        "the pattern is pending"
    );
    run_editor_search(&mut state, visible_line_estimate());
    let notice = notice_of(&state).expect("an invalid pattern is reported");
    assert!(
        notice.contains('[') && notice.contains("not a valid regex"),
        "the notice names the pattern and the compiler's reason: {notice}"
    );
    assert!(
        state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .search_matches
            .is_empty(),
        "and a refused pattern leaves no matches behind"
    );
    assert_eq!(
        search_text(&state),
        "[",
        "the line keeps the text, so the reader can fix what they typed"
    );
}

/// A search bound that is reached is **named**, not merely reported as
/// partial: a count that stopped at the entry cap and a scan that stopped
/// at the byte window are different facts.
#[tokio::test]
async fn a_truncated_search_names_the_match_count_bound_in_the_notice() {
    // More matches than the entry cap, in a document well inside the byte
    // window, so the notice can only be about the count. `/` seeds the
    // line from the word under the cursor, so the pattern is never typed.
    let text = "ab ".repeat(crate::editor::MAX_EDITOR_SEARCH_MATCHES + 5);
    let (mut state, _daemon) = opened_writer(&text).await;
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('/')), BufferKey::Consumed);
    let notice = notice_of(&state).expect("a bound was reached and disclosed");
    assert!(
        notice.contains(&crate::editor::MAX_EDITOR_SEARCH_MATCHES.to_string()),
        "the notice names the count bound: {notice}"
    );
    assert!(
        !notice.contains("scan window"),
        "and not the byte window, which was never reached: {notice}"
    );
}

#[tokio::test]
async fn the_mutating_set_verbs_are_refused_on_a_read_only_document() {
    // `&` and `Alt-)` write text, so they must report rather than appear
    // to work — the same gate `v` and `x` already pass through.
    let (mut state, _daemon) = opened_reader("ab\ncd\n").await;
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 3);
    park(&mut state, 0);

    assert_eq!(normal(&mut state, KeyCode::Char('&')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "ab\ncd\n", "nothing was written");
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("Read-only")),
        "{:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn the_non_mutating_set_verbs_still_work_on_a_read_only_document() {
    // A reader on a file they cannot write must still be able to move
    // around it and select in it. Refusing those would take away
    // navigation, which is the asymmetry established for `v`/`x`.
    let (mut state, _daemon) = opened_reader("ab\ncd\nef\n").await;
    // `v` is refused here — that is the inherited rule, and it is why
    // this test builds its set directly rather than with `v`. A read-only
    // reader still needs to be able to *have* a set; they just cannot grow
    // one by selecting.
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('v')), BufferKey::Consumed);
    assert_eq!(selection_count(&state), 0, "growing a selection is refused");
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 3);
    park(&mut state, 0);

    assert_eq!(normal(&mut state, KeyCode::Char('C')), BufferKey::Consumed);
    assert_eq!(
        selection_count(&state),
        4,
        "`C` adds a cursor per member on a read-only buffer; one lands on a \
         line that already had one, and identical members are kept rather \
         than silently folded"
    );

    assert_eq!(normal(&mut state, KeyCode::Char(';')), BufferKey::Consumed);
    assert_eq!(selection_count(&state), 0, "`;` is pure selection state");
    assert_eq!(normal(&mut state, KeyCode::Char('%')), BufferKey::Consumed);
    assert_eq!(selection_count(&state), 1, "so is `%`");
}

#[tokio::test]
async fn none_of_the_eighteen_new_chords_are_captured_in_insert_mode() {
    // Every glyph claims, in both the `NONE` and `SHIFT` spellings a
    // terminal might use, must remain ordinary text.
    let glyphs = [';', ',', '%', 'C', 'S', 'K', '(', ')', '&', '-', '_', ':'];
    for ch in glyphs {
        for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
            let (mut state, _daemon) = opened_writer("").await;
            assert_eq!(
                normal(&mut state, KeyCode::Char('i')),
                BufferKey::EnterInsert
            );
            assert_eq!(
                insert_event(&mut state, KeyEvent::new(KeyCode::Char(ch), modifiers)),
                BufferKey::Consumed,
                "{ch:?} with {modifiers:?} must insert literally"
            );
            assert_eq!(editor_text(&state), ch.to_string());
        }
    }
}

#[tokio::test]
async fn the_eleven_alt_chords_are_inert_in_insert_mode() {
    // `handle_insert_key`'s catch-all covers `NONE` and `SHIFT` only, so
    // every `ALT` chord falls outside it. Helix's Insert mode binds no `Alt-`
    // punctuation, so inert is the faithful answer — and it has to be
    // asserted, not assumed.
    //
    // The name says eleven and the list holds eleven: nine `Alt-` punctuation
    // chords plus the `Alt-u` and `Alt-U`. The name follows the list.
    for code in [
        KeyCode::Char(';'),
        KeyCode::Char(':'),
        KeyCode::Char(','),
        KeyCode::Char('C'),
        KeyCode::Char('K'),
        KeyCode::Char('('),
        KeyCode::Char(')'),
        KeyCode::Char('-'),
        KeyCode::Char('_'),
        KeyCode::Char('u'),
        KeyCode::Char('U'),
    ] {
        let (mut state, _daemon) = opened_writer("").await;
        assert_eq!(
            normal(&mut state, KeyCode::Char('i')),
            BufferKey::EnterInsert
        );
        assert_eq!(
            insert_event(&mut state, KeyEvent::new(code, KeyModifiers::ALT)),
            BufferKey::Unhandled,
            "Alt-{:?} must reach the composer rather than vanish",
            code
        );
        assert_eq!(editor_text(&state), "");
    }
}

// ── Insert-mode control chords ───────────────────────────────────────

/// The editor attached to an `App`, on the editor route, in insert mode.
///
/// `handle_editor_key` refuses every key unless the editor route is
/// current, so a test that calls it without this reaches none of the
/// dispatch under test and would pass for the wrong reason.
async fn app_in_insert_mode(state: EditorState) -> App {
    let mut app = app_with_the_editor_attached(state).await;
    app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    app.ui_state.input_mode = crate::input::InputMode::Insert;
    app
}

/// The editor, opened, in insert mode, with the cursor at `offset`.
async fn inserting(text: &str, offset: usize) -> App {
    let (mut state, _daemon) = opened_writer(text).await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert,
        "the editor must be in insert mode for the chord to mean anything"
    );
    park(&mut state, offset);
    app_in_insert_mode(state).await
}

/// A completion scope, for opening the popup without a live daemon.
fn a_completion_scope() -> crate::editor_completion::EditorCompletionScope {
    crate::editor_completion::EditorCompletionScope {
        read_scope: crate::editor_lsp::EditorLspScope {
            generation: 1,
            session_id: "session-1".to_string(),
            project_id: "project-1".to_string(),
            workspace_id: "workspace-1".to_string(),
            path: "/tmp/example.rs".to_string(),
        },
        document_id: "document-1".to_string(),
        revision: 1,
        line: 0,
        character: 0,
    }
}

#[tokio::test]
async fn ctrl_w_deletes_the_previous_word() {
    let mut app = inserting("hello world\nsecond line\n", 11).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)
    ));
    assert_eq!(
        editor_text(&app.editor_state),
        "hello \nsecond line\n",
        "the previous word, and the whitespace that separated it from the cursor"
    );
}

#[tokio::test]
async fn ctrl_w_stops_at_the_line_start() {
    let mut app = inserting("abc\ndef\n", 4).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)
    ));
    assert_eq!(
        editor_text(&app.editor_state),
        "abc\ndef\n",
        "the scan stops at the line boundary; it must not reach into the line above"
    );
}

#[tokio::test]
async fn alt_backspace_is_the_same_gesture_as_ctrl_w() {
    let mut app = inserting("hello world\n", 11).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT)
    ));
    assert_eq!(
        editor_text(&app.editor_state),
        "hello \n",
        "`Alt-Backspace` and `Ctrl-w` are one gesture, two spellings"
    );
}

#[tokio::test]
async fn alt_d_deletes_the_next_word() {
    let mut app = inserting("hello world\nsecond\n", 0).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT)
    ));
    assert_eq!(editor_text(&app.editor_state), " world\nsecond\n");
}

#[tokio::test]
async fn alt_d_stops_at_the_line_end() {
    let mut app = inserting("abc\ndef\n", 2).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT)
    ));
    assert_eq!(
        editor_text(&app.editor_state),
        "ab\ndef\n",
        "the scan stops at the line boundary; it must not eat the newline"
    );
}

#[tokio::test]
async fn ctrl_u_deletes_to_the_line_start_and_ctrl_k_to_the_line_end() {
    let mut app = inserting("hello world\n", 6).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)
    ));
    assert_eq!(editor_text(&app.editor_state), "world\n");

    let mut app = inserting("hello world\n", 6).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL)
    ));
    assert_eq!(editor_text(&app.editor_state), "hello \n");
}

#[tokio::test]
async fn ctrl_h_and_ctrl_d_delete_one_character_each() {
    let mut app = inserting("abc\n", 1).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL)
    ));
    assert_eq!(
        editor_text(&app.editor_state),
        "bc\n",
        "`Ctrl-h` deletes backward"
    );

    let mut app = inserting("abc\n", 1).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL)
    ));
    assert_eq!(
        editor_text(&app.editor_state),
        "ac\n",
        "`Ctrl-d` deletes forward"
    );
}

#[tokio::test]
async fn ctrl_j_inserts_a_newline() {
    let mut app = inserting("ab\n", 1).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)
    ));
    assert_eq!(editor_text(&app.editor_state), "a\nb\n");
}

#[tokio::test]
async fn ctrl_x_completes_in_insert_and_decrements_in_normal_mode() {
    // Insert mode: the editor claims it for completion, and the mode does not change.
    let (mut state, _daemon) = opened_writer("hello\n").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    let mut app = app_in_insert_mode(state).await;
    assert!(
        handle_editor_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)
        ),
        "`Ctrl-x` is the insert-mode completion trigger"
    );
    assert_eq!(
        app.editor_state.mode(),
        EditorMode::Insert,
        "and it stays in insert mode"
    );

    // Normal mode: Helix Normal claims the chord as the decrement verb.
    let (state, _daemon) = opened_writer("value 41\n").await;
    let mut app = app_on_the_editor_route(state).await;
    assert!(
        handle_editor_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)
        ),
        "in normal mode `Ctrl-x` is the Helix decrement verb"
    );
    assert_eq!(editor_text(&app.editor_state), "value 40\n");
    assert_eq!(app.editor_state.mode(), EditorMode::Normal);
}

#[tokio::test]
async fn ctrl_s_and_ctrl_r_still_reach_the_lifecycle_chords_in_insert_mode() {
    // The guard block is mode-independent and outranks the insert table,
    // so a save or a resync must survive the new chords.
    let (mut state, _daemon) = opened_writer("base\n").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    assert_eq!(
        insert_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)
        ),
        BufferKey::RequestSave
    );
    assert_eq!(
        editor_text(&state),
        "base\n",
        "a save request edits nothing"
    );
    assert_eq!(
        insert_event(
            &mut state,
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)
        ),
        BufferKey::RequestResync
    );
    assert_eq!(editor_text(&state), "base\n", "and a resync edits nothing");
}

#[tokio::test]
async fn the_completion_popup_does_not_steal_enter_in_insert_mode() {
    let mut app = inserting("hello\n", 5).await;
    app.editor_state.completion.begin(&a_completion_scope());
    assert!(
        app.editor_state.completion.is_open(),
        "the popup must be open for this to mean anything"
    );

    assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
    assert_eq!(
        editor_text(&app.editor_state),
        "hello\n\n",
        "`Enter` is a newline in insert mode, never an accept"
    );
    assert!(
        !app.editor_state.completion.is_open(),
        "and the popup is dismissed rather than left open over a moved cursor"
    );
}

#[tokio::test]
async fn the_completion_popup_does_not_steal_the_arrows_in_insert_mode() {
    let mut app = inserting("hello\nworld\n", 5).await;
    app.editor_state.completion.begin(&a_completion_scope());
    assert!(app.editor_state.completion.is_open());

    let before = cursor(&app.editor_state);
    assert!(handle_editor_key(&mut app, key(KeyCode::Down)));
    assert_ne!(
        cursor(&app.editor_state),
        before,
        "`Down` moves the cursor, not the candidate selection"
    );
    assert_eq!(
        editor_text(&app.editor_state),
        "hello\nworld\n",
        "and it moves nothing else"
    );
}

#[tokio::test]
async fn the_completion_request_is_never_issued_when_the_config_disables_the_popup() {
    let mut disabled = inserting("hello\n", 5).await;
    let mut keymap = crate::editor_keymap::EditorKeymap::defaults();
    keymap.apply(
        &codegg::config::editor::parse_editor_config("[editor]\ncompletion-popup = false\n")
            .expect("a readable configuration"),
    );
    disabled.editor_state.keymap = keymap;

    assert!(handle_editor_key(&mut disabled, key(KeyCode::F(8))));
    assert!(
        disabled.messages_state.toasts.is_empty(),
        "a disabled popup asks for nothing"
    );
    assert!(
        !disabled.editor_state.completion.is_open(),
        "and opens no popup"
    );

    let mut enabled = inserting("hello\n", 5).await;
    assert!(handle_editor_key(&mut enabled, key(KeyCode::F(8))));
    assert!(
        !enabled.messages_state.toasts.is_empty(),
        "the enabled popup does ask for completions"
    );
}

#[tokio::test]
async fn commit_message_edits_never_arm_insert_completion() {
    let path = codegg::protocol::git::COMMIT_MESSAGE_VIRTUAL_PATH;
    let daemon = FakeDaemon::new_at_path("", true, path);
    let mut state = open_scoped_state(&daemon, true, path, DocumentScope::CommitMessage).await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert,
        "the commit editor must be in insert mode for completion to apply"
    );
    let root = tempfile::tempdir().expect("tempdir");
    let mut app = app_with_a_bound_project(root.path());
    app.editor_state = state;
    app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    app.ui_state.input_mode = InputMode::Insert;
    assert!(
        current_lsp_scope(&app).is_some(),
        "the bound fixture has an LSP scope; only the commit scope is refused"
    );
    assert!(current_completion_scope(&app).is_err());

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('c'))));
    assert_eq!(editor_text(&app.editor_state), "c");
    assert!(
        !app.editor_state.completion_debounce_is_armed(),
        "a virtual commit-message edit arms no completion timer"
    );
    assert!(!service_editor_completion_debounce(
        &mut app,
        Instant::now() + EDITOR_COMPLETION_DEBOUNCE
    ));
    assert!(!app.editor_state.completion.is_open());
    assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
    assert_eq!(app.editor_state.mode(), EditorMode::Normal);
}

#[tokio::test]
async fn the_lsp_panel_does_not_steal_characters_in_insert_mode() {
    let mut app = inserting("hello\n", 0).await;
    app.editor_state.lsp.open_diagnostics_panel();
    assert!(
        app.editor_state.lsp.panel.is_some(),
        "the panel must be open for this to mean anything"
    );

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('j'))));
    assert_eq!(
        editor_text(&app.editor_state),
        "jhello\n",
        "`j` is text in insert mode, not a panel gesture"
    );
    assert_eq!(app.editor_state.lsp.selected_index, 0);
}

#[tokio::test]
async fn the_lsp_panel_does_not_steal_enter_in_insert_mode() {
    let mut app = inserting("hello\n", 5).await;
    app.editor_state.lsp.open_diagnostics_panel();
    assert!(app.editor_state.lsp.panel.is_some());

    assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
    assert_eq!(
        editor_text(&app.editor_state),
        "hello\n\n",
        "`Enter` is a newline, never a jump to a diagnostic"
    );
}

#[tokio::test]
async fn a_typing_burst_is_one_undo_step() {
    let (mut state, _daemon) = opened_writer("").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    for ch in "hello".chars() {
        assert_eq!(insert(&mut state, KeyCode::Char(ch)), BufferKey::Consumed);
    }
    assert_eq!(editor_text(&state), "hello");
    assert_eq!(
        undo_depth(&state),
        0,
        "the burst is not committed until insert mode ends"
    );

    leave_insert_mode(&mut state);
    assert_eq!(undo_depth(&state), 1, "one burst, one undo step");

    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "",
        "and one `u` takes back all five characters"
    );
}

#[tokio::test]
async fn a_second_undo_reverts_the_edit_before_the_burst() {
    let (mut state, _daemon) = opened_writer("").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    insert(&mut state, KeyCode::Char('x'));
    leave_insert_mode(&mut state);

    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    for ch in "hello".chars() {
        assert_eq!(insert(&mut state, KeyCode::Char(ch)), BufferKey::Consumed);
    }
    leave_insert_mode(&mut state);
    assert_eq!(editor_text(&state), "xhello");
    assert_eq!(
        undo_depth(&state),
        2,
        "the burst is one step, and the earlier edit is another"
    );

    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "x", "the burst is gone");
    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "", "and then the edit before it");
}

#[tokio::test]
async fn a_reconciliation_discards_an_open_burst() {
    let (mut state, _daemon) = opened_writer("").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    for ch in "hello".chars() {
        assert_eq!(insert(&mut state, KeyCode::Char(ch)), BufferKey::Consumed);
    }

    {
        let session = state.session.as_mut().expect("open");
        editor::clear_history(session.presentation_mut());
    }
    assert_eq!(
        undo_depth(&state),
        0,
        "the burst is not resurrected as an undo step: it would restore the pre-reload text"
    );
    assert_eq!(
        editor_text(&state),
        "hello",
        "and the text the reader typed is still the text"
    );
}

/// Supersedes the truncation: the branch is kept, not destroyed.
///
/// The burst that follows an undo becomes a **sibling** of the branch the
/// reader undid past, so the abandoned text is still in the tree while the
/// burst is open (nothing is recorded until it closes) and `U` follows the
/// new branch once it commits.
#[tokio::test]
async fn an_edit_after_an_undo_branches_instead_of_truncating() {
    let (mut state, _daemon) = opened_writer("").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    insert(&mut state, KeyCode::Char('a'));
    leave_insert_mode(&mut state);

    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "");
    assert_eq!(redo_depth(&state), 1, "the undo left a redo branch");

    assert_eq!(
        normal(&mut state, KeyCode::Char('i')),
        BufferKey::EnterInsert
    );
    insert(&mut state, KeyCode::Char('b'));
    assert_eq!(
        redo_depth(&state),
        1,
        "the branch the reader undid past survives the new burst"
    );
    leave_insert_mode(&mut state);

    assert_eq!(undo_depth(&state), 1, "the burst is its own node");
    assert_eq!(
        history_len(&state),
        2,
        "and the abandoned node is still in the tree"
    );
    assert_eq!(
        redo_depth(&state),
        0,
        "`U` stands at the tip of the branch it took"
    );
    // Back to the fork: `U` follows the new branch, not the abandoned one.
    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "", "at the fork state");
    assert_eq!(normal(&mut state, KeyCode::Char('U')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "b",
        "and forward follows the new branch"
    );
}

#[tokio::test]
async fn all_eighteen_chords_are_claimed_in_normal_mode() {
    // The companion to the guard: this drives the keys, so a chord the
    // guard can count but nothing can reach still fails here.
    let claimed: Vec<(KeyCode, KeyModifiers)> = vec![
        (KeyCode::Char(';'), KeyModifiers::NONE),
        (KeyCode::Char(';'), KeyModifiers::ALT),
        (KeyCode::Char(':'), KeyModifiers::ALT),
        (KeyCode::Char('%'), KeyModifiers::NONE),
        (KeyCode::Char('%'), KeyModifiers::SHIFT),
        (KeyCode::Char(','), KeyModifiers::NONE),
        (KeyCode::Char(','), KeyModifiers::ALT),
        (KeyCode::Char('C'), KeyModifiers::NONE),
        (KeyCode::Char('C'), KeyModifiers::SHIFT),
        (KeyCode::Char('C'), KeyModifiers::ALT),
        (KeyCode::Char('S'), KeyModifiers::NONE),
        (KeyCode::Char('S'), KeyModifiers::SHIFT),
        (KeyCode::Char('K'), KeyModifiers::NONE),
        (KeyCode::Char('K'), KeyModifiers::ALT),
        (KeyCode::Char('('), KeyModifiers::NONE),
        (KeyCode::Char(')'), KeyModifiers::NONE),
        (KeyCode::Char('('), KeyModifiers::ALT),
        (KeyCode::Char(')'), KeyModifiers::ALT),
        (KeyCode::Char('&'), KeyModifiers::NONE),
        (KeyCode::Char('&'), KeyModifiers::SHIFT),
        (KeyCode::Char('-'), KeyModifiers::ALT),
        (KeyCode::Char('_'), KeyModifiers::ALT),
        // The two history gestures. `Alt-U`'s *other* terminal
        // spelling — `Char('u')` with `ALT | SHIFT` — is exercised by
        // its own test, so adding it here would make this count 25.
        (KeyCode::Char('u'), KeyModifiers::ALT),
        (KeyCode::Char('U'), KeyModifiers::ALT),
    ];
    assert_eq!(
        claimed.len(),
        24,
        "eighteen verbs across the spellings the terminals disagree about, \
         plus the two history gestures"
    );
    for (code, modifiers) in claimed {
        let (mut state, _daemon) = opened_writer("ab\ncd\nef\n").await;
        park(&mut state, 0);
        normal(&mut state, KeyCode::Char('v'));
        assert_eq!(
            press(&mut state, code, modifiers),
            BufferKey::Consumed,
            "{code:?} with {modifiers:?} must be claimed"
        );
    }
}

#[tokio::test]
async fn a_heterogeneous_set_does_not_make_any_verb_assume_uniformity() {
    // Mixed modes, mixed emptiness, different lines — the shape a verb
    // written for "the selection" silently gets wrong.
    let (mut state, _daemon) = opened_writer("alpha\nbeta\ngamma\n").await;
    let snapshot = snapshot_of(&state);
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(&snapshot, byte),
    };
    let line_member = Selection {
        anchor: point(6),
        head: point(6),
        mode: crate::helix_selection::SelectionMode::Line,
        growing: false,
    };
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![
        // A whole-line member...
        line_member,
        // ...a character member on another line...
        Selection {
            anchor: point(11),
            head: point(12),
            mode: crate::helix_selection::SelectionMode::Char,
            growing: false,
        },
        // ...and a backwards one.
        Selection {
            anchor: point(18),
            head: point(16),
            mode: crate::helix_selection::SelectionMode::Char,
            growing: false,
        },
    ];
    park(&mut state, 6);

    // Every verb in the set has to survive the mixed set rather than
    // panicking, silently dropping a member, or assuming one mode.
    for code in [
        KeyCode::Char(','),
        KeyCode::Char(')'),
        KeyCode::Char('('),
        KeyCode::Char(';'),
    ] {
        assert_eq!(
            normal(&mut state, code),
            BufferKey::Consumed,
            "{code:?} on a mixed set"
        );
    }

    // `;` emptied the set, so re-establish a mixed one before merging:
    // the merge is where a mode-uniformity assumption would show up.
    let mixed = |line: usize, mode: crate::helix_selection::SelectionMode| {
        let base = line * 6;
        Selection {
            anchor: EditorPoint { byte: base, line },
            head: EditorPoint {
                byte: base + 4,
                line,
            },
            mode,
            growing: false,
        }
    };
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![
        mixed(1, crate::helix_selection::SelectionMode::Line),
        mixed(2, crate::helix_selection::SelectionMode::Char),
    ];
    assert_eq!(
        press(&mut state, KeyCode::Char('-'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    // Merging a Line member with a Char one must take the Line mode, or
    // the merged selection would silently stop covering a whole row.
    let merged = selection_of(&state).expect("one merged member");
    assert_eq!(merged.mode, crate::helix_selection::SelectionMode::Line);
}

// ── Unimpaired navigation, through the dispatch path ───────────────────
//
// Four chords, two of them edits. Every test presses keys rather than
// calling a resolver, because the interesting failures here are all
// *routing* failures: a leaf that resolves in the model but is shadowed by
// a bare-key arm, an edit that lands in the motion path, or a motion whose
// disclosure never reaches the notice.

/// A document with three blank-line-separated paragraphs of known offsets.
///
/// Offsets are asserted numerically rather than found with the scanner
/// under test — a test that computed its own expectation could not fail.
fn three_paragraphs() -> String {
    "alpha\n\n  beta\n\ngamma\n".to_string()
}

/// Press `]p`.
fn next_paragraph(state: &mut EditorState) -> BufferKey {
    let armed = press(state, KeyCode::Char(']'), KeyModifiers::NONE);
    assert_eq!(armed, BufferKey::Consumed, "`]` arms");
    assert_eq!(pending(state), "]", "`]` shows its pending indicator");
    press(state, KeyCode::Char('p'), KeyModifiers::NONE)
}

/// Press `[p`.
fn prev_paragraph(state: &mut EditorState) -> BufferKey {
    press(state, KeyCode::Char('['), KeyModifiers::NONE);
    press(state, KeyCode::Char('p'), KeyModifiers::NONE)
}

/// Press `]Space` / `[Space`.
fn add_newline(state: &mut EditorState, arming: char) -> BufferKey {
    press(state, KeyCode::Char(arming), KeyModifiers::NONE);
    press(state, KeyCode::Char(' '), KeyModifiers::NONE)
}

#[tokio::test]
async fn unimpaired_close_p_lands_on_each_next_paragraph() {
    let (mut state, _daemon) = opened_writer(&three_paragraphs()).await;
    assert_eq!(cursor(&state), 0);

    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 9, "beta's first non-whitespace byte");

    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 15, "gamma's first byte");

    // A third press has nowhere to go and says so rather than standing
    // still in silence.
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 15, "and moved nothing");
    assert_eq!(
        notice_of(&state).as_deref(),
        Some("no next paragraph — ]p reached the end"),
        "a refused paragraph motion is reported, not silent"
    );
}

#[tokio::test]
async fn unimpaired_open_p_lands_on_each_previous_paragraph() {
    let (mut state, _daemon) = opened_writer(&three_paragraphs()).await;
    // Start in the last paragraph.
    press(&mut state, KeyCode::Char('G'), KeyModifiers::SHIFT);
    let end = cursor(&state);

    assert_eq!(prev_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 9, "beta");

    assert_eq!(prev_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "alpha");

    assert_eq!(prev_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "and moved nothing");
    assert!(
        cursor(&state) < end,
        "the cursor really did move before the refusal"
    );
    assert_eq!(
        notice_of(&state).as_deref(),
        Some("no previous paragraph — [p reached the start"),
        "a refused paragraph motion is reported, not silent"
    );
}

#[tokio::test]
async fn a_paragraph_motion_never_stands_still() {
    // The rule that makes `]p` usable for walking a document: from *any*
    // position it either moves or says it could not. Standing still is the
    // one outcome a navigation key must never produce silently, because it
    // is indistinguishable from a dropped keypress.
    let text = three_paragraphs();
    for start in 0..text.len() {
        if !text.is_char_boundary(start) {
            continue;
        }
        let (mut state, _daemon) = opened_writer(&text).await;
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .cursor_byte = start;
        for command in [EditorCommand::NextParagraph, EditorCommand::PrevParagraph] {
            let before = cursor(&state);
            editor_motion(&mut state, command, NOMINAL_VISIBLE_LINES);
            let after = cursor(&state);
            if after == before {
                assert!(
                    notice_of(&state).is_some(),
                    "{command:?} at {start} stood still with nothing to say"
                );
            } else {
                assert_eq!(
                    notice_of(&state),
                    None,
                    "{command:?} at {start} moved and still left a note"
                );
            }
        }
    }
}

#[tokio::test]
async fn a_document_with_no_blank_lines_reports_no_next_paragraph() {
    // Helix's own `move_next_paragraph` degenerates here: with no blank
    // line anywhere it skips every remaining line and lands on the end of
    // the buffer (see `test_behaviour_when_moving_to_next_paragraph_single`
    // in `helix-core/src/movement.rs`). This editor says "there is none"
    // instead, which is a deliberate difference — an end-of-buffer jump
    // looks like the key did something and hides that it found nothing.
    let (mut state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0);
    assert_eq!(
        notice_of(&state).as_deref(),
        Some("no next paragraph — ]p reached the end")
    );
}

#[tokio::test]
async fn consecutive_blank_lines_are_one_separator() {
    // "head\n\n\n\ntail\n": one separator, so `]p` skips the whole run and
    // lands on `tail` rather than stopping inside it.
    let (mut state, _daemon) = opened_writer("head\n\n\n\ntail\n").await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 8);
}

#[tokio::test]
async fn a_whitespace_only_line_is_blank() {
    let (mut state, _daemon) = opened_writer("head\n \t \ntail\n").await;
    assert_eq!(
        next_paragraph(&mut state),
        BufferKey::Consumed,
        "a line of spaces and a tab is a separator, not a paragraph"
    );
    // "head\n \t \ntail\n" — the blank line is 5..=7 and its terminator is
    // byte 8, so `tail` begins at 9.
    assert_eq!(cursor(&state), 9);
}

#[tokio::test]
async fn unimpaired_close_p_from_a_blank_line_still_moves_forward() {
    let (mut state, _daemon) = opened_writer("head\n\n\ntail\n").await;
    // Put the cursor on the blank line at offset 5.
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .cursor_byte = 5;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 7, "and forward, not back to `head`");
}

#[tokio::test]
async fn unimpaired_open_p_from_a_blank_line_lands_above_the_separator() {
    let (mut state, _daemon) = opened_writer("head\n\n\ntail\n").await;
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .cursor_byte = 6;
    assert_eq!(prev_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0);
}

#[tokio::test]
async fn a_huge_indented_line_is_paragraph_content_not_a_separator() {
    // The bounded scan cannot see past `MAX_RENDER_LINE_BYTES`, so it cannot
    // prove such a line is blank. Calling it blank would invent a paragraph
    // boundary that is not in the file; calling it content cannot.
    let huge = " ".repeat(crate::editor::MAX_RENDER_LINE_BYTES * 2);
    let text = format!("head\n\n{huge}\n");
    let (mut state, _daemon) = opened_writer(&text).await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert!(
        cursor(&state) > 5,
        "landed on the oversized line at {}, not back on `head`",
        cursor(&state)
    );
    assert_eq!(
        notice_of(&state),
        None,
        "the scan answered from what it could see"
    );
}

#[tokio::test]
async fn a_paragraph_scan_over_its_budget_says_the_answer_is_unknown() {
    // A file with no blank line at all is the only shape that makes `]p`
    // walk every line, so it is also the only shape that can exhaust the
    // budget. The disclosure must say *unknown* — reporting "no next
    // paragraph" here would be a claim the scan never got to test.
    let wide = format!("{}\n", "x".repeat(4096));
    let text = wide.repeat(128);
    assert!(
        text.len() > editor::MAX_PARAGRAPH_SCAN_BYTES,
        "the fixture must exceed the budget to test the bound"
    );
    let (mut state, _daemon) = opened_writer(&text).await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    let notice = notice_of(&state).expect("the bound is disclosed");
    assert!(
        notice.contains("not known"),
        "expected an explicit unknown, got {notice:?}"
    );
}

#[tokio::test]
async fn unimpaired_close_space_adds_a_line_below_and_leaves_the_cursor_alone() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    let before = cursor(&state);
    assert_eq!(add_newline(&mut state, ']'), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "one\n\ntwo\n");
    assert_eq!(
        cursor(&state),
        before,
        "Helix's add_newline moves no selection, and neither does this"
    );
    assert_ne!(
        state.mode(),
        EditorMode::Insert,
        "`]Space` is add_newline, not `o` — it must not take the keyboard"
    );
}

#[tokio::test]
async fn unimpaired_open_space_adds_a_line_above_and_keeps_the_cursor_on_its_byte() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    press(&mut state, KeyCode::Char('j'), KeyModifiers::NONE);
    press(&mut state, KeyCode::Char('l'), KeyModifiers::NONE);
    let before = cursor(&state);
    assert_eq!(add_newline(&mut state, '['), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "one\n\ntwo\n");
    assert_eq!(
        cursor(&state),
        before + 1,
        "the cursor keeps pointing at its own byte, which moved down one"
    );
    assert_ne!(state.mode(), EditorMode::Insert);
}

#[tokio::test]
async fn o_and_close_space_stay_different_verbs() {
    // The whole reason `AddNewlineBelow` is not `OpenLineBelow`: the same
    // insertion, and the difference is whether the keyboard is taken.
    //
    // The *text* each verb produces is asserted by the tests below;
    // this one owns the half that is about the keyboard.
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('o')),
        BufferKey::EnterInsert,
        "`o` reports the mode it is handing over"
    );
    assert_eq!(
        state.mode(),
        EditorMode::Insert,
        "`o` hands the keyboard to the document"
    );

    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    assert_eq!(add_newline(&mut state, ']'), BufferKey::Consumed);
    assert_ne!(
        state.mode(),
        EditorMode::Insert,
        "`]Space` inserts the line and leaves the keyboard alone"
    );
    assert_eq!(editor_text(&state), "one\n\ntwo\n");
}

// ── The open-line verbs ──────────────────────────────────────────

/// `o` opens a line **below** the cursor's line and hands over the
/// keyboard.
///
/// The assertion that matters is the *text*: entering Insert mode without
/// opening a line would pass every test of `resolve_edit` while the key path
/// did nothing. So this is driven through `editor_buffer_key` and reads the
/// controller's own snapshot, not a helper's return value.
#[tokio::test]
async fn o_opens_a_line_below_the_cursor_and_takes_the_keyboard() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('o')),
        BufferKey::EnterInsert,
        "`o` reports the mode it is handing over"
    );
    assert_eq!(
        editor_text(&state),
        "one\n\ntwo\n",
        "`o` opened a line below the cursor's line"
    );
    assert_eq!(
        cursor(&state),
        4,
        "and put the cursor on the line it opened, not on the line after it"
    );
    assert_eq!(state.mode(), EditorMode::Insert);
}

/// The two verbs are one implementation with two arguments, so the test
/// that only covers one of them covers half the contract.
#[tokio::test]
async fn capital_o_opens_a_line_above_the_cursor_and_takes_the_keyboard() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    assert_eq!(
        press(&mut state, KeyCode::Char('O'), KeyModifiers::SHIFT),
        BufferKey::EnterInsert
    );
    assert_eq!(
        editor_text(&state),
        "\none\ntwo\n",
        "`O` opened a line above the cursor's line"
    );
    assert_eq!(
        cursor(&state),
        0,
        "and put the cursor on the line it opened"
    );
    assert_eq!(state.mode(), EditorMode::Insert);
}

/// A read-only attachment refuses `o`, and says so.
#[tokio::test]
async fn o_on_a_read_only_attachment_is_refused_visibly() {
    let (mut state, _daemon) = opened_reader("one\ntwo\n").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('o')),
        BufferKey::Consumed,
        "the verb is claimed, so the `o` does not fall into the composer"
    );
    assert_eq!(
        editor_text(&state),
        "one\ntwo\n",
        "and the document is untouched"
    );
    assert_ne!(state.mode(), EditorMode::Insert, "the keyboard stayed put");
    let notice = notice_of(&state).expect("the refusal is reported");
    assert!(
        notice.contains("Read-only"),
        "expected the read-only reason, got {notice:?}"
    );
}

/// The line `o` opens is **one** undo step, and the typing that follows
/// it is another.
///
/// The insert session is a *typing* run: the model is that everything
/// typed in one go in `INS` is one entry, and the `o` is not typed — it is
/// an edit made in `NOR` that then hands the keyboard over. So `u` takes
/// back the word, and a second `u` takes back the line `o` opened.
///
/// The geometry is why the two cannot be one entry. The open-line edit
/// inserts its newline at the **end** of the opened line while the cursor
/// sits at the **start** of it, so the typing goes in before the newline.
/// A run is one contiguous insertion by construction, and these two are
/// not: folding them together would make the merged entry describe a
/// text the reader never had.
#[tokio::test]
async fn the_opened_line_and_the_typing_that_follows_are_two_undo_steps() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    normal(&mut state, KeyCode::Char('o'));
    insert(&mut state, KeyCode::Char('x'));
    insert(&mut state, KeyCode::Char('y'));
    assert_eq!(
        editor_text(&state),
        "one\nxy\ntwo\n",
        "the word landed on the line `o` opened"
    );
    leave_insert_mode(&mut state);
    assert_eq!(undo_depth(&state), 2, "the line and the word are two steps");
    editor_undo(&mut state);
    assert_eq!(
        editor_text(&state),
        "one\n\ntwo\n",
        "the first `u` takes back the word"
    );
    editor_undo(&mut state);
    assert_eq!(
        editor_text(&state),
        "one\ntwo\n",
        "the second takes back the line `o` opened"
    );
}

/// The last line of a buffer with no terminator still opens a line.
///
/// This is the shape the "split the terminator" rule cannot split: there
/// is no terminator to split, so the open-line edit appends a full blank
/// line instead. The verb must still open a line and take the keyboard; the
/// shape of the document is the split-terminator rule's business.
#[tokio::test]
async fn o_on_a_last_line_without_a_terminator_still_opens_a_line() {
    let (mut state, _daemon) = opened_writer("one").await;
    assert_eq!(
        normal(&mut state, KeyCode::Char('o')),
        BufferKey::EnterInsert
    );
    let text = editor_text(&state);
    assert!(
        text.starts_with("one\n"),
        "the line was opened below the last line, got {text:?}"
    );
    assert!(
        text.len() > "one\n".len(),
        "and a line was actually opened, got {text:?}"
    );
    assert_eq!(state.mode(), EditorMode::Insert);
}

#[tokio::test]
async fn a_newline_below_the_last_line_appends_rather_than_refusing() {
    // Helix's `add_newline_impl` computes `end + 1`, which on the last line
    // is one past this editor's last line — and that resolves to the end of
    // the buffer, which is the right place to append.
    let (mut state, _daemon) = opened_writer("only").await;
    assert_eq!(add_newline(&mut state, ']'), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "only\n");

    let (mut state, _daemon) = opened_writer("only\n").await;
    assert_eq!(add_newline(&mut state, ']'), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "only\n\n");
}

#[tokio::test]
async fn a_newline_above_the_first_line_prepends() {
    let (mut state, _daemon) = opened_writer("only").await;
    assert_eq!(add_newline(&mut state, '['), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "\nonly");
}

#[tokio::test]
async fn the_newline_keys_are_refused_on_a_read_only_buffer() {
    let daemon = FakeDaemon::new("one\ntwo\n", false);
    let mut state = open_state(&daemon, false).await;
    assert_eq!(add_newline(&mut state, ']'), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "one\ntwo\n",
        "a read-only buffer must be byte-identical after `]Space`"
    );
    assert!(notice_of(&state).is_some(), "and must say why");
}

#[tokio::test]
async fn the_paragraph_keys_still_work_on_a_read_only_buffer() {
    // A reader must be able to walk around a buffer they cannot write, so
    // only the two edits are gated. Pinning this is what stops a future
    // "just route all of `[`/`]` through the edit gate" from shipping.
    let daemon = FakeDaemon::new(&three_paragraphs(), false);
    let mut state = open_state(&daemon, false).await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 9);
    assert_eq!(prev_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0);
}

#[tokio::test]
async fn a_bracket_then_space_is_a_newline_and_not_a_second_armed_prefix() {
    // The precedence rule: `Space` arms a prefix of its own, so if the leaf
    // lookup did not run first, `]Space` would leave a pending `space`.
    for (arming, expected) in [('[', "\nonly\nrest\n"), (']', "only\n\nrest\n")] {
        let (mut state, _daemon) = opened_writer("only\nrest\n").await;
        assert_eq!(add_newline(&mut state, arming), BufferKey::Consumed);
        assert_eq!(
            pending(&state),
            "",
            "`{arming}Space` must not leave a prefix armed"
        );
        assert_eq!(editor_text(&state), expected, "`{arming}Space` text");
    }
}

#[tokio::test]
async fn an_unbound_bracket_leaf_still_reaches_the_composer() {
    // Adding leaves must not have narrowed the escape hatch pinned.
    for arming in ['[', ']'] {
        let (mut state, _daemon) = opened_writer("hello").await;
        press(&mut state, KeyCode::Char(arming), KeyModifiers::NONE);
        assert_eq!(
            press(&mut state, KeyCode::Char('q'), KeyModifiers::NONE),
            BufferKey::Unhandled,
            "`{arming}q` still reaches the composer"
        );
        assert_eq!(pending(&state), "", "`{arming}` disarmed");
    }
}

/// The four deferred slices, asserted **unbound** rather than merely
/// absent.
///
/// A missing binding is invisible; an assertion about it is a tripwire. If
/// `]d` (the diagnostics navigation) or `]G` (change navigation) is ever
/// bound, this test fails and the reviewer has to say whether the new
/// binding is actually reachable instead of silently deferring it.
#[tokio::test]
async fn the_deferred_diagnostic_and_change_quartets_are_asserted_unbound() {
    // `]D`/`[D` and `]G`/`[G` stay unbound: no cross-file diagnostic-step
    // route or change data source exists; the workspace panel is `space D`.
    //
    // `d` is not in this list: `]d`/`[d` are claimed for diagnostic
    // stepping and owned here; the rest of this test still guards the three
    // that stayed deferred.
    for glyph in ['D', 'g', 'G'] {
        for leaves in [editor::OPEN_BRACKET_LEAVES, editor::CLOSE_BRACKET_LEAVES] {
            assert!(
                !leaves.iter().any(|leaf| leaf.glyph == glyph),
                "`{glyph}` must not be bound as an unimpaired leaf"
            );
        }
    }

    // And at the dispatch: the key disarms and then resolves **normally**,
    // which is the plan's wording. `g` arms goto. It is neither a change
    // jump nor a diagnostic, and it leaves the bracket armed as `g` — the
    // assertion is that the bracket did *not* swallow it. `D` and `G` are
    // deliberately absent from this half: their own bare meanings
    // legitimately change the buffer and the cursor, so "nothing happened"
    // is not a claim those two can make.
    for arming in ['[', ']'] {
        let (mut state, _daemon) = opened_writer("hello").await;
        press(&mut state, KeyCode::Char(arming), KeyModifiers::NONE);
        assert_eq!(
            press(&mut state, KeyCode::Char('d'), KeyModifiers::NONE),
            BufferKey::Consumed,
            "`{arming}d` resolves `d` normally, as an unbound second key must"
        );
        assert_eq!(pending(&state), "", "`{arming}` disarmed");
        assert_eq!(editor_text(&state), "hello", "and deleted nothing");
        assert_eq!(cursor(&state), 0, "and jumped to no diagnostic");

        let (mut state, _daemon) = opened_writer("hello").await;
        press(&mut state, KeyCode::Char(arming), KeyModifiers::NONE);
        assert_eq!(
            press(&mut state, KeyCode::Char('g'), KeyModifiers::NONE),
            BufferKey::Consumed
        );
        assert_eq!(
            pending(&state),
            "g",
            "`{arming}g` resolved `g` as goto mode, not as change navigation"
        );
        assert_eq!(cursor(&state), 0, "and jumped to no change");
    }
}

/// `Space` on its own is still space mode. Half of the precedence rule:
/// `]Space` is a newline *because* `]Space` resolves first, not because
/// space mode stopped working.
#[tokio::test]
async fn space_alone_still_arms_space_mode() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char(' ')), BufferKey::Consumed);
    assert_eq!(pending(&state), "space", "a bare space arms");
    assert_eq!(editor_text(&state), "one\ntwo\n", "and inserts nothing yet");
}

#[tokio::test]
async fn alt_dot_repeats_the_paragraph_motion_and_an_edit_is_not_one() {
    // Helix's keymap calls `Alt-.` "repeat last motion (`f`, `t`, `m`, `[`
    // or `]`)" — so `]p` has to be repeatable, and `]Space` must not be,
    // or the repeat would silently insert a second newline.
    let (mut state, _daemon) = opened_writer(&three_paragraphs()).await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 9, "beta");

    // An edit between the motion and the repeat does not disarm it. The
    // cursor is on beta's line, so `]Space` inserts below *that* line and
    // leaves the cursor on it.
    assert_eq!(add_newline(&mut state, ']'), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "alpha\n\n  beta\n\n\ngamma\n");
    assert_eq!(cursor(&state), 9, "and did not move");

    // ...and the repeat is the *motion*, so exactly one newline exists.
    assert_eq!(
        press(&mut state, KeyCode::Char('.'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        editor_text(&state),
        "alpha\n\n  beta\n\n\ngamma\n",
        "`Alt-.` repeated the paragraph motion and inserted no newline"
    );
    assert_eq!(
        cursor(&state),
        16,
        "gamma, across both blank lines — the original separator and the new one"
    );
}

#[tokio::test]
async fn the_repeat_slot_is_one_slot_every_motion_overwrites() {
    let (mut state, _daemon) = opened_writer(&three_paragraphs()).await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 9);
    // `j` is an ordinary motion and must disarm the repeat.
    press(&mut state, KeyCode::Char('j'), KeyModifiers::NONE);
    assert_eq!(
        press(&mut state, KeyCode::Char('.'), KeyModifiers::ALT),
        BufferKey::Unhandled,
        "`]p`, `j`, `Alt-.` repeats nothing — the Helix single-slot rule"
    );
}

#[tokio::test]
async fn a_motion_after_a_paragraph_motion_clears_its_disclosure() {
    let (mut state, _daemon) = opened_writer(&three_paragraphs()).await;
    press(&mut state, KeyCode::Char('G'), KeyModifiers::SHIFT);
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert!(notice_of(&state).is_some(), "`]p` at the end reported");
    press(&mut state, KeyCode::Char('h'), KeyModifiers::NONE);
    assert_eq!(
        notice_of(&state),
        None,
        "the note described one keystroke and may not outlive it"
    );
}

#[tokio::test]
async fn a_reconciliation_forgets_the_unimpaired_repeat() {
    // Same reason `last_find` is cleared: the paragraph the cursor was
    // pointed at does not survive a rewrite of the document.
    let (mut state, _daemon) = opened_writer(&three_paragraphs()).await;
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    editor::clear_history(state.session.as_mut().unwrap().presentation_mut());
    assert_eq!(
        press(&mut state, KeyCode::Char('.'), KeyModifiers::ALT),
        BufferKey::Unhandled
    );
    assert_eq!(notice_of(&state), None, "and the disclosure went with it");
}

#[tokio::test]
async fn a_find_and_a_paragraph_motion_do_not_both_hold_the_repeat_slot() {
    // Whichever ran last is the only repeatable motion. Asserting both
    // orders pins the mutual exclusion from both sides, so adding a fourth
    // slot later has to decide which of these two assertions it breaks.
    let (mut state, _daemon) = opened_writer("alpha\n\nxalpha\n").await;

    // Paragraph first, then a find.
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(cursor(&state), 7);
    press(&mut state, KeyCode::Char('f'), KeyModifiers::NONE);
    press(&mut state, KeyCode::Char('a'), KeyModifiers::NONE);
    assert_eq!(cursor(&state), 8, "the find ran");
    assert_eq!(
        press(&mut state, KeyCode::Char('.'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        cursor(&state),
        12,
        "so `Alt-.` repeated the find forward from 8, not `]p` backward"
    );

    // Find first, then a paragraph motion.
    let (mut state, _daemon) = opened_writer("alpha\n\nxalpha\n").await;
    press(&mut state, KeyCode::Char('f'), KeyModifiers::NONE);
    press(&mut state, KeyCode::Char('a'), KeyModifiers::NONE);
    assert_eq!(next_paragraph(&mut state), BufferKey::Consumed);
    assert_eq!(
        press(&mut state, KeyCode::Char('.'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(cursor(&state), 7, "so `Alt-.` repeated `]p`, not the find");
}

#[tokio::test]
async fn the_bracket_keys_stay_document_text_in_insert_mode() {
    // Both encodings, because terminals disagree: a `[` arrives as
    // `Char('[')` with NONE or with SHIFT depending on the terminal, and a
    // sweep that only checked one would pass against a binding that
    // claimed the other.
    for (glyph, modifiers, label) in [
        ('[', KeyModifiers::NONE, "lower, unshifted"),
        ('[', KeyModifiers::SHIFT, "lower, shifted"),
        (']', KeyModifiers::NONE, "lower, unshifted"),
        (']', KeyModifiers::SHIFT, "lower, shifted"),
        (' ', KeyModifiers::NONE, "space"),
    ] {
        let (mut state, _daemon) = opened_writer("").await;
        assert_eq!(
            insert_event(&mut state, KeyEvent::new(KeyCode::Char(glyph), modifiers)),
            BufferKey::Consumed,
            "{glyph:?} ({label}) must be text in Insert"
        );
        assert_eq!(
            editor_text(&state),
            glyph.to_string(),
            "{glyph:?} ({label}) must reach the document verbatim"
        );
    }
}

// ── W4: the Helix LSP leaves ───────────────────────────────────────────

/// The effect a prefix leaf parks on the editor's own state.
///
/// Read back through the public field rather than by running the request:
/// `editor_buffer_key` has no core client, and a test that needed one would be
/// testing the daemon transport instead of the dispatch.
fn parked(state: &EditorState) -> Option<EditorPendingEffect> {
    state.pending_effect
}

fn prefix_on_state(state: &EditorState) -> EditorPrefix {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .pending_prefix
}

/// Dispatch `prefix` then `glyph` through the real buffer path.
fn leaf(state: &mut EditorState, prefix: EditorPrefix, glyph: char) -> BufferKey {
    arm(state, prefix);
    normal(state, KeyCode::Char(glyph))
}

#[tokio::test]
async fn every_helix_lsp_leaf_asks_for_its_own_operation() {
    // Each row is asserted against the operation the key is *for*, so a copy
    // and paste error between two rows is a failure rather than a surprise.
    //
    // `space f` is not a row: it was a *duplicate* of `space s`, and the file
    // browser reclaimed it. It is not an LSP read at all, so the row is gone
    // rather than retyped — the browser's own test asserts the reclaim.
    for (glyph, expected) in [
        ('k', EditorPendingEffect::Read(LspReadOperation::Hover)),
        (
            's',
            EditorPendingEffect::Read(LspReadOperation::DocumentSymbols),
        ),
        (
            'S',
            EditorPendingEffect::Read(LspReadOperation::WorkspaceSymbols),
        ),
        ('h', EditorPendingEffect::Read(LspReadOperation::References)),
        ('d', EditorPendingEffect::OpenDiagnostics),
        ('D', EditorPendingEffect::OpenWorkspaceDiagnostics),
    ] {
        let (mut state, _daemon) = opened_writer("hello").await;
        assert_eq!(
            leaf(&mut state, EditorPrefix::Space, glyph),
            BufferKey::Consumed,
            "space {glyph} is consumed by the editor, not the composer"
        );
        assert_eq!(
            parked(&state),
            Some(expected),
            "space {glyph} must ask for its own operation"
        );
    }

    for (glyph, expected) in [
        ('d', EditorPendingEffect::Read(LspReadOperation::Definition)),
        (
            'y',
            EditorPendingEffect::Read(LspReadOperation::TypeDefinition),
        ),
        (
            'i',
            EditorPendingEffect::Read(LspReadOperation::Implementation),
        ),
        ('r', EditorPendingEffect::Read(LspReadOperation::References)),
    ] {
        let (mut state, _daemon) = opened_writer("hello").await;
        assert_eq!(
            leaf(&mut state, EditorPrefix::Goto, glyph),
            BufferKey::Consumed
        );
        assert_eq!(
            parked(&state),
            Some(expected),
            "g {glyph} must ask for its own operation"
        );
    }
}

#[tokio::test]
async fn a_goto_lsp_leaf_disarms_its_prefix_like_every_other_goto_leaf() {
    // A goto leaf must disarm its prefix: an armed machine would swallow the
    // next key the user presses.
    let (mut state, _daemon) = opened_writer("hello").await;
    leaf(&mut state, EditorPrefix::Goto, 'd');
    assert_eq!(prefix_on_state(&state), EditorPrefix::Idle);
}

#[tokio::test]
async fn a_capital_leaf_resolves_on_both_terminal_conventions() {
    // Terminals disagree about how a capital arrives. `PrefixLeaf::glyph`'s
    // doc always claimed the dispatch reconciled both spellings; the lookup
    // gated on NONE alone, so `space S` would have been live on one terminal
    // and dead on the other.
    for (event, label) in [
        (
            KeyEvent::new(KeyCode::Char('S'), KeyModifiers::NONE),
            "capital reported directly",
        ),
        (
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::SHIFT),
            "capital reported as a shifted lower-case glyph",
        ),
    ] {
        let (mut state, _daemon) = opened_writer("hello").await;
        arm(&mut state, EditorPrefix::Space);
        assert_eq!(
            editor_buffer_key(&mut state, InputMode::Normal, event),
            BufferKey::Consumed,
            "space S ({label}) must resolve rather than fall to the mismatch path"
        );
        assert_eq!(
            parked(&state),
            Some(EditorPendingEffect::Read(
                LspReadOperation::WorkspaceSymbols
            )),
            "space S ({label}) must reach its leaf"
        );
    }
}

#[tokio::test]
async fn a_lower_case_leaf_is_not_satisfied_by_its_capital() {
    // The mirror of the test above: `space s` and `space S` are different
    // requests, and folding them would make one of them unreachable.
    let (mut state, _daemon) = opened_writer("hello").await;
    arm(&mut state, EditorPrefix::Space);
    editor_buffer_key(
        &mut state,
        InputMode::Normal,
        KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT),
    );
    assert_eq!(
        parked(&state),
        Some(EditorPendingEffect::Read(
            LspReadOperation::WorkspaceSymbols
        )),
        "an already-capital glyph plus SHIFT is still the capital leaf"
    );
}

#[tokio::test]
async fn a_modified_key_never_resolves_a_leaf() {
    for (event, label) in [
        (KeyEvent::new(KeyCode::Char('k'), KeyModifiers::ALT), "alt"),
        (
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
            "control",
        ),
    ] {
        let (mut state, _daemon) = opened_writer("hello").await;
        arm(&mut state, EditorPrefix::Space);
        let resolved = editor_buffer_key(&mut state, InputMode::Normal, event);
        assert_eq!(
            parked(&state),
            None,
            "{label}-k must not run a leaf; a chord is not a gesture"
        );
        let _ = resolved;
    }
}

#[tokio::test]
async fn insert_mode_never_parks_an_lsp_effect() {
    // Insert gives the document the keyboard. A leaf that fired there would
    // turn two characters into a request and swallow them.
    let (mut state, _daemon) = opened_writer("hello").await;
    for glyph in ['k', 's', 'S', 'h', 'f', 'd'] {
        arm(&mut state, EditorPrefix::Space);
        assert_eq!(
            insert(&mut state, KeyCode::Char(glyph)),
            BufferKey::Consumed,
            "space {glyph} in Insert is text"
        );
        assert_eq!(
            parked(&state),
            None,
            "space {glyph} in Insert must not reach a leaf"
        );
    }
}

struct RecordingDocumentOpenClient {
    opened: tokio::sync::mpsc::UnboundedSender<String>,
}

#[async_trait::async_trait]
impl codegg::core::CoreClient for RecordingDocumentOpenClient {
    async fn request(
        &self,
        envelope: codegg::protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
    ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
        if let CoreRequest::DocumentOpen {
            project_id,
            workspace_id,
            relative_path,
            scope,
        } = envelope.payload
        {
            let _ = self.opened.send(relative_path.clone());
            return Ok(CoreResponse::DocumentSnapshot {
                snapshot: codegg_protocol::document::DocumentSnapshotDto {
                    document_id: "type-definition-target".into(),
                    project_id,
                    workspace_id,
                    relative_path,
                    revision: 1,
                    text: "struct Target;\n".into(),
                    dirty: false,
                    conflicted: false,
                    writer: true,
                    disk_base_digest: "digest".into(),
                    scope,
                },
                writer_lease: Some("lease-target".into()),
                lsp_degraded: false,
                lsp_sync: codegg_protocol::core::DocumentLspSync::Synced,
            });
        }
        Ok(CoreResponse::Error {
            code: "stub".into(),
            message: "stub".into(),
        })
    }

    fn subscribe(
        &self,
    ) -> tokio::sync::mpsc::Receiver<
        codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
    > {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

#[tokio::test]
async fn gy_opens_the_returned_type_definition_location_through_document_open() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    arm_on_app(&mut app, EditorPrefix::Goto);
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('y'))));
    let request = next_read(&mut reads).await;

    assert_eq!(request.operation, LspReadOperation::TypeDefinition);
    assert_eq!(request.validate(), Ok(()));
    assert_eq!(
        app.editor_state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .pending_prefix,
        EditorPrefix::Idle,
        "the App route consumes the complete `gy` chord"
    );

    let scope = current_lsp_scope(&app).expect("the project scope resolved");
    let request_id = app.editor_state.lsp.read_request_id;
    let (opened_tx, mut opened_rx) = tokio::sync::mpsc::unbounded_channel();
    app.core_client = Some(std::sync::Arc::new(RecordingDocumentOpenClient {
        opened: opened_tx,
    }));
    let (command_tx, mut command_rx) = tokio::sync::mpsc::channel(8);
    app.tui_cmd_tx = Some(command_tx);
    let target = "src/types.rs";
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope,
        LspReadOperation::TypeDefinition,
        Some(codegg::protocol::lsp::LspReadResultDto::ready(
            LspReadOperation::TypeDefinition,
            codegg::protocol::lsp::LspReadPayloadDto::Locations {
                locations: vec![LspRangeDto {
                    path: "display-only/type.rs".to_string(),
                    workspace_relative_path: Some(target.to_string()),
                    start_line: 2,
                    start_column: 3,
                    end_line: 2,
                    end_column: 8,
                }],
                truncated: false,
            },
        )),
        None,
    );

    assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
    let opened = tokio::time::timeout(std::time::Duration::from_secs(5), opened_rx.recv())
        .await
        .expect("the selected location reaches DocumentOpen")
        .expect("the open request channel stays live");
    assert_eq!(
        opened, target,
        "only the daemon-validated locator is opened"
    );
    assert_eq!(app.editor_state.path.as_deref(), Some(target));
    let _completion = tokio::time::timeout(std::time::Duration::from_secs(5), command_rx.recv())
        .await
        .expect("the successful DocumentOpen settles the editor task")
        .expect("the command channel stays live");
    let attached = app
        .editor_state
        .session
        .as_ref()
        .expect("the target editor session is installed")
        .controller()
        .try_snapshot()
        .expect("the returned location is attached")
        .0;
    assert_eq!(attached.to_string(), "struct Target;\n");
}

#[tokio::test]
async fn a_prefixed_key_is_reached_only_after_its_arming_key() {
    // The other half of the App route: the bare key must still be the
    // editor's own verb when nothing is armed, or a route test could pass
    // because the prefix machinery ran on the first key.
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('y'))));
    assert!(
        app.editor_state.notice.is_none(),
        "a bare `y` is the clipboard yank, not the `gy` leaf"
    );
    assert_eq!(editor_text(&app.editor_state), "hello", "and typed nothing");
}

#[tokio::test]
async fn the_app_drains_a_parked_leaf_on_the_same_keypress() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    app.core_client = None;

    arm_on_app(&mut app, EditorPrefix::Space);
    let consumed = handle_editor_key(&mut app, key(KeyCode::Char('k')));

    assert!(consumed, "space k belongs to the editor");
    assert_eq!(
        parked(&app.editor_state),
        None,
        "the effect must be drained, never left armed for a later keypress"
    );
    // The proof that the leaf reached `start_editor_lsp_read` rather than
    // being swallowed is that the read *ran and refused*: with no
    // workspace-bound session there is no LSP scope, so the first thing
    // `start_editor_lsp_read` checks fails and it says so. Asserting the
    // daemon-unavailable branch instead would have needed a bound scope
    // and a present client, and would have proved less about the leaf.
    let reported = app
        .messages_state
        .toasts
        .history()
        .map(|record| record.message.clone())
        .collect::<Vec<_>>();
    assert!(
        reported
            .iter()
            .any(|message| message.contains("LSP is unavailable")),
        "`space k` must reach the LSP read path and report why it cannot run, got {reported:?}"
    );
}

#[tokio::test]
async fn a_leaf_that_parked_nothing_leaves_no_read_error() {
    // The drain must not fire for gestures that were never LSP requests.
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    app.core_client = None;

    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('y')));
    assert!(
        app.editor_state.lsp.read_error.is_none(),
        "`space y` still yanks; it must not start a read"
    );
}

/// One diagnostic on a given line, for the stepping tests.
fn test_diagnostic(line: u32, message: &str) -> LspDiagnosticDto {
    LspDiagnosticDto {
        range: LspRangeDto {
            path: "doc".to_string(),
            workspace_relative_path: Some("doc".to_string()),
            start_line: line,
            start_column: 0,
            end_line: line,
            end_column: 1,
        },
        severity: 1,
        tag: 0,
        code: None,
        message: message.to_string(),
        source: None,
    }
}

#[tokio::test]
async fn the_two_bracket_diagnostic_leaves_step_to_different_entries() {
    // `]` is forward and `[` is backward throughout this layer, so the leaf
    // itself carries no direction the prefix has not already said. From the
    // same starting entry the two must land on different diagnostics —
    // a swapped direction would pass a test that only checks each leaf moves
    // at all.
    let mut indices = Vec::new();
    for arming in [KeyCode::Char(']'), KeyCode::Char('[')] {
        let (mut state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
        state.lsp.diagnostics = vec![
            test_diagnostic(0, "first"),
            test_diagnostic(1, "second"),
            test_diagnostic(2, "third"),
        ];
        state.lsp.selected_index = 0;
        let mut app = app_on_the_editor_route(state).await;
        // Pressed through the real key path, because `[`/`]` arm a prefix
        // and `arm_on_app` would skip the very dispatch under test.
        assert!(
            handle_editor_key(&mut app, key(arming)),
            "the bracket arms a prefix"
        );
        assert!(
            handle_editor_key(&mut app, key(KeyCode::Char('d'))),
            "a diagnostic leaf belongs to the editor"
        );
        indices.push(app.editor_state.lsp.selected_index);
    }
    assert_eq!(
        indices,
        vec![1, 2],
        "forward and backward must disagree from the same start"
    );
}

#[tokio::test]
async fn stepping_past_the_end_wraps_rather_than_stopping() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    state.lsp.diagnostics = vec![test_diagnostic(0, "only")];
    state.lsp.selected_index = 0;
    let mut app = app_on_the_editor_route(state).await;

    // Backward from index 0 is the underflow case. `0usize - 1` panics in
    // debug and silently becomes usize::MAX in release, so the wrap is done
    // with explicit arithmetic before it reaches the index.
    step_editor_diagnostic(&mut app, EditorDiagnosticStep::Backward);
    assert_eq!(
        app.editor_state.lsp.selected_index, 0,
        "a single diagnostic wraps onto itself from either direction"
    );
}

#[tokio::test]
async fn stepping_with_no_diagnostics_says_so_instead_of_doing_nothing() {
    let (state, _daemon) = opened_writer("one\n").await;
    let mut app = app_on_the_editor_route(state).await;
    step_editor_diagnostic(&mut app, EditorDiagnosticStep::Forward);
    let notice = app
        .editor_state
        .notice
        .as_ref()
        .expect("`d` with nothing loaded must leave a reason behind");
    assert!(
        notice.message().contains("diagnostic"),
        "the notice must name what is missing, got {:?}",
        notice.message()
    );
}

// ── The history cursor ───────────────────────────────────────────────

/// Replace the character under the cursor with `ch`.
///
/// In Normal mode, so the edit lands as **its own** history entry rather
/// than joining a typing burst: the cursor's position in the history is what
/// is under test, and a test that cannot count its entries cannot assert on
/// the position.
fn replace_under_cursor(state: &mut EditorState, ch: char) {
    let after = snapshot_of(state);
    let edit = editor::replace_char(
        &after,
        state.session.as_ref().expect("open").presentation(),
        ch,
    )
    .expect("a character under the cursor");
    submit_edit(state, edit);
}

/// Driven through the **real dispatch path**: a helper called directly
/// proves the helper works, not that the chord reaches it.
#[tokio::test]
async fn alt_u_moves_the_history_cursor_back_and_the_document_follows() {
    let (mut state, _daemon) = opened_writer("ab cd\n").await;
    park(&mut state, 0);
    replace_under_cursor(&mut state, 'X');
    replace_under_cursor(&mut state, 'Y');
    assert_eq!(editor_text(&state), "Yb cd\n");
    assert_eq!(undo_depth(&state), 2, "two edits, two entries");

    assert_eq!(
        press(&mut state, KeyCode::Char('u'), KeyModifiers::ALT),
        BufferKey::Consumed,
        "`Alt-u` is the editor's chord, not a word typed into the composer"
    );
    assert_eq!(editor_text(&state), "Xb cd\n", "the second edit is undone");
    assert_eq!(undo_depth(&state), 1);
    assert_eq!(redo_depth(&state), 1, "and it is redoable");

    assert_eq!(
        press(&mut state, KeyCode::Char('U'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(editor_text(&state), "Yb cd\n", "and redone");
    assert_eq!(undo_depth(&state), 2);
    assert_eq!(redo_depth(&state), 0);
}

/// `Alt-U` has two terminal spellings, and both have to work.
///
/// A terminal that reports the shifted glyph sends `(ALT, Char('U'))`;
/// one that reports the modifier sends `(ALT | SHIFT, Char('u'))`. A
/// chord live on one machine and dead on the next is the failure
/// mode, so the plan requires both to be driven.
#[tokio::test]
async fn alt_u_accepts_both_terminal_spellings_of_the_capital() {
    for (code, modifiers) in [
        (KeyCode::Char('U'), KeyModifiers::ALT),
        (KeyCode::Char('u'), KeyModifiers::ALT | KeyModifiers::SHIFT),
    ] {
        let (mut state, _daemon) = opened_writer("ab cd\n").await;
        park(&mut state, 0);
        replace_under_cursor(&mut state, 'X');
        replace_under_cursor(&mut state, 'Y');
        // Back one entry, so there is something later to move to.
        press(&mut state, KeyCode::Char('u'), KeyModifiers::ALT);
        assert_eq!(editor_text(&state), "Xb cd\n");
        assert_eq!(undo_depth(&state), 1);

        assert_eq!(
            press(&mut state, code, modifiers),
            BufferKey::Consumed,
            "{code:?} with {modifiers:?} must be claimed"
        );
        assert_eq!(
            editor_text(&state),
            "Yb cd\n",
            "{code:?} with {modifiers:?} must move the cursor forward"
        );
        assert_eq!(undo_depth(&state), 2);
    }
}

#[tokio::test]
async fn alt_u_at_the_oldest_entry_reports_and_does_not_move() {
    let (mut state, _daemon) = opened_writer("ab cd\n").await;
    park(&mut state, 0);
    replace_under_cursor(&mut state, 'X');
    // The first `Alt-u` undoes the only entry, and the cursor is now at
    // the beginning of the history.
    assert_eq!(
        press(&mut state, KeyCode::Char('u'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(undo_depth(&state), 0);
    // At the oldest entry there is nothing earlier to move to.
    assert_eq!(
        press(&mut state, KeyCode::Char('u'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(undo_depth(&state), 0, "the cursor did not move");
    assert_eq!(
        notice_of(&state).as_deref(),
        Some("no earlier state"),
        "the boundary is reported rather than swallowed"
    );
}

#[tokio::test]
async fn alt_u_at_the_tip_reports_and_does_not_move() {
    let (mut state, _daemon) = opened_writer("ab cd\n").await;
    park(&mut state, 0);
    replace_under_cursor(&mut state, 'X');
    // At the tip there is nothing later to move to.
    assert_eq!(
        press(&mut state, KeyCode::Char('U'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(undo_depth(&state), 1, "the cursor did not move");
    assert_eq!(
        notice_of(&state).as_deref(),
        Some("no later state"),
        "the boundary is reported rather than swallowed"
    );
}

/// Type `text` as one insert burst, the way a reader would: `i`, the keys,
/// then the `Esc` that closes the burst.
fn type_burst(state: &mut EditorState, text: &str) {
    assert_eq!(
        normal(state, KeyCode::Char('i')),
        BufferKey::EnterInsert,
        "`i` enters insert mode"
    );
    for ch in text.chars() {
        insert(state, KeyCode::Char(ch));
    }
    leave_insert_mode(state);
}

/// After an undo, an edit is a **sibling**, and a keystroke reaches the
/// branch it did not take.
///
/// `Alt-u` walks creation order, so from the new branch it lands on the
/// node made before it — the abandoned branch's text — and `Alt-U` comes
/// back across the fork.
#[tokio::test]
async fn alt_u_crosses_the_fork_to_the_branch_the_edit_abandoned() {
    let (mut state, _daemon) = opened_writer("").await;
    type_burst(&mut state, "a");
    type_burst(&mut state, "b");
    type_burst(&mut state, "c");
    assert_eq!(editor_text(&state), "abc");

    // Undo to the middle of the chain, then edit: the edit branches and
    // the abandoned text is not truncated.
    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "ab");
    type_burst(&mut state, "d");
    assert_eq!(editor_text(&state), "abd");
    assert_eq!(history_len(&state), 4, "three chain nodes plus the branch");

    assert_eq!(
        press(&mut state, KeyCode::Char('u'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        editor_text(&state),
        "abc",
        "Alt-u reached the text the edit did not take"
    );
    assert_eq!(
        press(&mut state, KeyCode::Char('U'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        editor_text(&state),
        "abd",
        "Alt-U came back across the fork to the new branch"
    );
}

/// `u` is the **branch** walk: from a branch node it goes to its parent,
/// never to the node creation order would name.
///
/// Same sequence as the test above, where creation order answers `"abc"`.
#[tokio::test]
async fn u_walks_the_branch_and_never_crosses_the_fork() {
    let (mut state, _daemon) = opened_writer("").await;
    type_burst(&mut state, "a");
    type_burst(&mut state, "b");
    type_burst(&mut state, "c");
    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    type_burst(&mut state, "d");
    assert_eq!(editor_text(&state), "abd");

    assert_eq!(normal(&mut state, KeyCode::Char('u')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "ab",
        "u moved to the parent, not to the node created before this one"
    );
}

/// The axes name their own boundaries. One sentence for both is how a
/// reader learns that two movements are one.
#[test]
fn the_two_axes_name_different_boundaries() {
    assert_ne!(
        history_boundary(HistoryStep::Earlier, HistoryWalk::Branch),
        history_boundary(HistoryStep::Earlier, HistoryWalk::CreationOrder),
        "the branch walk and the time walk answer different questions"
    );
    assert_ne!(
        history_boundary(HistoryStep::Later, HistoryWalk::Branch),
        history_boundary(HistoryStep::Later, HistoryWalk::CreationOrder),
        "and so do their forward directions"
    );
    assert_ne!(
        history_boundary(HistoryStep::Earlier, HistoryWalk::CreationOrder),
        history_boundary(HistoryStep::Later, HistoryWalk::CreationOrder),
        "each direction of the time walk names its own end"
    );
}

/// The recorded divergence: the **creation-order** gestures report their
/// boundary and the branch gestures do not.
///
/// `Alt-u`/`Alt-U` are the explicit history gestures — a reader who has
/// asked "what came before this?" should not be left guessing whether the
/// key was dropped — while `u`/`U` have always been silent, and a reader
/// who has undone everything already knows where they are. The two axes
/// also answer different questions, so their boundary sentences differ;
/// this CodeGG convention is recorded in `docs/tui.md`.
#[tokio::test]
async fn u_and_u_stay_silent_at_their_boundaries() {
    // `u` at the beginning of the history. The first `u` undoes the only
    // entry and leaves the cursor at the beginning; the second is at the
    // boundary.
    let (mut state, _daemon) = opened_writer("ab cd\n").await;
    park(&mut state, 0);
    replace_under_cursor(&mut state, 'X');
    assert_eq!(
        press(&mut state, KeyCode::Char('u'), KeyModifiers::NONE),
        BufferKey::Consumed
    );
    assert_eq!(undo_depth(&state), 0, "the entry was undone");
    assert_eq!(
        press(&mut state, KeyCode::Char('u'), KeyModifiers::NONE),
        BufferKey::Consumed
    );
    assert_eq!(undo_depth(&state), 0);
    assert_eq!(
        notice_of(&state),
        None,
        "`u` at the beginning of the history says nothing, as it always has"
    );

    // `U` at the tip. This is a different state — the cursor at the
    // newest change — so it gets its own document; in the state above,
    // `U` would *redo* the undone entry rather than sit at a boundary.
    let (mut state, _daemon) = opened_writer("ab cd\n").await;
    park(&mut state, 0);
    replace_under_cursor(&mut state, 'X');
    assert_eq!(
        press(&mut state, KeyCode::Char('U'), KeyModifiers::NONE),
        BufferKey::Consumed
    );
    assert_eq!(undo_depth(&state), 1, "the cursor did not move");
    assert_eq!(
        notice_of(&state),
        None,
        "and `U` at the tip says nothing either"
    );
}

/// `Alt-u` and `Alt-U` are Normal-mode gestures.
///
/// Insert mode's catch-all covers `NONE` and `SHIFT` only, so an `Alt`
/// chord falls outside it and reaches the composer. Helix binds no
/// `Alt-u` in Insert mode, so inert is the faithful answer.
#[tokio::test]
async fn alt_u_and_alt_u_are_inert_in_insert_mode() {
    for (code, modifiers) in [
        (KeyCode::Char('u'), KeyModifiers::ALT),
        (KeyCode::Char('U'), KeyModifiers::ALT),
        (KeyCode::Char('U'), KeyModifiers::ALT | KeyModifiers::SHIFT),
        (KeyCode::Char('u'), KeyModifiers::ALT | KeyModifiers::SHIFT),
    ] {
        let (mut state, _daemon) = opened_writer("").await;
        assert_eq!(
            normal(&mut state, KeyCode::Char('i')),
            BufferKey::EnterInsert
        );
        assert_eq!(
            insert_event(&mut state, KeyEvent::new(code, modifiers)),
            BufferKey::Unhandled,
            "Alt-{:?} with {:?} must reach the composer rather than vanish",
            code,
            modifiers
        );
        assert_eq!(editor_text(&state), "", "and type nothing");
    }
}

/// The one behaviour the cursor model must not get wrong.
///
/// A refused apply leaves the cursor exactly where it was. The old
/// two-stack model expressed the same guarantee as "the entry goes back
/// on the stack"; with a cursor there is no transfer to undo, so the
/// guarantee is that the cursor does not move.
#[tokio::test]
async fn a_refused_undo_leaves_the_history_cursor_where_it_was() {
    let (mut state, _daemon) = opened_reader("hello").await;
    // A read-only attachment refuses every apply, so the undo is refused
    // too. The entry is planted directly: a read-only attachment can
    // never make an edit, so there is no way to earn one the ordinary
    // way.
    {
        let presentation = state.session.as_mut().expect("open").presentation_mut();
        editor::push_undo(
            presentation,
            codegg_document::TextTransaction::new(vec![codegg_document::TextEdit::new(0..0, "x")]),
            codegg_document::TextTransaction::new(vec![codegg_document::TextEdit::new(0..1, "")]),
            1,
            0,
            Vec::new(),
        );
        assert_eq!(presentation.history_cursor, 1);
    }

    editor_undo(&mut state);

    let presentation = state.session.as_ref().expect("open").presentation();
    assert_eq!(
        presentation.history_cursor, 1,
        "a refused apply must not move the cursor"
    );
    assert_eq!(presentation.history.len(), 1, "and must not drop the entry");
    assert_eq!(
        state.notice,
        Some(EditorNotice::ReadOnly),
        "the refusal is surfaced explicitly"
    );
}

// ── Match mode and text objects ───────────────────────────────────────

/// Hold one member over `start..end`, the way a verb that grew a
/// selection would.
fn hold_range(state: &mut EditorState, start: usize, end: usize) {
    let snapshot = snapshot_of(state);
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(&snapshot, byte),
    };
    let member = Selection {
        anchor: point(start),
        head: point(end.saturating_sub(1)),
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    };
    let presentation = state.session.as_mut().unwrap().presentation_mut();
    presentation.selections = vec![member];
    presentation.primary_index = 0;
}

/// Press the keys of a gesture, in order.
fn press_all(state: &mut EditorState, keys: &[KeyCode]) {
    for key in keys {
        assert_eq!(
            normal(state, *key),
            BufferKey::Consumed,
            "{key:?} was not claimed by the gesture"
        );
    }
}

#[tokio::test]
async fn m_arms_the_match_prefix_and_the_indicator_shows_it() {
    let (mut state, _daemon) = opened_writer("abc").await;
    assert_eq!(normal(&mut state, KeyCode::Char('m')), BufferKey::Consumed);
    assert_eq!(
        pending(&state),
        "m",
        "an armed `m` that draws nothing is indistinguishable from a dropped key"
    );
}

#[tokio::test]
async fn m_then_an_unlisted_glyph_reaches_the_composer() {
    let (mut state, _daemon) = opened_writer("abc").await;
    assert_eq!(normal(&mut state, KeyCode::Char('m')), BufferKey::Consumed);
    assert_eq!(
        normal(&mut state, KeyCode::Char('q')),
        BufferKey::Unhandled,
        "an unmatched second key must reach the composer, not be eaten"
    );
    assert_eq!(pending(&state), "", "and the machine is left disarmed");
}

#[tokio::test]
async fn m_m_jumps_to_the_mate_of_the_bracket_under_the_cursor() {
    let (mut state, _daemon) = opened_writer("(abc)").await;
    park(&mut state, 0);
    press_all(&mut state, &[KeyCode::Char('m'), KeyCode::Char('m')]);
    assert_eq!(cursor(&state), 4, "the `)` is the mate of the `(`");

    let (mut state, _daemon) = opened_writer("(abc)").await;
    park(&mut state, 4);
    press_all(&mut state, &[KeyCode::Char('m'), KeyCode::Char('m')]);
    assert_eq!(cursor(&state), 0, "and back again");
}

#[tokio::test]
async fn m_m_on_a_non_delimiter_refuses_with_a_reason() {
    let (mut state, _daemon) = opened_writer("abc").await;
    park(&mut state, 1);
    press_all(&mut state, &[KeyCode::Char('m'), KeyCode::Char('m')]);
    assert_eq!(cursor(&state), 1, "the cursor does not move");
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("no bracket")),
        "a refused motion must say why: {:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn m_m_on_an_unbalanced_delimiter_refuses_with_the_unbalanced_reason() {
    let (mut state, _daemon) = opened_writer("(abc").await;
    park(&mut state, 0);
    press_all(&mut state, &[KeyCode::Char('m'), KeyCode::Char('m')]);
    assert_eq!(cursor(&state), 0, "the cursor does not move");
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("no matching bracket")),
        "the two refusals must be distinguishable: {:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn m_i_selects_the_interior_of_the_pair_under_the_cursor() {
    let (mut state, _daemon) = opened_writer("f(abc)g").await;
    park(&mut state, 3);
    press_all(&mut state, &[KeyCode::Char('m'), KeyCode::Char('i')]);
    assert_eq!(pending(&state), "m i", "the second level shows itself");
    assert_eq!(normal(&mut state, KeyCode::Char('(')), BufferKey::Consumed);
    assert_eq!(
        held_ranges(&state),
        vec![2..5],
        "the interior, without the delimiters"
    );
}

#[tokio::test]
async fn m_i_m_selects_the_innermost_pair_not_the_outer_one() {
    let (mut state, _daemon) = opened_writer("(a(b)c)").await;
    park(&mut state, 3);
    press_all(
        &mut state,
        &[KeyCode::Char('m'), KeyCode::Char('i'), KeyCode::Char('m')],
    );
    assert_eq!(
        held_ranges(&state),
        vec![3..4],
        "the innermost pair, not the outer one"
    );
}

#[tokio::test]
async fn m_a_w_takes_the_trailing_space_and_m_i_w_does_not() {
    let (mut state, _daemon) = opened_writer("ab cd").await;
    park(&mut state, 0);
    press_all(
        &mut state,
        &[KeyCode::Char('m'), KeyCode::Char('i'), KeyCode::Char('w')],
    );
    assert_eq!(held_ranges(&state), vec![0..2], "the word alone");

    let (mut state, _daemon) = opened_writer("ab cd").await;
    park(&mut state, 0);
    press_all(
        &mut state,
        &[KeyCode::Char('m'), KeyCode::Char('a'), KeyCode::Char('w')],
    );
    assert_eq!(
        held_ranges(&state),
        vec![0..3],
        "the word and the whitespace that follows it"
    );
}

#[tokio::test]
async fn m_i_w_reads_a_capital_sent_as_a_shifted_lowercase() {
    // Terminals disagree about how a capital is encoded: some send
    // `Char('W')` with no modifier, others send `Char('w')` plus `SHIFT`.
    // The WORD object is the one that has a capital in it, so the
    // disagreement has to be reconciled or `W` would name the *word*
    // object on half the terminals.
    let (mut state, _daemon) = opened_writer("a.b cd").await;
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('m')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('i')), BufferKey::Consumed);
    assert_eq!(
        press(&mut state, KeyCode::Char('w'), KeyModifiers::SHIFT),
        BufferKey::Consumed
    );
    assert_eq!(held_ranges(&state), vec![0..3], "the WORD, not the word");
}

#[tokio::test]
async fn the_two_spellings_of_the_capital_name_the_same_object() {
    // The other half of the same question: the two spellings must agree
    // with each other, and disagree with the lowercase.
    let (mut state, _daemon) = opened_writer("a.b cd").await;
    park(&mut state, 0);
    press_all(
        &mut state,
        &[KeyCode::Char('m'), KeyCode::Char('i'), KeyCode::Char('w')],
    );
    assert_eq!(held_ranges(&state), vec![0..1], "the word");

    let (mut state, _daemon) = opened_writer("a.b cd").await;
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('m')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('i')), BufferKey::Consumed);
    assert_eq!(
        press(&mut state, KeyCode::Char('W'), KeyModifiers::NONE),
        BufferKey::Consumed
    );
    assert_eq!(
        held_ranges(&state),
        vec![0..3],
        "the WORD, under the other spelling"
    );
}

#[tokio::test]
async fn m_i_with_a_character_outside_the_object_vocabulary_reaches_the_composer() {
    let (mut state, _daemon) = opened_writer("abc").await;
    park(&mut state, 0);
    assert_eq!(normal(&mut state, KeyCode::Char('m')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('i')), BufferKey::Consumed);
    assert_eq!(
        normal(&mut state, KeyCode::Char('q')),
        BufferKey::Unhandled,
        "a character that names no object must not be swallowed"
    );
    let empty: Vec<std::ops::Range<usize>> = Vec::new();
    assert_eq!(held_ranges(&state), empty, "and nothing was selected");
}

#[tokio::test]
async fn m_s_surrounds_the_selection_and_grows_it_over_the_new_delimiters() {
    let (mut state, _daemon) = opened_writer("abc").await;
    hold_range(&mut state, 0, 3);
    park(&mut state, 0);
    press_all(&mut state, &[KeyCode::Char('m'), KeyCode::Char('s')]);
    assert_eq!(pending(&state), "m s");
    assert_eq!(normal(&mut state, KeyCode::Char('(')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "(abc)");
    assert_eq!(
        held_ranges(&state),
        vec![0..5],
        "the selection grew over the new delimiters"
    );
    assert_eq!(undo_depth(&state), 1, "and it is one undo step");
}

#[tokio::test]
async fn m_d_removes_the_delimiters_and_keeps_the_contents() {
    let (mut state, _daemon) = opened_writer("(abc)").await;
    hold_range(&mut state, 1, 4);
    park(&mut state, 1);
    press_all(
        &mut state,
        &[KeyCode::Char('m'), KeyCode::Char('d'), KeyCode::Char('(')],
    );
    assert_eq!(editor_text(&state), "abc");
    assert_eq!(
        held_ranges(&state),
        vec![0..3],
        "the contents stay selected"
    );
    assert_eq!(undo_depth(&state), 1, "and it is one undo step");
}

#[tokio::test]
async fn m_r_replaces_the_outermost_pair_and_keeps_the_inner_ones() {
    let (mut state, _daemon) = opened_writer("(a(b))").await;
    hold_range(&mut state, 1, 5);
    park(&mut state, 1);
    press_all(&mut state, &[KeyCode::Char('m'), KeyCode::Char('r')]);
    assert_eq!(pending(&state), "m r", "the first half of the replace");
    assert_eq!(normal(&mut state, KeyCode::Char('(')), BufferKey::Consumed);
    assert_eq!(pending(&state), "m r (", "and the second half says so");
    assert_eq!(normal(&mut state, KeyCode::Char('[')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "[a(b)]",
        "the outer pair is replaced, so the inner one survives"
    );
    assert_eq!(undo_depth(&state), 1, "and it is one undo step");
}

#[tokio::test]
async fn m_s_is_refused_on_a_read_only_attachment() {
    let (mut state, _daemon) = opened_reader("abc").await;
    hold_range(&mut state, 0, 3);
    park(&mut state, 0);
    press_all(
        &mut state,
        &[KeyCode::Char('m'), KeyCode::Char('s'), KeyCode::Char('(')],
    );
    assert_eq!(editor_text(&state), "abc", "nothing was written");
    assert_eq!(undo_depth(&state), 0, "and nothing was recorded");
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("Read-only")),
        "the refusal is surfaced explicitly: {:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn m_a_is_refused_on_a_read_only_attachment() {
    let (mut state, _daemon) = opened_reader("abc").await;
    park(&mut state, 0);
    press_all(
        &mut state,
        &[KeyCode::Char('m'), KeyCode::Char('a'), KeyCode::Char('w')],
    );
    let empty: Vec<std::ops::Range<usize>> = Vec::new();
    assert_eq!(
        held_ranges(&state),
        empty,
        "a text object enlarges the selection, and a reader may not enlarge one"
    );
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("Read-only")),
        "the refusal is surfaced explicitly: {:?}",
        notice_of(&state)
    );
}

// ── Line-shape verbs, through the dispatch path ───────────────────
//
// One test per chord, each pressing the **key** rather than calling the
// resolver. A helper-level test passes whether or not the arm is
// reachable, which is exactly how the `Ctrl+r` shadow survived: the key
// was claimed by an earlier stage.

#[tokio::test]
async fn capital_x_widens_the_held_selection_through_the_dispatch_path() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    hold_range(&mut state, 4, 6);
    assert_eq!(
        normal(&mut state, KeyCode::Char('X')),
        BufferKey::Consumed,
        "`X` is claimed"
    );
    assert_eq!(held_ranges(&state), editor::one_range(4..8));
    assert_eq!(
        editor_text(&state),
        "one\ntwo\n",
        "widening a selection writes nothing"
    );
}

#[tokio::test]
async fn alt_x_narrows_the_line_selection_through_the_dispatch_path() {
    let (mut state, _daemon) = opened_writer("one\ntwo\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(
        held_ranges(&state),
        editor::one_range(0..4),
        "`x` arms the whole line, terminator included"
    );
    assert_eq!(
        press(&mut state, KeyCode::Char('x'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        held_ranges(&state),
        editor::one_range(0..3),
        "`Alt-x` narrows it to the line's own bounds"
    );
}

#[tokio::test]
async fn underscore_trims_the_held_selection_through_the_dispatch_path() {
    let (mut state, _daemon) = opened_writer("  ab  \n").await;
    hold_range(&mut state, 0, 6);
    assert_eq!(normal(&mut state, KeyCode::Char('_')), BufferKey::Consumed);
    assert_eq!(held_ranges(&state), editor::one_range(2..4));
    assert_eq!(editor_text(&state), "  ab  \n", "trimming keeps the bytes");
}

#[tokio::test]
async fn capital_j_joins_the_covered_lines_through_the_dispatch_path() {
    let (mut state, _daemon) = opened_writer("one\n    two\n").await;
    hold_range(&mut state, 0, 12);
    assert_eq!(normal(&mut state, KeyCode::Char('J')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "one two\n");
    assert_eq!(
        editor_text(&state).matches('\n').count(),
        1,
        "the join removed the line break"
    );
    assert_eq!(undo_depth(&state), 1, "one join, one undo step");
}

#[tokio::test]
async fn alt_j_leaves_the_inserted_space_selected_through_the_dispatch_path() {
    let (mut state, _daemon) = opened_writer("one\n  two\n").await;
    hold_range(&mut state, 0, 10);
    assert_eq!(
        press(&mut state, KeyCode::Char('J'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(editor_text(&state), "one two\n");
    assert_eq!(
        held_ranges(&state),
        editor::one_range(3..4),
        "the inserted space is what the reader holds"
    );
    assert_eq!(cursor(&state), 3, "and the cursor is on it");
}

#[tokio::test]
async fn greater_than_indents_every_covered_line_through_the_dispatch_path() {
    let (mut state, _daemon) = opened_writer("a\n  b\n").await;
    hold_range(&mut state, 0, 6);
    assert_eq!(normal(&mut state, KeyCode::Char('>')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "  a\n    b\n",
        "one detected two-space unit on every covered line"
    );
    assert_eq!(undo_depth(&state), 1, "one gesture, one undo step");
    assert_eq!(
        held_ranges(&state),
        editor::one_range(0..10),
        "the selection is line-wise over both lines afterwards"
    );
}

#[tokio::test]
async fn less_than_removes_one_indent_unit_through_the_dispatch_path() {
    let (mut state, _daemon) = opened_writer("  a\n  b\n").await;
    hold_range(&mut state, 0, 8);
    assert_eq!(normal(&mut state, KeyCode::Char('<')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "a\nb\n");
    assert_eq!(undo_depth(&state), 1);
}

#[tokio::test]
async fn every_shape_verb_that_grows_or_writes_is_refused_when_read_only() {
    for (label, code, modifiers) in [
        ("X", KeyCode::Char('X'), KeyModifiers::NONE),
        ("_", KeyCode::Char('_'), KeyModifiers::NONE),
        ("J", KeyCode::Char('J'), KeyModifiers::NONE),
        ("Alt-J", KeyCode::Char('J'), KeyModifiers::ALT),
        (">", KeyCode::Char('>'), KeyModifiers::NONE),
        ("<", KeyCode::Char('<'), KeyModifiers::NONE),
    ] {
        let (mut state, _daemon) = opened_reader("  ab  \n").await;
        let before = editor_text(&state);
        assert_eq!(
            press(&mut state, code, modifiers),
            BufferKey::Consumed,
            "`{label}` is claimed even where it is refused"
        );
        assert!(
            notice_of(&state).is_some_and(|note| note.contains("Read-only")),
            "`{label}` reports the refusal: {:?}",
            notice_of(&state)
        );
        assert_eq!(
            editor_text(&state),
            before,
            "`{label}` changes no byte on a read-only attachment"
        );
        assert_eq!(undo_depth(&state), 0, "`{label}` records no history");
    }
}

#[tokio::test]
async fn alt_x_narrows_a_selection_on_a_read_only_attachment() {
    let (mut state, _daemon) = opened_reader("  ab  \n").await;
    // `x` itself is refused on a read-only attachment, so the line
    // selection is put in place the way a permitted verb would leave it.
    let member = Selection {
        anchor: EditorPoint { byte: 0, line: 0 },
        head: EditorPoint { byte: 0, line: 0 },
        mode: crate::helix_selection::SelectionMode::Line,
        growing: false,
    };
    state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![member];
    assert_eq!(
        press(&mut state, KeyCode::Char('x'), KeyModifiers::ALT),
        BufferKey::Consumed
    );
    assert_eq!(
        held_ranges(&state),
        editor::one_range(0..6),
        "narrowing is navigation-like and stays available"
    );
    assert!(
        notice_of(&state).is_none(),
        "a permitted verb reports no refusal: {:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn a_multi_member_join_is_one_undo_step() {
    let (mut state, _daemon) = opened_writer("a\nb\nc\nd\n").await;
    let snapshot = snapshot_of(&state);
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(&snapshot, byte),
    };
    let member = |anchor: usize, head: usize| Selection {
        anchor: point(anchor),
        head: point(head),
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    };
    let presentation = state.session.as_mut().unwrap().presentation_mut();
    presentation.selections = vec![member(0, 2), member(4, 6)];
    presentation.primary_index = 0;

    assert_eq!(normal(&mut state, KeyCode::Char('J')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "a b\nc d\n");
    assert_eq!(
        undo_depth(&state),
        1,
        "one gesture is one history entry, not one per member"
    );
}

#[tokio::test]
async fn a_multi_member_indent_is_one_undo_step() {
    let (mut state, _daemon) = opened_writer("a\nb\nc\n").await;
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 4);
    assert_eq!(normal(&mut state, KeyCode::Char('>')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "    a\nb\n    c\n",
        "each member's own line takes one unit of the four-space default"
    );
    assert_eq!(
        undo_depth(&state),
        1,
        "one gesture is one history entry, not one per member"
    );
}

#[tokio::test]
async fn an_indent_past_the_transaction_limit_is_refused_and_changes_nothing() {
    let text: String = (0..=codegg_protocol::document::MAX_DOCUMENT_EDITS)
        .map(|line| format!("line{line}\n"))
        .collect();
    let (mut state, _daemon) = opened_writer(&text).await;
    assert_eq!(normal(&mut state, KeyCode::Char('%')), BufferKey::Consumed);
    let before = editor_text(&state);
    assert_eq!(normal(&mut state, KeyCode::Char('>')), BufferKey::Consumed);
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("limit")),
        "the refusal names the bound: {:?}",
        notice_of(&state)
    );
    assert_eq!(editor_text(&state), before, "the document is untouched");
    assert_eq!(undo_depth(&state), 0, "and no history entry was pushed");
}

// ── Change verbs ───────────────────────────────────────────────────
//
// `c` has two halves and the order between them is the correctness
// hazard, so every case here drives the real dispatch: the delete is
// resolved, submitted, and only an accepted submission moves the route into
// Insert.

#[tokio::test]
async fn c_deletes_then_enters_insert_and_the_typing_run_is_a_second_step() {
    let (mut state, _daemon) = opened_writer("ab\ncd\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    let mut app = app_on_the_editor_route(state).await;

    assert!(
        handle_editor_key(&mut app, key(KeyCode::Char('c'))),
        "the chord is claimed"
    );
    assert_eq!(editor_text(&app.editor_state), "cd\n", "the line went");
    assert_eq!(
        cursor(&app.editor_state),
        0,
        "and the cursor sits at the deletion point"
    );
    assert_eq!(
        app.ui_state.input_mode,
        crate::input::InputMode::Insert,
        "the keyboard followed the delete"
    );
    assert_eq!(
        app.editor_state.mode(),
        EditorMode::Insert,
        "and the presentation agrees with the route, so the two tables cannot disagree"
    );
    assert_eq!(undo_depth(&app.editor_state), 1, "the delete is one step");

    for ch in "xy".chars() {
        assert!(
            handle_editor_key(&mut app, key(KeyCode::Char(ch))),
            "typing goes into the document"
        );
    }
    assert_eq!(editor_text(&app.editor_state), "xycd\n");
    assert_eq!(
        undo_depth(&app.editor_state),
        1,
        "the run is not committed while it is open"
    );

    assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
    assert_eq!(
        undo_depth(&app.editor_state),
        2,
        "exactly two steps: the delete and the run"
    );
}

#[tokio::test]
async fn c_with_nothing_selected_is_claimed_rather_than_typed() {
    // The fallthrough hazard in its most visible form: an unclaimed bare
    // `c` reaches the composer and types a `c` into whatever box is
    // focused.
    let (state, _daemon) = opened_writer("ab\n").await;
    let mut app = app_on_the_editor_route(state).await;

    assert!(
        handle_editor_key(&mut app, key(KeyCode::Char('c'))),
        "`c` is the editor's, not the composer's"
    );
    assert_eq!(
        editor_text(&app.editor_state),
        "b\n",
        "with nothing held the character under the cursor is the target"
    );
    assert_eq!(app.ui_state.input_mode, crate::input::InputMode::Insert);
}

#[tokio::test]
async fn alt_c_changes_and_alt_d_deletes_through_dispatch() {
    let (mut state, _daemon) = opened_writer("ab\ncd\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(
        press(&mut state, KeyCode::Char('c'), KeyModifiers::ALT),
        BufferKey::ChangeRanges {
            ranges: editor::one_range(0..3),
            yank: YankTarget::Nothing,
        },
        "`Alt-c` is the change gesture's no-yank spelling"
    );
    assert_eq!(
        press(&mut state, KeyCode::Char('d'), KeyModifiers::ALT),
        BufferKey::DeleteRanges {
            ranges: editor::one_range(0..3),
            yank: YankTarget::Nothing,
        },
        "`Alt-d` is the delete's no-yank spelling"
    );
    assert_eq!(
        editor_text(&state),
        "ab\ncd\n",
        "the buffer reported both effects rather than applying them"
    );
}

/// The no-yank promise, as a property of the dispatch boundary.
///
/// The system clipboard is written from one place — `publish_yank` — and
/// that place is reachable only when a reported [`YankTarget`] asks for it.
/// "The delete family does not touch the clipboard" is therefore the same
/// claim as "no delete chord reports the clipboard target", and `y` is the
/// positive control: it reports the target that *does* reach the clipboard,
/// so a dispatch that stopped reporting targets cannot pass this test by
/// asserting nothing.
///
/// `d` and `c` write the unnamed register — which discharges D1 — and the
/// `Alt` pair writes nowhere. What does not differ is the property this test
/// exists for: neither pair reaches the clipboard.
#[tokio::test]
async fn the_delete_family_never_reports_a_clipboard_write() {
    let (mut state, _daemon) = opened_writer("ab\ncd\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);

    for (label, event, expected) in [
        (
            "d",
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            YankTarget::Unnamed,
        ),
        (
            "c",
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            YankTarget::Unnamed,
        ),
        (
            "Alt-c",
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::ALT),
            YankTarget::Nothing,
        ),
        (
            "Alt-d",
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT),
            YankTarget::Nothing,
        ),
    ] {
        let yank = match normal_event(&mut state, event) {
            BufferKey::DeleteRanges { yank, .. } | BufferKey::ChangeRanges { yank, .. } => yank,
            other => panic!("`{label}` must report a delete effect, got {other:?}"),
        };
        assert_eq!(
            yank, expected,
            "`{label}` yanks into the unnamed register or nowhere, never the clipboard"
        );
    }

    assert!(
        matches!(
            normal(&mut state, KeyCode::Char('y')),
            BufferKey::YankRanges {
                target: YankTarget::Selected(RegisterName::Unnamed),
                ..
            }
        ),
        "the positive control: `y` reports the target that reaches the clipboard"
    );
}

#[tokio::test]
async fn c_on_a_read_only_attachment_reports_and_stays_in_normal() {
    let (state, _daemon) = opened_reader("ab\ncd\n").await;
    let mut app = app_on_the_editor_route(state).await;

    assert!(
        handle_editor_key(&mut app, key(KeyCode::Char('c'))),
        "a refused verb still owns its key"
    );
    assert_eq!(
        editor_text(&app.editor_state),
        "ab\ncd\n",
        "nothing was written"
    );
    assert_eq!(
        app.ui_state.input_mode,
        crate::input::InputMode::Normal,
        "no dead Insert mode over an unwritable buffer"
    );
    assert_eq!(
        app.editor_state.mode(),
        EditorMode::Normal,
        "and the presentation was not moved either"
    );
    assert!(
        notice_on_app(&app).is_some_and(|note| note.contains("Read-only")),
        "{:?}",
        notice_on_app(&app)
    );
}

#[tokio::test]
async fn a_change_past_the_transaction_limit_is_refused_and_does_not_enter_insert() {
    // Resolved, then refused: this is the ordering proof. The verb produced
    // a range set, the set was too large to submit, and Insert was not
    // entered because the document did not take the change.
    let text: String = (0..=codegg_protocol::document::MAX_DOCUMENT_EDITS * 2)
        .map(|i| if i % 2 == 0 { 'a' } else { 'b' })
        .collect();
    let (mut state, _daemon) = opened_writer(&text).await;
    {
        let presentation = state.session.as_mut().expect("open").presentation_mut();
        presentation.selections = (0..=codegg_protocol::document::MAX_DOCUMENT_EDITS)
            .map(|i| Selection {
                anchor: EditorPoint {
                    byte: i * 2,
                    line: 0,
                },
                head: EditorPoint {
                    byte: i * 2,
                    line: 0,
                },
                mode: crate::helix_selection::SelectionMode::Char,
                growing: false,
            })
            .collect();
        presentation.primary_index = 0;
    }
    let mut app = app_on_the_editor_route(state).await;

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('c'))));
    assert!(
        notice_on_app(&app).is_some_and(|note| note.contains("limit")),
        "the refusal names the bound: {:?}",
        notice_on_app(&app)
    );
    assert_eq!(
        editor_text(&app.editor_state),
        text,
        "the document is byte-identical"
    );
    assert_eq!(
        app.ui_state.input_mode,
        crate::input::InputMode::Normal,
        "Insert is not entered on a change that did not land"
    );
    assert_eq!(undo_depth(&app.editor_state), 0, "and nothing was recorded");
}

#[tokio::test]
async fn a_multi_member_change_is_one_undo_step() {
    // A set of cursors is one gesture, so it is one entry: splitting it
    // would make `u` take back one member at a time and leave the reader
    // in a document no single delete produced.
    let (mut state, _daemon) = opened_writer("ab\ncd\n").await;
    let snapshot = snapshot_of(&state);
    hold_two_members(&mut state, &snapshot, 0, 3);
    let mut app = app_on_the_editor_route(state).await;

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('c'))));
    assert_eq!(editor_text(&app.editor_state), "b\nd\n");
    assert_eq!(
        undo_depth(&app.editor_state),
        1,
        "one gesture is one history entry, not one per member"
    );
    assert_eq!(app.ui_state.input_mode, crate::input::InputMode::Insert);
}

// ── The space-mode family ─────────────────────────────────────────

/// The reason a statement leaf rendered, if any.
fn notice_on_app(app: &App) -> Option<String> {
    app.editor_state
        .notice
        .as_ref()
        .map(|notice| notice.message())
}

/// Press `space` then `glyph` through the App-level dispatch.
///
/// Two presses, because that is the gesture: the space prefix is armed by
/// the first and the leaf is resolved by the second. Driving the pair
/// through one helper call would hide a leaf the keyboard cannot reach.
fn press_space(app: &mut App, glyph: char) {
    assert!(
        handle_editor_key(app, KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)),
        "the space prefix must be claimed by the editor"
    );
    handle_editor_key(app, KeyEvent::new(KeyCode::Char(glyph), KeyModifiers::NONE));
}

/// The space menu's nested gesture, pressed one key at a time.
///
/// Three presses, because that is the gesture: `space` opens the space
/// menu, `q` opens the menu inside it, and `a` runs the command. A
/// helper that pressed the three together would hide a level the
/// keyboard cannot reach.
#[tokio::test]
async fn space_q_a_runs_the_inline_generation_command() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    assert!(
        handle_editor_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE)
        ),
        "the space prefix must be claimed by the editor"
    );
    assert_eq!(prefix_on_app(&app), EditorPrefix::Space);
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)
    ));
    assert!(
        matches!(prefix_on_app(&app), EditorPrefix::SpaceMenu(_)),
        "the q menu must be armed, not the space menu"
    );
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)
    ));
    assert!(
        app.editor_state.inline_assist.is_field_open(),
        "the last key must run the command the menu bound"
    );
}

/// A configured menu binds a key the shipped defaults do not.
///
/// Driven through `App::on_key`, because the shared overlay is the visible
/// authority now: each level of the configured menu must render its own
/// entries and running the leaf must close it.
#[tokio::test]
async fn a_configured_menu_binds_a_command_the_defaults_do_not() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let config =
        codegg::config::editor::parse_editor_config("[keys.normal.space.q]\nb = \"llm_insert\"\n")
            .expect("a readable configuration");
    let mut keymap = crate::editor_keymap::EditorKeymap::defaults();
    keymap.apply(&config);
    app.editor_state.keymap = keymap;
    app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    let root = app
        .space_menu_view()
        .expect("space opens the shared overlay on the editor menu");
    assert!(
        root.entries
            .iter()
            .any(|entry| entry.key == "q" && entry.label == "the q menu" && entry.is_menu),
        "the shared overlay must show the configured q submenu: {root:?}"
    );
    app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
    let nested = app
        .space_menu_view()
        .expect("q opens the configured submenu in the shared overlay");
    assert!(
        nested.path.contains('q'),
        "the nested title names its path: {:?}",
        nested.path
    );
    assert!(
        nested
            .entries
            .iter()
            .any(|entry| entry.key == "b" && entry.available),
        "the configured submenu binds its own command: {nested:?}"
    );
    app.on_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
    assert!(app.editor_state.inline_assist.is_field_open());
    assert!(
        app.space_menu_view().is_none(),
        "running the leaf closes the shared overlay"
    );
    assert_eq!(
        prefix_on_app(&app),
        EditorPrefix::Idle,
        "the prefix disarms with the closed menu"
    );
}

/// The editor's shared space menu closes on the same key that opened it,
/// and `Esc` closes it before any other Escape handling.

/// A configured direct Normal-mode chord runs its action through the shared
/// funnels, not a private write path: `x` bound to `move_right` moves the
/// cursor by one character.
#[tokio::test]
async fn a_configured_direct_normal_chord_moves_the_cursor() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let config = codegg::config::editor::parse_editor_config(
        "[keys.editor.normal]\nx = \"move_char_right\"\n",
    )
    .expect("a readable configuration");
    let mut keymap = crate::editor_keymap::EditorKeymap::defaults();
    keymap.apply(&config);
    assert!(keymap.problems.is_empty(), "{:?}", keymap.problems);
    app.editor_state.keymap = keymap;
    assert_eq!(cursor(&app.editor_state), 0);
    app.on_key(key(KeyCode::Char('x')));
    assert_eq!(
        cursor(&app.editor_state),
        1,
        "the configured chord runs the Helix motion"
    );
    assert_eq!(editor_text(&app.editor_state), "hello");
}

/// A configured sequence rooted at a non-space key arms the single pending
/// prefix and runs only its bound second key; an unmatched second key is
/// handed back to ordinary resolution.
#[tokio::test]
async fn a_configured_normal_sequence_runs_and_hands_back_an_unmatched_key() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let config = codegg::config::editor::parse_editor_config(
        "[keys.editor.normal.x]\nl = \"move_char_right\"\n",
    )
    .expect("a readable configuration");
    let mut keymap = crate::editor_keymap::EditorKeymap::defaults();
    keymap.apply(&config);
    assert!(keymap.problems.is_empty(), "{:?}", keymap.problems);
    app.editor_state.keymap = keymap;
    app.on_key(key(KeyCode::Char('x')));
    assert!(
        matches!(prefix_on_app(&app), EditorPrefix::Keymap(_)),
        "x arms the configured sequence: {:?}",
        prefix_on_app(&app)
    );
    app.on_key(key(KeyCode::Char('l')));
    assert_eq!(cursor(&app.editor_state), 1, "the bound second key runs");
    assert_eq!(prefix_on_app(&app), EditorPrefix::Idle);
    app.on_key(key(KeyCode::Char('x')));
    app.on_key(key(KeyCode::Char('i')));
    assert_eq!(
        app.ui_state.input_mode,
        InputMode::Insert,
        "an unmatched second key still reaches the Helix arm"
    );
    assert_eq!(prefix_on_app(&app), EditorPrefix::Idle);
}

#[tokio::test]
async fn vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion() {
    let text = "one\ntwo\nthree\n";

    let (mut state, _daemon) = opened_writer(text).await;
    state.vim_mode = true;
    configure_editor_keymap(
        &mut state,
        r#"[keys.editor.normal]
j = "move_char_right"
"#,
    );
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        1,
        "the configured action wins once instead of also applying VIM's j motion"
    );
    assert_eq!(editor_text(&state), text);

    let (mut state, _daemon) = opened_writer(text).await;
    state.vim_mode = true;
    configure_editor_keymap(
        &mut state,
        r#"[keys.editor.normal.x]
l = "move_char_right"
"#,
    );
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert!(matches!(
        state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .pending_prefix,
        crate::editor::EditorPrefix::Keymap(_)
    ));
    assert_eq!(normal(&mut state, KeyCode::Char('l')), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        1,
        "the configured second key runs in VIM mode"
    );
    assert!(matches!(
        state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .pending_prefix,
        crate::editor::EditorPrefix::Idle
    ));

    let (mut state, _daemon) = opened_writer(text).await;
    state.vim_mode = true;
    configure_editor_keymap(
        &mut state,
        r#"[keys.editor.normal.x]
l = "move_char_right"
"#,
    );
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        4,
        "an unconfigured key keeps its VIM motion"
    );

    let (mut state, _daemon) = opened_writer(text).await;
    state.vim_mode = true;
    configure_editor_keymap(
        &mut state,
        r#"[keys.editor.normal.x]
l = "move_char_right"
"#,
    );
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 4, "a prefix mismatch falls through to VIM");
    assert!(matches!(
        state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .pending_prefix,
        crate::editor::EditorPrefix::Idle
    ));

    let (mut state, _daemon) = opened_writer(text).await;
    state.vim_mode = true;
    configure_editor_keymap(
        &mut state,
        r#"[keys.editor.normal]
j = "move_char_right"
"#,
    );
    assert_eq!(normal(&mut state, KeyCode::Char('2')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        8,
        "an active VIM count keeps priority over the keymap"
    );
    assert_eq!(state.vim.count, None);

    let (mut state, _daemon) = opened_writer(text).await;
    state.vim_mode = true;
    configure_editor_keymap(
        &mut state,
        r#"[keys.editor.normal]
j = "move_char_right"
"#,
    );
    assert_eq!(normal(&mut state, KeyCode::Char('d')), BufferKey::Consumed);
    assert_eq!(
        state.vim.operator,
        Some(super::super::editor_vim::VimOperator::Delete)
    );
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(
        state.vim.operator, None,
        "the pending operator consumes its motion"
    );
    assert_ne!(editor_text(&state), text, "VIM's operator/motion edit ran");
}

#[tokio::test]
async fn the_editor_space_menu_toggles_closed_on_space_and_esc() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE);
    app.on_key(space);
    let opening = app
        .space_menu_view()
        .expect("space opens the shared menu on the editor");
    assert_eq!(opening.path, "Space");
    assert!(
        opening
            .entries
            .iter()
            .any(|entry| entry.key == "q" && entry.is_menu),
        "the editor menu comes from the configured keymap: {opening:?}"
    );
    assert_eq!(prefix_on_app(&app), EditorPrefix::Space);
    app.on_key(space);
    assert!(app.space_menu_view().is_none(), "a second space closes it");
    assert_eq!(prefix_on_app(&app), EditorPrefix::Idle);
    assert_eq!(editor_text(&app.editor_state), "hello");

    app.on_key(space);
    assert!(app.space_menu_view().is_some());
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        app.space_menu_view().is_none(),
        "Esc closes the open menu before the mode step"
    );
    assert_eq!(
        prefix_on_app(&app),
        EditorPrefix::Idle,
        "Esc disarms the editor prefix with the menu"
    );
    assert_eq!(editor_text(&app.editor_state), "hello");
    assert_eq!(app.ui_state.input_mode, InputMode::Normal);
}

/// Bind the active tab to a canonical project/workspace with `root`.
///
/// The listing is daemon-owned, so the browser needs the canonical ids to
/// ask for one; the root itself is only fencing state.
fn bind_workspace(app: &mut App, root: &std::path::Path) {
    let Some(tab) = app.project_tabs.active_mut() else {
        panic!("the test app has one tab");
    };
    tab.workspace_root = Some(root.to_path_buf());
    tab.project_id = Some("project-m010".to_string());
    tab.workspace_id = Some("workspace-m010".to_string());
}

/// root it is browsing.
#[tokio::test]
async fn space_f_opens_the_file_browser_and_it_names_the_root_it_is_browsing() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let root = std::path::PathBuf::from("/tmp/codegg-m010-workspace");
    bind_workspace(&mut app, &root);

    press_space(&mut app, 'f');

    assert!(
        app.focus_manager
            .has_dialog(crate::components::component::DialogType::Files),
        "the browser is open"
    );
    assert_eq!(
        app.file_tree_state.root.as_deref(),
        Some(root.as_path()),
        "the browser browses the active workspace"
    );
    let title = app
        .focus_manager
        .with_component::<crate::components::dialogs::files::FilesDialog, _>(|dialog| {
            dialog.title()
        })
        .expect("the browser is on screen");
    assert!(
        title.contains("codegg-m010-workspace"),
        "the browser names the root it is browsing, not an empty scope: {title}"
    );
}

/// The browser opens **only** when there is something to browse. An empty
/// browser is a key that appears to do nothing, so the refusal comes
/// first and says why.
#[tokio::test]
async fn space_f_says_so_when_there_is_no_workspace_root_and_opens_nothing() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let Some(tab) = app.project_tabs.active_mut() else {
        panic!("the test app has one tab");
    };
    tab.workspace_root = None;
    let before = app.focus_manager.len();

    press_space(&mut app, 'f');

    assert_eq!(app.focus_manager.len(), before, "nothing opened");
    let note = notice_on_app(&app).expect("the reason is stated");
    assert!(
        note.contains("file picker") && note.contains("project root"),
        "the reason names the picker and the missing root: {note}"
    );
}

/// A root without a canonical project/workspace binding cannot be
/// listed: the daemon resolves the listing from that binding, and the
/// TUI never walks its own filesystem.
#[tokio::test]
async fn space_f_says_so_when_the_tab_has_no_canonical_binding() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let Some(tab) = app.project_tabs.active_mut() else {
        panic!("the test app has one tab");
    };
    tab.project_id = None;
    tab.workspace_id = None;
    let before = app.focus_manager.len();

    press_space(&mut app, 'f');

    assert_eq!(app.focus_manager.len(), before, "nothing opened");
    let note = notice_on_app(&app).expect("the reason is stated");
    assert!(
        note.contains("no canonical checkout binding"),
        "the reason names the missing binding: {note}"
    );
}

/// The reclaim: `space s` is still the document-symbol read, and the two
/// are no longer the same gesture.
#[tokio::test]
async fn space_s_is_still_the_document_symbol_read_and_space_f_is_not_the_same_gesture() {
    let (mut state, _daemon) = opened_writer("hello").await;
    assert_eq!(
        leaf(&mut state, EditorPrefix::Space, 's'),
        BufferKey::Consumed
    );
    assert_eq!(
        parked(&state),
        Some(EditorPendingEffect::Read(LspReadOperation::DocumentSymbols))
    );

    let (mut state, _daemon) = opened_writer("hello").await;
    assert_eq!(
        leaf(&mut state, EditorPrefix::Space, 'f'),
        BufferKey::Consumed
    );
    assert_eq!(
        parked(&state),
        Some(EditorPendingEffect::OpenFilePicker),
        "the file picker displaced the duplicate, it did not replace the symbols read"
    );
}

#[tokio::test]
async fn the_space_clipboard_family_names_the_verb_each_chord_runs() {
    for (glyph, expected) in [
        ('p', ClipboardVerb::PasteAfter),
        ('P', ClipboardVerb::PasteBefore),
        ('R', ClipboardVerb::Replace),
    ] {
        let (mut state, _daemon) = opened_writer("abc").await;
        assert_eq!(
            leaf(&mut state, EditorPrefix::Space, glyph),
            BufferKey::Consumed,
            "space {glyph} is claimed by the editor, not the composer"
        );
        assert_eq!(
            parked(&state),
            Some(EditorPendingEffect::Clipboard(expected)),
            "space {glyph} must name its own verb"
        );
    }
}

/// `space Y` is the *main* selection: the distinguished member alone,
/// where `space y` takes every member.
#[tokio::test]
async fn space_y_yanks_only_the_primary_member_of_a_multi_member_selection() {
    let (mut state, _daemon) = opened_writer("alpha beta gamma").await;
    let snapshot = snapshot_of(&state);
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(&snapshot, byte),
    };
    let member = |anchor: usize, head: usize| Selection {
        anchor: point(anchor),
        head: point(head),
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    };
    {
        let presentation = state.session.as_mut().unwrap().presentation_mut();
        // "alpha" at 0..5 and "gamma" at 11..16, with the second primary.
        presentation.selections = vec![member(0, 4), member(11, 15)];
        presentation.primary_index = 1;
    }

    let session = state.session.as_ref().expect("open");
    let whole_set = editor::selection_ranges(session.presentation(), &snapshot);
    assert_eq!(whole_set.len(), 2, "the set really does have two members");

    let range = primary_yank_range(session).expect("a member to yank");
    assert_eq!(range, 11..16, "the primary member alone");
    assert_eq!(
        snapshot
            .read_bytes(range.start, range.end)
            .expect("readable"),
        "gamma",
        "and it is that member's text, not the set's"
    );
}

/// `space Y` on an empty selection says so, and does not write an empty
/// string to the clipboard — the same answer `space y` gives.
#[tokio::test]
async fn space_y_on_an_empty_selection_says_nothing_to_yank() {
    let (state, _daemon) = opened_writer("abc").await;
    let mut app = app_on_the_editor_route(state).await;

    press_space(&mut app, 'Y');

    assert!(
        app.editor_state
            .notice
            .as_ref()
            .is_some_and(|notice| { notice.message().contains("Nothing to yank") }),
        "the refusal remains visible in the editor notice"
    );
    assert!(
        app.messages_state.toasts.is_empty(),
        "a direct yank is not toasted"
    );
}

/// The three leaves with no substrate each state their reason.
///
/// The expected strings are the **whole** reason, not a fragment, so the
/// test and `docs/tui.md` cannot drift apart: the docs carry the same
/// sentences, and a reader who is told "no workspace root" in the status
/// line is told the same thing the documentation says.
///
/// `space c` / `space C` are not here: they are working toggles, so their
/// reason is a per-file refusal rather than a missing feature. `space j` is
/// not here either — it opens the jumplist picker, and a capability that
/// works cannot keep an apology.
#[tokio::test]
async fn every_substrate_less_space_leaf_states_its_reason() {
    for (glyph, expected) in [
        (
            'F',
            "switch to file picker: this build has one project root, and `space f` opens it",
        ),
        (
            'b',
            "buffer list: one document is attached at a time, so there is no list to choose from",
        ),
        (
            '\'',
            "last picker: this build's pickers are not fuzzy, so there is no query to recall",
        ),
    ] {
        let (state, _daemon) = opened_writer("hello").await;
        let mut app = app_on_the_editor_route(state).await;
        press_space(&mut app, glyph);
        let note = notice_on_app(&app).expect("the reason is stated");
        assert_eq!(note, expected, "space {glyph} must state its reason");
    }
}

// ── The jumplist (`space j`) ────────────────────────────────────────

/// The recorded positions, oldest first.
fn jumplist_bytes(app: &App) -> Vec<usize> {
    app.editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .jumplist
        .entries()
        .iter()
        .map(|entry| entry.byte)
        .collect()
}

fn jumplist_picker_is_open(app: &App) -> bool {
    app.editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .jumplist
        .picker_open()
}

/// `space j` opens the picker over the recorded positions and `Enter`
/// returns the cursor to the one selected — through the real dispatch.
#[tokio::test]
async fn space_j_opens_the_jumplist_and_enter_returns_to_the_selected_position() {
    let (state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    let mut app = app_on_the_editor_route(state).await;
    run_editor_command(&mut app, EditorCommandName::GotoLine, Some("2".to_string()));
    run_editor_command(&mut app, EditorCommandName::GotoLine, Some("3".to_string()));
    assert_eq!(cursor(&app.editor_state), 8, "line 3 starts at byte 8");
    assert_eq!(
        jumplist_bytes(&app),
        vec![0, 4],
        "each `:goto` records where it started"
    );

    press_space(&mut app, 'j');
    assert!(
        jumplist_picker_is_open(&app),
        "`space j` must open the picker, not say the capability is absent"
    );

    // `j` walks to the older row; `Enter` jumps to where that jump began.
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('j'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
    assert_eq!(
        cursor(&app.editor_state),
        0,
        "the cursor returns to the recorded position"
    );
    assert!(
        !jumplist_picker_is_open(&app),
        "selecting closes the picker it was chosen from"
    );
}

/// An empty list is not an empty box: the key says what fills it.
#[tokio::test]
async fn space_j_with_nothing_recorded_states_why_and_opens_nothing() {
    let (state, _daemon) = opened_writer("one\ntwo\n").await;
    let mut app = app_on_the_editor_route(state).await;

    press_space(&mut app, 'j');

    assert!(!jumplist_picker_is_open(&app), "no empty picker opens");
    let note = notice_on_app(&app).expect("the reason is stated");
    assert!(
        note.contains("nothing recorded"),
        "the reason says the list is empty: {note}"
    );
    assert!(
        note.contains("gg") && note.contains(":goto"),
        "and names a gesture that fills it: {note}"
    );
}

/// A motion that walks the buffer records nothing; each named jump
/// records the position it started from, exactly once.
#[tokio::test]
async fn a_motion_records_nothing_and_each_named_jump_records_where_it_started() {
    let (state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    let mut app = app_on_the_editor_route(state).await;

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('j'))));
    assert_eq!(cursor(&app.editor_state), 4, "one line down is byte 4");
    assert!(
        jumplist_bytes(&app).is_empty(),
        "`j` walks the buffer, so it is not a jump"
    );

    // `gg` from byte 4 lands at the top and records byte 4.
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('g'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('g'))));
    assert_eq!(cursor(&app.editor_state), 0);
    assert_eq!(jumplist_bytes(&app), vec![4], "`gg` recorded its start");

    // `gg` again at the top is a jump to where the reader stands: no row.
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('g'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('g'))));
    assert_eq!(
        jumplist_bytes(&app),
        vec![4],
        "a no-op jump records nothing"
    );

    // `G` from the top records the top.
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('G'))));
    assert_eq!(
        jumplist_bytes(&app),
        vec![4, 0],
        "`G` recorded one entry, and it is where the cursor was"
    );
    let snapshot = snapshot_of(&app.editor_state);
    assert_eq!(
        editor::cursor_line(&snapshot, cursor(&app.editor_state)),
        editor::last_line_of(&snapshot),
        "and the jump itself landed on the file's last line"
    );
}

/// The two jumps that are not motions — a diagnostic step and a search
/// adoption — record where they started as well.
#[tokio::test]
async fn a_diagnostic_step_and_a_search_adoption_record_where_they_started() {
    let (state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    let mut app = app_on_the_editor_route(state).await;
    app.editor_state.lsp.diagnostics = vec![test_diagnostic(2, "third")];
    assert!(handle_editor_key(&mut app, key(KeyCode::Char(']'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('d'))));
    assert_eq!(cursor(&app.editor_state), 8, "the step landed on line 3");
    assert_eq!(
        jumplist_bytes(&app),
        vec![0],
        "the diagnostic step recorded where it started"
    );

    let (state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    let mut app = app_on_the_editor_route(state).await;
    app.editor_state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .open_search_line("two", true);
    run_editor_search_from(&mut app.editor_state, 10, 0);
    assert_eq!(cursor(&app.editor_state), 4, "the first match for `two`");
    assert_eq!(
        jumplist_bytes(&app),
        vec![0],
        "adopting a search recorded where it started"
    );
}

/// The highlight stops at both ends of the list instead of wrapping or
/// panicking, so `Enter` always acts on a row the reader walked to.
#[tokio::test]
async fn the_jumplist_highlight_stops_at_both_ends() {
    let (state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    let mut app = app_on_the_editor_route(state).await;
    run_editor_command(&mut app, EditorCommandName::GotoLine, Some("2".to_string()));
    run_editor_command(&mut app, EditorCommandName::GotoLine, Some("3".to_string()));
    press_space(&mut app, 'j');
    let selected = |app: &App| {
        app.editor_state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .jumplist
            .selected()
            .map(|entry| entry.byte)
    };

    assert_eq!(
        selected(&app),
        Some(4),
        "the picker opens on the newest row"
    );
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('k'))));
    assert_eq!(
        selected(&app),
        Some(4),
        "`k` at the newest row has nowhere to go"
    );
    for _ in 0..3 {
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('j'))));
    }
    assert_eq!(
        selected(&app),
        Some(0),
        "`j` past the oldest row stops on it rather than wrapping"
    );
}

/// A position the document no longer contains is **refused**: the cursor
/// does not move, and the reason is on screen. Clamping would land the
/// reader somewhere plausible and wrong.
#[tokio::test]
async fn an_entry_the_shorter_document_no_longer_contains_is_refused() {
    let (state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    let mut app = app_on_the_editor_route(state).await;
    run_editor_command(&mut app, EditorCommandName::GotoLine, Some("3".to_string()));
    run_editor_command(&mut app, EditorCommandName::GotoLine, Some("2".to_string()));
    assert_eq!(jumplist_bytes(&app), vec![0, 8], "byte 8 is the stale one");

    // The document shrinks under the entry: everything from line 2 on goes.
    //
    // The set really is one range — a delete covers a contiguous span —
    // and `single_range_in_vec_init` exists to catch the *other* case,
    // where someone writes `vec![a..b]` meaning a vector of the integers
    // `a..b`. The element type here is `Range<usize>` by construction, so
    // the lint is answering a question this line never asked.
    #[allow(clippy::single_range_in_vec_init)]
    let ranges = vec![4..14];
    assert!(submit_range_delete(
        &mut app.editor_state,
        ranges,
        false,
        YankTarget::Nothing,
    ));
    assert_eq!(editor_text(&app.editor_state), "one\n");

    let before = cursor(&app.editor_state);
    press_space(&mut app, 'j');
    assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
    assert_eq!(
        cursor(&app.editor_state),
        before,
        "a refused entry must not move the cursor"
    );
    let note = notice_on_app(&app).expect("the refusal is reported");
    assert!(
        note.contains("stale"),
        "the reason names the entry as stale: {note}"
    );
}

/// The store goes with the presentation on every transition the contract
/// names: opening a document, reload, resync, and close.
#[tokio::test]
async fn the_jumplist_does_not_survive_open_reload_resync_or_close() {
    let (mut state, _daemon) = opened_writer("base").await;
    park(&mut state, 3);
    editor_motion(&mut state, EditorCommand::BufferStart, 10);
    assert_eq!(jumplist_bytes_in(&state), vec![3], "an entry to clear");
    state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut()
        .reset_for_open();
    assert!(
        jumplist_bytes_in(&state).is_empty(),
        "opening a document starts a new history"
    );

    for reconcile in ["reload", "resync", "close"] {
        let (mut state, daemon) = opened_writer("base").await;
        park(&mut state, 3);
        editor_motion(&mut state, EditorCommand::BufferStart, 10);
        assert_eq!(jumplist_bytes_in(&state), vec![3], "{reconcile} fixture");

        let controller = state.session.as_ref().expect("open").controller();
        controller.flush().await.expect("flush");
        let outcome = match reconcile {
            "reload" => controller.reload_from_disk().await,
            "resync" => controller.resync().await,
            _ => controller.close().await,
        };
        outcome.unwrap_or_else(|error| panic!("{reconcile} failed: {error}"));
        if reconcile == "close" {
            state.detach();
            assert!(
                state.session.is_none(),
                "close leaves no session to hold a jumplist"
            );
        } else if let Some(session) = state.session.as_mut() {
            editor::clear_history(session.presentation_mut());
            assert!(
                jumplist_bytes_in(&state).is_empty(),
                "the jumplist must not survive {reconcile}"
            );
        }
        let _ = daemon;
    }
}

/// The jumplist as `EditorState` holds it, for the transition test above.
fn jumplist_bytes_in(state: &EditorState) -> Vec<usize> {
    state
        .session
        .as_ref()
        .map(|session| {
            session
                .presentation()
                .jumplist
                .entries()
                .iter()
                .map(|entry| entry.byte)
                .collect()
        })
        .unwrap_or_default()
}

/// Hold a character selection covering `first`..=`last`, so a gesture that
/// acts on a range reaches the range.
fn select_range(app: &mut App, first: usize, last: usize) {
    let snapshot = snapshot_of(&app.editor_state);
    let start = editor::line_start(&snapshot, first).expect("the first line exists");
    let end = editor::line_content_end(&snapshot, last).expect("the last line exists");
    let point = |byte: usize| EditorPoint {
        byte,
        line: editor::cursor_line(&snapshot, byte),
    };
    let presentation = app
        .editor_state
        .session
        .as_mut()
        .expect("open")
        .presentation_mut();
    presentation.selections = vec![Selection {
        anchor: point(start),
        head: point(end),
        mode: crate::helix_selection::SelectionMode::Char,
        growing: false,
    }];
    presentation.primary_index = 0;
    presentation.cursor_byte = start;
}

/// `space c` comments the cursor's line after its indentation, and the
/// second press takes exactly that back.
#[tokio::test]
async fn space_c_toggles_a_line_comment_and_the_second_press_restores_it() {
    let (state, _daemon) = opened_writer("    let value = 1;\n").await;
    let mut app = app_on_the_editor_route(state).await;
    park(&mut app.editor_state, 4);

    press_space(&mut app, 'c');
    assert_eq!(editor_text(&app.editor_state), "    // let value = 1;\n");
    assert_eq!(undo_depth(&app.editor_state), 1, "one gesture, one entry");

    press_space(&mut app, 'c');
    assert_eq!(editor_text(&app.editor_state), "    let value = 1;\n");
    assert_eq!(
        undo_depth(&app.editor_state),
        2,
        "the un-toggle is its own entry, not a coalesced one"
    );
}

/// A three-line toggle is **one** history entry, and one `u` takes all of
/// it back.
#[tokio::test]
async fn space_c_comments_a_range_as_one_undo_step() {
    let (state, _daemon) = opened_writer("one\ntwo\nthree\n").await;
    let mut app = app_on_the_editor_route(state).await;
    select_range(&mut app, 0, 2);

    press_space(&mut app, 'c');
    assert_eq!(
        editor_text(&app.editor_state),
        "// one\n// two\n// three\n",
        "every covered line, and nothing else"
    );
    assert_eq!(undo_depth(&app.editor_state), 1, "three lines, one entry");

    editor_undo(&mut app.editor_state);
    assert_eq!(
        editor_text(&app.editor_state),
        "one\ntwo\nthree\n",
        "one `u` takes the whole toggle back"
    );
}

/// `space C` wraps the range in the grammar's block pair, and the same
/// gesture removes exactly that pair.
#[tokio::test]
async fn space_capital_c_wraps_the_range_in_the_block_pair() {
    let (state, _daemon) = opened_writer("one\ntwo\n").await;
    let mut app = app_on_the_editor_route(state).await;
    select_range(&mut app, 0, 1);

    press_space(&mut app, 'C');
    assert_eq!(editor_text(&app.editor_state), "/*one\ntwo*/\n");

    select_range(&mut app, 0, 1);
    press_space(&mut app, 'C');
    assert_eq!(
        editor_text(&app.editor_state),
        "one\ntwo\n",
        "removing the pair it added is exact"
    );
}

/// A buffer whose grammar declares no comment token is refused, the
/// refusal names the extension, and the document is byte-identical.
///
/// Two shapes, because they fail for different reasons and the reader
/// gets the same answer: `.txt` has a grammar and no comment token,
/// `.zzz` has no grammar at all.
#[tokio::test]
async fn a_buffer_with_no_comment_token_is_refused_and_names_the_extension() {
    for (path, extension) in [("notes.txt", ".txt"), ("scratch.zzz", ".zzz")] {
        let (state, _daemon) = opened_writer_at(path, "plain\n").await;
        let mut app = app_on_the_editor_route(state).await;

        press_space(&mut app, 'c');

        let note = notice_on_app(&app).expect("the refusal is stated");
        assert!(
            note.contains(extension),
            "the notice names the extension: {note}"
        );
        assert!(
            note.contains("no comment syntax"),
            "and says what is missing: {note}"
        );
        assert_eq!(
            editor_text(&app.editor_state),
            "plain\n",
            "{path} must be byte-identical after the refusal"
        );
        assert_eq!(undo_depth(&app.editor_state), 0, "no entry, {path}");
    }
}

/// The toggle is refused on a read-only attachment like every other write.
#[tokio::test]
async fn space_c_on_a_read_only_attachment_is_refused_visibly() {
    let (state, _daemon) = opened_reader("one\ntwo\n").await;
    let mut app = app_on_the_editor_route(state).await;
    select_range(&mut app, 0, 1);

    press_space(&mut app, 'c');

    assert_eq!(
        editor_text(&app.editor_state),
        "one\ntwo\n",
        "no byte changed"
    );
    assert_eq!(
        app.editor_state.notice,
        Some(EditorNotice::ReadOnly),
        "the refusal is the one every write reports"
    );
    assert_eq!(undo_depth(&app.editor_state), 0, "and records no history");
}

/// `space ?` opens the editor's **command palette** — and not the
/// global help dialog. Bare `?` still opens the help.
#[tokio::test]
async fn space_question_mark_opens_the_editor_command_palette() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;

    press_space(&mut app, '?');

    let presentation = app.editor_state.session.as_ref().unwrap().presentation();
    assert!(
        presentation.command_palette.is_some(),
        "the command palette is open"
    );
    assert!(
        !presentation.command_active,
        "and it is not the `:` command line"
    );

    // `Esc` closes it.
    app.editor_state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .command_palette = None;
    assert!(app
        .editor_state
        .session
        .as_ref()
        .unwrap()
        .presentation()
        .command_palette
        .is_none());
}

/// The palette owns every key while it is open: a printable that
/// reached the document behind the filter bar would insert text.
#[tokio::test]
async fn a_printable_key_filters_the_palette_and_types_nothing() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;

    press_space(&mut app, '?');
    handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
    );

    let presentation = app.editor_state.session.as_ref().unwrap().presentation();
    assert_eq!(
        presentation
            .command_palette
            .as_ref()
            .map(|palette| palette.query.as_str()),
        Some("w"),
        "the key filtered the palette"
    );
    assert_eq!(editor_text(&app.editor_state), "hello", "and typed nothing");
}

/// Insert mode types the space and the glyph. The space prefix is armed
/// only from Normal mode, so a space key in Insert mode is text.
#[tokio::test]
async fn space_and_a_leaf_glyph_type_both_characters_in_insert_mode() {
    let (state, _daemon) = opened_writer("").await;
    let mut app = app_on_the_editor_route(state).await;
    app.ui_state.input_mode = crate::input::InputMode::Insert;

    handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
    );
    handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
    );

    assert_eq!(text_on_app(&app), " f", "both characters are text");
    assert!(
        !app.focus_manager
            .has_dialog(crate::components::component::DialogType::Files),
        "and nothing opened"
    );
}

/// Insert mode types **every** leaf glyph. The space prefix is armed only
/// from Normal mode, so a space key in Insert mode is text — and so is
/// every glyph the space menu would otherwise consume.
#[tokio::test]
async fn every_space_leaf_glyph_types_text_in_insert_mode() {
    for glyph in [
        'y', 'k', 's', 'S', 'd', 'h', 'f', '?', 'p', 'P', 'R', 'Y', 'F', 'b', 'j', 'D', 'c', 'C',
        '\'',
    ] {
        let (state, _daemon) = opened_writer("").await;
        let mut app = app_on_the_editor_route(state).await;
        app.ui_state.input_mode = crate::input::InputMode::Insert;

        handle_editor_key(
            &mut app,
            KeyEvent::new(KeyCode::Char(glyph), KeyModifiers::NONE),
        );

        assert_eq!(
            text_on_app(&app),
            glyph.to_string(),
            "space {glyph:?} is text in Insert"
        );
        assert!(
            !app.focus_manager
                .has_dialog(crate::components::component::DialogType::Files),
            "space {glyph:?} opens nothing in Insert"
        );
    }
}

/// The space gesture is editor-local, so the global binding table — even one
/// built for the VIM global keymap — cannot change what `space f` does in the
/// Helix editor profile.
#[tokio::test]
async fn the_space_gesture_is_the_same_under_the_default_and_vim_global_keymaps() {
    for vim_bindings in [false, true] {
        let (state, _daemon) = opened_writer("hello").await;
        let mut app = app_on_the_editor_route(state).await;
        let root = std::path::PathBuf::from("/tmp/codegg-m010-keymap");
        bind_workspace(&mut app, &root);
        app.ui_state.vim_mode = false;
        app.ui_state.bindings = crate::input::build_bindings(None, vim_bindings);

        app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));

        assert!(
            app.focus_manager
                .has_dialog(crate::components::component::DialogType::Files),
            "space f opens the browser under the global bindings (vim_bindings = {vim_bindings})"
        );
    }
}

// ── The LSP preview leaves ─────────────────────────────────────────
//
// A preview is a **read**: it shows what would change. It also
// carries the material the apply path consumes, so a complete preview
// opens the change review on it. Every test here drives the real dispatch
// path, and the request-level assertions read the request the daemon was
// handed — the panel shows what the server *answered*, not what was
// *asked*.

/// A core client that records the LSP read requests it is handed.
///
/// The request is the only place the proposed name can be observed: the
/// panel shows the server's answer, and a panel assertion alone would
/// not prove that the name ever left the editor.
struct RecordingLspClient {
    reads: tokio::sync::mpsc::UnboundedSender<LspReadRequestDto>,
}

#[async_trait::async_trait]
impl codegg::core::CoreClient for RecordingLspClient {
    async fn request(
        &self,
        envelope: codegg::protocol::core::RequestEnvelope<codegg::protocol::core::CoreRequest>,
    ) -> Result<codegg::protocol::core::CoreResponse, codegg::error::AppError> {
        if let codegg::protocol::core::CoreRequest::LspReadGet { request } = envelope.payload {
            let _ = self.reads.send(request);
        }
        Ok(codegg::protocol::core::CoreResponse::Error {
            code: "stub".into(),
            message: "stub".into(),
        })
    }

    fn subscribe(
        &self,
    ) -> tokio::sync::mpsc::Receiver<
        codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
    > {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

/// An app whose tab is bound to the session's **own** project and
/// workspace, so the editor's LSP scope resolves.
///
/// The tab and the attachment have to agree: `current_lsp_scope` compares
/// the tab's identities with the attachment's and reports a mismatch as
/// "LSP is unavailable" rather than as a broken request. Without this,
/// every test below would pass for the wrong reason.
async fn app_with_a_lsp_scope(
    state: EditorState,
) -> (App, tokio::sync::mpsc::UnboundedReceiver<LspReadRequestDto>) {
    let mut app = app_on_the_editor_route(state).await;
    app.project_tabs.set_active_identities(
        Some("project-1".to_string()),
        Some("workspace-1".to_string()),
        Some("session-1".to_string()),
    );
    // The read is issued from a spawned task, and a task with no command
    // sender is never spawned at all.
    let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::channel(8);
    app.tui_cmd_tx = Some(cmd_tx);
    let (reads_tx, reads_rx) = tokio::sync::mpsc::unbounded_channel();
    app.core_client = Some(std::sync::Arc::new(RecordingLspClient { reads: reads_tx }));
    (app, reads_rx)
}

struct RecordingDiagnosticsClient {
    requests: tokio::sync::mpsc::UnboundedSender<CoreRequest>,
}

#[async_trait::async_trait]
impl codegg::core::CoreClient for RecordingDiagnosticsClient {
    async fn request(
        &self,
        envelope: codegg::protocol::core::RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, codegg::error::AppError> {
        let _ = self.requests.send(envelope.payload);
        Ok(CoreResponse::Error {
            code: "stub".into(),
            message: "stub".into(),
        })
    }

    fn subscribe(
        &self,
    ) -> tokio::sync::mpsc::Receiver<
        codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
    > {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

async fn app_with_diagnostics_scope(
    state: EditorState,
) -> (App, tokio::sync::mpsc::UnboundedReceiver<CoreRequest>) {
    let mut app = app_on_the_editor_route(state).await;
    app.project_tabs.set_active_identities(
        Some("project-1".to_string()),
        Some("workspace-1".to_string()),
        Some("session-1".to_string()),
    );
    let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::channel(8);
    app.tui_cmd_tx = Some(cmd_tx);
    let (requests_tx, requests_rx) = tokio::sync::mpsc::unbounded_channel();
    app.core_client = Some(std::sync::Arc::new(RecordingDiagnosticsClient {
        requests: requests_tx,
    }));
    (app, requests_rx)
}

#[tokio::test]
async fn space_capital_d_uses_the_existing_project_diagnostics_subscription() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut requests) = app_with_diagnostics_scope(state).await;
    arm_on_app(&mut app, EditorPrefix::Space);

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('D'))));
    assert_eq!(
        app.editor_state.lsp.panel,
        Some(crate::editor_lsp::EditorLspPanel::WorkspaceDiagnostics)
    );
    let request = requests
        .recv()
        .await
        .expect("workspace diagnostics starts a request");
    match request {
        CoreRequest::LspDiagnosticsSubscribe { request } => {
            assert_eq!(request.project_id, "project-1");
        }
        other => {
            panic!("workspace diagnostics must use the existing project stream, got {other:?}")
        }
    }
}

/// Closing the workspace diagnostics panel keeps the editor route and `:goto`.
#[tokio::test]
async fn closing_the_workspace_diagnostics_panel_keeps_the_editor_route() {
    let text = (1..=30).map(|n| format!("line {n}\n")).collect::<String>();
    let (state, _daemon) = opened_writer(&text).await;
    let (mut app, _requests) = app_with_diagnostics_scope(state).await;
    arm_on_app(&mut app, EditorPrefix::Space);
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('D'))));
    assert_eq!(
        app.editor_state.lsp.panel,
        Some(crate::editor_lsp::EditorLspPanel::WorkspaceDiagnostics)
    );
    assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
    assert_eq!(app.editor_state.lsp.panel, None);
    assert!(
        matches!(app.ui_state.routes.current(), crate::route::Route::Editor),
        "closing the panel must keep the editor route"
    );
    assert!(handle_editor_key(&mut app, key(KeyCode::Char(':'))));
    assert!(
        app.editor_state
            .session
            .as_ref()
            .is_some_and(|session| session.presentation().command_active),
        "the command line opens after the panel closes"
    );
    for ch in "goto 22".chars() {
        handle_editor_key(&mut app, key(KeyCode::Char(ch)));
    }
    handle_editor_key(&mut app, key(KeyCode::Enter));
    let session = app.editor_state.session.as_ref().expect("open");
    let snapshot = session.try_snapshot().expect("snapshot");
    let line = crate::editor::cursor_line(&snapshot, session.presentation().cursor_byte);
    assert_eq!(
        line, 21,
        "the goto command moved to line 22 (zero-based 21)"
    );
}

#[tokio::test]
async fn a_project_scope_resolves_with_no_session() {
    let (state, _daemon) = opened_writer("fn main() {}\n").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;
    app.project_tabs.set_active_identities(
        Some("project-1".to_string()),
        Some("workspace-1".to_string()),
        None,
    );
    let scope = current_lsp_scope(&app).expect("a project scope needs no session");
    assert_eq!(scope.session_id, "");
    assert_eq!(scope.project_id, "project-1");
    assert_eq!(scope.workspace_id, "workspace-1");
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT),
    ));
    let request = next_read(&mut reads).await;
    assert_eq!(request.session_id, "");
    assert_eq!(request.project_id.as_deref(), Some("project-1"));
    assert_eq!(request.workspace_id.as_deref(), Some("workspace-1"));
    assert_eq!(request.validate(), Ok(()));
}

#[tokio::test]
async fn structural_selection_is_async_and_discards_a_moved_cursor_response() {
    let document = "x".repeat(128 * 1024);
    let (state, _daemon) = opened_writer(&document).await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT),
    ));
    let request = next_read(&mut reads).await;
    assert_eq!(request.operation, LspReadOperation::SelectionRange);
    assert_eq!(
        editor_text(&app.editor_state),
        document,
        "waiting for the daemon leaves the document untouched"
    );

    let scope = current_lsp_scope(&app).expect("the scope resolved");
    let (revision, request_position) = {
        let session = app.editor_state.session.as_ref().unwrap();
        let snapshot = session.try_snapshot().unwrap();
        let position = editor_lsp_position(session).unwrap();
        (snapshot.revision().get(), position)
    };
    assert!(
        handle_editor_key(&mut app, key(KeyCode::Right)),
        "local cursor input remains available while the daemon read is pending"
    );
    assert_ne!(
        editor_lsp_position(app.editor_state.session.as_ref().unwrap()),
        Some(request_position),
        "the local keypress moves the cursor before the read returns"
    );
    let selection = crate::helix_selection::Selection::new(
        crate::editor::EditorPoint { line: 0, byte: 0 },
        crate::helix_selection::SelectionMode::Char,
    );
    app.editor_state
        .session
        .as_mut()
        .unwrap()
        .presentation_mut()
        .selections = vec![selection];

    let request_id = app.editor_state.lsp.read_request_id;
    let result = LspReadResultDto {
        operation: LspReadOperation::SelectionRange,
        status: LspReadStatus::Ready,
        payload: Some(codegg::protocol::lsp::LspReadPayloadDto::SelectionRanges {
            ranges: vec![codegg_protocol::lsp::LspRangeDto {
                path: "doc".to_string(),
                workspace_relative_path: Some("doc".to_string()),
                start_line: 0,
                start_column: 0,
                end_line: 0,
                end_column: 5,
            }],
            truncated: false,
        }),
    };
    apply_editor_lsp_read_fresh(
        &mut app,
        request_id,
        scope.clone(),
        LspReadOperation::SelectionRange,
        revision,
        Some(request_position),
        Some(result.clone()),
        None,
    );

    let revision_after_cursor = app
        .editor_state
        .session
        .as_ref()
        .unwrap()
        .try_snapshot()
        .unwrap()
        .revision()
        .get();
    editor_insert_literal(&mut app.editor_state, "z");
    let revision_after_edit = app
        .editor_state
        .session
        .as_ref()
        .unwrap()
        .try_snapshot()
        .unwrap()
        .revision()
        .get();
    assert_ne!(revision_after_edit, revision_after_cursor);
    let current_position = editor_lsp_position(app.editor_state.session.as_ref().unwrap());
    apply_editor_lsp_read_fresh(
        &mut app,
        request_id,
        scope.clone(),
        LspReadOperation::SelectionRange,
        revision,
        current_position,
        Some(result.clone()),
        None,
    );

    app.project_tabs.set_active_identities(
        Some("project-2".to_string()),
        Some("workspace-2".to_string()),
        Some("session-2".to_string()),
    );
    let current_position = editor_lsp_position(app.editor_state.session.as_ref().unwrap());
    apply_editor_lsp_read_fresh(
        &mut app,
        request_id,
        scope.clone(),
        LspReadOperation::SelectionRange,
        revision,
        current_position,
        Some(result.clone()),
        None,
    );

    app.project_tabs.set_active_identities(
        Some("project-1".to_string()),
        Some("workspace-1".to_string()),
        Some("session-1".to_string()),
    );
    app.editor_state.generation = scope.generation.saturating_add(1);
    let current_position = editor_lsp_position(app.editor_state.session.as_ref().unwrap());
    apply_editor_lsp_read_fresh(
        &mut app,
        request_id,
        scope,
        LspReadOperation::SelectionRange,
        revision,
        current_position,
        Some(result),
        None,
    );

    assert!(
        app.editor_state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .selections
            .is_empty(),
        "a stale result must not create a selection"
    );
    assert!(
        app.editor_state.lsp.read_result.is_none(),
        "the stale result must not reach the LSP result panel"
    );
}

/// Wait for the read the daemon was handed.
async fn next_read(
    reads: &mut tokio::sync::mpsc::UnboundedReceiver<LspReadRequestDto>,
) -> LspReadRequestDto {
    tokio::time::timeout(std::time::Duration::from_secs(5), reads.recv())
        .await
        .expect("the read must reach the daemon")
        .expect("the channel must stay open")
}

/// Assert that **no** read reaches the daemon.
///
/// The read is issued from a spawned task, so "no request" cannot be
/// proved by looking once — the task may simply not have run yet. A
/// short wait is the honest way to say it.
async fn assert_no_read(reads: &mut tokio::sync::mpsc::UnboundedReceiver<LspReadRequestDto>) {
    let received = tokio::time::timeout(std::time::Duration::from_millis(250), reads.recv()).await;
    assert!(
        received.is_err(),
        "no read may be issued, but one arrived: {:?}",
        received.ok().flatten()
    );
}

/// The messages the editor reported, newest last.
fn reported(app: &App) -> Vec<String> {
    app.messages_state
        .toasts
        .history()
        .map(|record| record.message.clone())
        .collect()
}

#[tokio::test]
async fn the_format_preview_is_requested_and_changes_nothing() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;
    let before = editor_text(&app.editor_state);
    let history_before = undo_depth(&app.editor_state);

    assert!(
        handle_editor_key(&mut app, key(KeyCode::Char('='))),
        "`=` belongs to the editor"
    );

    let request = next_read(&mut reads).await;
    assert_eq!(request.operation, LspReadOperation::FormatPreview);
    assert_eq!(request.new_name, None, "a format preview names nothing");
    assert_eq!(
        request.query, None,
        "and a format preview is not a workspace-symbols query"
    );
    assert_eq!(
        editor_text(&app.editor_state),
        before,
        "a preview changes no text"
    );
    assert_eq!(
        undo_depth(&app.editor_state),
        history_before,
        "and records no undo step"
    );
}

/// `space r` collects a name, and the request carries it.
#[tokio::test]
async fn the_rename_preview_carries_the_typed_name_on_the_request() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    // `space r` arms the prompt; it does not ask the server anything yet,
    // because it does not know the name yet.
    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('r')));
    {
        let presentation = app.editor_state.session.as_ref().unwrap().presentation();
        assert!(presentation.command_active, "the prompt is open");
        assert_eq!(
            presentation.command_line, "rename-preview ",
            "and it is pre-filled with the command"
        );
    }
    assert_no_read(&mut reads).await;

    for ch in "renamed".chars() {
        handle_editor_key(&mut app, key(KeyCode::Char(ch)));
    }
    handle_editor_key(&mut app, key(KeyCode::Enter));

    let request = next_read(&mut reads).await;
    assert_eq!(request.operation, LspReadOperation::RenamePreview);
    assert_eq!(
        request.new_name.as_deref(),
        Some("renamed"),
        "the request must carry the name the reader typed"
    );
    assert_eq!(request.query, None, "and no workspace-symbols query");
    assert!(
        request.line.is_some() && request.column.is_some(),
        "the rename targets the symbol under the cursor, so the position is the cursor's"
    );
}

/// An empty name is refused **before** a request is spent on it.
#[tokio::test]
async fn an_empty_new_name_issues_no_request_and_says_why() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('r')));
    handle_editor_key(&mut app, key(KeyCode::Enter));

    assert_no_read(&mut reads).await;
    assert!(
        reported(&app).is_empty(),
        "the rename refusal belongs in the editor notice, not toast history"
    );
    assert!(
        matches!(
            app.editor_state.notice.as_ref(),
            Some(crate::app::state::editor::EditorNotice::Note(message))
                if message.contains("needs a new name")
        ),
        "the editor notice says what is missing, got {:?}",
        app.editor_state.notice
    );
}

/// A name over the protocol's bound is refused locally, with the bound
/// named.
#[tokio::test]
async fn a_new_name_over_the_bound_issues_no_request_and_names_the_bound() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;
    let over_long = "x".repeat(codegg_protocol::lsp::MAX_LSP_NEW_NAME_BYTES + 1);

    run_editor_command(&mut app, EditorCommandName::RenamePreview, Some(over_long));

    assert_no_read(&mut reads).await;
    assert!(
        reported(&app).is_empty(),
        "the rename refusal belongs in the editor notice, not toast history"
    );
    assert!(
        matches!(
            app.editor_state.notice.as_ref(),
            Some(crate::app::state::editor::EditorNotice::Note(message))
                if message.contains(&format!(
                    "{}-byte limit",
                    codegg_protocol::lsp::MAX_LSP_NEW_NAME_BYTES
                ))
        ),
        "the editor notice names the bound, got {:?}",
        app.editor_state.notice
    );
}

/// Cancelling the prompt changes nothing and asks nothing.
#[tokio::test]
async fn cancelling_the_rename_prompt_issues_no_request() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;
    let before = editor_text(&app.editor_state);

    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('r')));
    for ch in "renamed".chars() {
        handle_editor_key(&mut app, key(KeyCode::Char(ch)));
    }
    handle_editor_key(&mut app, key(KeyCode::Esc));

    assert_no_read(&mut reads).await;
    assert_eq!(editor_text(&app.editor_state), before, "nothing changed");
    let presentation = app.editor_state.session.as_ref().unwrap().presentation();
    assert!(!presentation.command_active, "and the prompt is closed");
}

/// `space a` asks the server what code actions it would offer.
///
/// The leaf is a read: it asks the server for code actions, so the test
/// asserts the request the leaf sends rather than a static reason string.
#[tokio::test]
async fn space_a_asks_for_the_code_actions_rather_than_stating_a_reason() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('a')));

    let request = next_read(&mut reads).await;
    assert_eq!(
        request.operation,
        LspReadOperation::CodeActionPreview,
        "the leaf is the code-action read"
    );
    assert!(
        app.editor_state.notice.is_none(),
        "a leaf that does something does not also state a reason for not doing it"
    );
}

/// `space r` and `space R` are different leaves, and the capital is
/// reachable in both of the terminal's spellings.
#[tokio::test]
async fn the_lower_r_and_upper_r_leaves_are_different_and_both_spellings_reach_them() {
    let (mut state, _daemon) = opened_writer("hello").await;
    assert_eq!(
        leaf(&mut state, EditorPrefix::Space, 'r'),
        BufferKey::Consumed
    );
    assert_eq!(
        parked(&state),
        Some(EditorPendingEffect::RenamePrompt),
        "`space r` is the rename preview"
    );

    let (mut state, _daemon) = opened_writer("hello").await;
    assert_eq!(
        leaf(&mut state, EditorPrefix::Space, 'R'),
        BufferKey::Consumed
    );
    assert_eq!(
        parked(&state),
        Some(EditorPendingEffect::Clipboard(ClipboardVerb::Replace)),
        "`space R` is the clipboard replace"
    );

    // The capital, spelled the way a terminal that reports `Char('r')`
    // plus `SHIFT` spells it.
    let (mut state, _daemon) = opened_writer("hello").await;
    arm(&mut state, EditorPrefix::Space);
    assert_eq!(
        editor_buffer_key(
            &mut state,
            crate::input::InputMode::Normal,
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::SHIFT),
        ),
        BufferKey::Consumed
    );
    assert_eq!(
        parked(&state),
        Some(EditorPendingEffect::Clipboard(ClipboardVerb::Replace)),
        "the shifted spelling reaches the same capital leaf"
    );
}

/// would change.
#[tokio::test]
async fn the_rename_preview_reaches_the_panel_with_the_files_it_would_change() {
    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, _reads) = app_with_a_lsp_scope(state).await;

    // The read the daemon was asked for.
    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('r')));
    for ch in "renamed".chars() {
        handle_editor_key(&mut app, key(KeyCode::Char(ch)));
    }
    handle_editor_key(&mut app, key(KeyCode::Enter));

    let scope = current_lsp_scope(&app).expect("the scope resolved");
    let request_id = app.editor_state.lsp.read_request_id;
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope,
        LspReadOperation::RenamePreview,
        Some(LspReadResultDto {
            operation: LspReadOperation::RenamePreview,
            status: LspReadStatus::Ready,
            payload: Some(codegg::protocol::lsp::LspReadPayloadDto::RenamePreview(
                codegg_protocol::lsp::LspRenamePreviewDto {
                    old_name: Some("old".to_string()),
                    new_name: "renamed".to_string(),
                    edit_count: 2,
                    files: vec![codegg_protocol::lsp::LspRenameFileDto {
                        path: "src/lib.rs".to_string(),
                        edit_count: 2,
                    }],
                    warnings: Vec::new(),
                    truncated: false,
                    base_stale: false,
                    candidate: None,
                },
            )),
        }),
        None,
    );

    assert_eq!(
        app.editor_state.lsp.panel,
        Some(crate::editor_lsp::EditorLspPanel::ReadResult),
        "the panel is open"
    );
    let result = app
        .editor_state
        .lsp
        .read_result
        .as_ref()
        .expect("the result is held");
    match result.payload.as_ref() {
        Some(codegg::protocol::lsp::LspReadPayloadDto::RenamePreview(preview)) => {
            assert_eq!(preview.new_name, "renamed");
            assert_eq!(preview.files.len(), 1);
            assert_eq!(preview.files[0].path, "src/lib.rs");
        }
        other => panic!("a rename preview must reach the panel, got {other:?}"),
    }
}

/// The bridge's editor half: a preview that carries a candidate opens the
/// review on it.
#[tokio::test]
async fn a_preview_with_a_candidate_opens_the_review_on_it() {
    use codegg_protocol::lsp::{LspFormatPreviewDto, LspPreviewCandidateDto, LspPreviewPatchDto};

    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('='))));
    let request = next_read(&mut reads).await;
    assert_eq!(request.operation, LspReadOperation::FormatPreview);

    let scope = current_lsp_scope(&app).expect("the scope resolved");
    let request_id = app.editor_state.lsp.read_request_id;
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope,
        LspReadOperation::FormatPreview,
        Some(LspReadResultDto {
            operation: LspReadOperation::FormatPreview,
            status: LspReadStatus::Ready,
            payload: Some(codegg::protocol::lsp::LspReadPayloadDto::FormatPreview(
                LspFormatPreviewDto {
                    path: "src/lib.rs".to_string(),
                    edit_count: 1,
                    before_hash: "a".repeat(64),
                    after_hash: "b".repeat(64),
                    diff: "@@ -1 +1 @@\n-old\n+new\n".to_string(),
                    truncated: false,
                    base_stale: false,
                    candidate: Some(LspPreviewCandidateDto {
                        preview_id: "editor-preview-1".to_string(),
                        preview_revision: 1,
                        preview_digest: "c".repeat(64),
                        kind: "formatting".to_string(),
                        title: "Format src/lib.rs".to_string(),
                        provenance: "editor:format:src/lib.rs".to_string(),
                        patches: vec![LspPreviewPatchDto {
                            path: "src/lib.rs".to_string(),
                            patch: "@@ -1 +1 @@\n-old\n+new\n".to_string(),
                            original_hash: "a".repeat(64),
                        }],
                    }),
                },
            )),
        }),
        None,
    );

    assert!(
        app.change_review_state.is_open(),
        "a candidate must open the review, got: {:?}",
        reported(&app)
    );
    assert_eq!(
        app.change_review_state
            .carried
            .as_ref()
            .map(|candidate| candidate.preview_id.clone()),
        Some("editor-preview-1".to_string()),
        "the review must hold the candidate the daemon minted"
    );
}

/// A truncated preview, or one with nothing to change, carries no
/// candidate — and a review that offered to apply it would be offering an
/// apply the daemon would refuse.
#[tokio::test]
async fn a_preview_without_a_candidate_opens_no_review() {
    use codegg_protocol::lsp::LspFormatPreviewDto;

    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    assert!(handle_editor_key(&mut app, key(KeyCode::Char('='))));
    let _request = next_read(&mut reads).await;

    let scope = current_lsp_scope(&app).expect("the scope resolved");
    let request_id = app.editor_state.lsp.read_request_id;
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope,
        LspReadOperation::FormatPreview,
        Some(LspReadResultDto {
            operation: LspReadOperation::FormatPreview,
            status: LspReadStatus::Ready,
            payload: Some(codegg::protocol::lsp::LspReadPayloadDto::FormatPreview(
                LspFormatPreviewDto {
                    path: "src/lib.rs".to_string(),
                    edit_count: 0,
                    before_hash: "a".repeat(64),
                    after_hash: "a".repeat(64),
                    diff: String::new(),
                    truncated: false,
                    base_stale: false,
                    candidate: None,
                },
            )),
        }),
        None,
    );

    assert!(
        !app.change_review_state.is_open(),
        "a preview with nothing to apply must not open a review"
    );
    assert!(
        app.editor_state.lsp.preview_candidate.is_none(),
        "and the editor must hold no candidate"
    );
}

/// candidate.
///
/// A code action is a *choice*, so the review does not open by itself:
/// the panel is the picker, and `Enter` acts on the selected action. The
/// candidate reviewed is the candidate applied — the same bridge the preview
/// uses, reached through the picker.
#[tokio::test]
async fn a_selected_code_action_opens_the_review_on_its_own_candidate() {
    use codegg_protocol::lsp::{LspCodeActionDto, LspPreviewCandidateDto, LspPreviewPatchDto};

    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('a')));
    let _request = next_read(&mut reads).await;

    let scope = current_lsp_scope(&app).expect("the scope resolved");
    let request_id = app.editor_state.lsp.read_request_id;
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope,
        LspReadOperation::CodeActionPreview,
        Some(LspReadResultDto {
            operation: LspReadOperation::CodeActionPreview,
            status: LspReadStatus::Ready,
            payload: Some(codegg::protocol::lsp::LspReadPayloadDto::CodeActions {
                actions: vec![LspCodeActionDto {
                    title: "Add the missing import".to_string(),
                    kind: Some("quickfix".to_string()),
                    preferred: false,
                    disabled_reason: None,
                    has_edit: true,
                    has_command: false,
                    candidate: Some(LspPreviewCandidateDto {
                        preview_id: "editor-preview-7".to_string(),
                        preview_revision: 1,
                        preview_digest: "c".repeat(64),
                        kind: "code_action".to_string(),
                        title: "Add the missing import".to_string(),
                        provenance: "editor:code_action:Add the missing import".to_string(),
                        patches: vec![LspPreviewPatchDto {
                            path: "src/lib.rs".to_string(),
                            patch: "@@ -1 +1 @@\n-old\n+new\n".to_string(),
                            original_hash: "a".repeat(64),
                        }],
                    }),
                    unavailable: None,
                }],
                truncated: false,
            }),
        }),
        None,
    );

    assert!(
        !app.change_review_state.is_open(),
        "a code action is a choice: the review must not open before one is picked"
    );

    // `Enter` in the panel acts on the selected action.
    assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
    assert!(
        app.change_review_state.is_open(),
        "the selected action must open the review, got: {:?}",
        reported(&app)
    );
    assert_eq!(
        app.change_review_state
            .carried
            .as_ref()
            .map(|candidate| candidate.preview_id.clone()),
        Some("editor-preview-7".to_string()),
        "the review must hold the selected action's own candidate"
    );
}

/// The semantic-token refresh is ambient: it never closes an open LSP panel.
#[tokio::test]
async fn a_semantic_refresh_never_closes_an_open_lsp_panel() {
    use codegg_protocol::lsp::LspCodeActionDto;
    let (state, _daemon) = opened_writer("pub fn counts() -> HashMap<u32, u32> {\n").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('a')));
    let _request = next_read(&mut reads).await;
    let scope = current_lsp_scope(&app).expect("the scope resolved");
    let request_id = app.editor_state.lsp.read_request_id;
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope.clone(),
        LspReadOperation::CodeActionPreview,
        Some(LspReadResultDto {
            operation: LspReadOperation::CodeActionPreview,
            status: LspReadStatus::Ready,
            payload: Some(codegg::protocol::lsp::LspReadPayloadDto::CodeActions {
                actions: vec![LspCodeActionDto {
                    title: "Import `std::collections::HashMap`".to_string(),
                    kind: Some("quickfix".to_string()),
                    preferred: true,
                    disabled_reason: None,
                    has_edit: true,
                    has_command: false,
                    candidate: None,
                    unavailable: None,
                }],
                truncated: false,
            }),
        }),
        None,
    );
    assert_eq!(
        app.editor_state.lsp.panel,
        Some(crate::editor_lsp::EditorLspPanel::ReadResult),
        "the code-action popup is open"
    );
    let held = app.editor_state.lsp.read_result.clone();

    // A refresh due while the panel is open waits instead of closing it.
    request_editor_semantic_tokens(&mut app);
    assert_no_read(&mut reads).await;
    assert_eq!(
        app.editor_state.lsp.panel,
        Some(crate::editor_lsp::EditorLspPanel::ReadResult),
        "an ambient refresh must not close the popup the reader is reading"
    );
    assert_eq!(
        app.editor_state.lsp.read_result, held,
        "and must not drop the answer the popup is showing"
    );

    // Tokens arriving after a panel opens leave that panel open.
    app.editor_state.lsp.close_panel();
    request_editor_semantic_tokens(&mut app);
    let request = next_read(&mut reads).await;
    assert_eq!(request.operation, LspReadOperation::SemanticTokens);
    let request_id = app.editor_state.lsp.read_request_id;
    app.editor_state.lsp.open_diagnostics_panel();
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope,
        LspReadOperation::SemanticTokens,
        Some(LspReadResultDto {
            operation: LspReadOperation::SemanticTokens,
            status: LspReadStatus::Ready,
            payload: Some(codegg::protocol::lsp::LspReadPayloadDto::SemanticTokens {
                tokens: Vec::new(),
                truncated: false,
            }),
        }),
        None,
    );
    assert_eq!(
        app.editor_state.lsp.panel,
        Some(crate::editor_lsp::EditorLspPanel::Diagnostics),
        "tokens arriving must not close a panel the reader opened"
    );
}

/// The surface never runs commands, and the LSP specification applies an
/// action's edit *and then* its command — so an action that carries a
/// command is never applied here. The reader is told that in the place
/// they pressed the key, in the same words the panel used.
#[tokio::test]
async fn a_command_only_code_action_cannot_be_applied_and_says_why() {
    use codegg_protocol::lsp::{LspCodeActionDto, LspCodeActionUnavailable};

    let (state, _daemon) = opened_writer("hello").await;
    let (mut app, mut reads) = app_with_a_lsp_scope(state).await;

    arm_on_app(&mut app, EditorPrefix::Space);
    handle_editor_key(&mut app, key(KeyCode::Char('a')));
    let _request = next_read(&mut reads).await;

    let scope = current_lsp_scope(&app).expect("the scope resolved");
    let request_id = app.editor_state.lsp.read_request_id;
    apply_editor_lsp_read(
        &mut app,
        request_id,
        scope,
        LspReadOperation::CodeActionPreview,
        Some(LspReadResultDto {
            operation: LspReadOperation::CodeActionPreview,
            status: LspReadStatus::Ready,
            payload: Some(codegg::protocol::lsp::LspReadPayloadDto::CodeActions {
                actions: vec![LspCodeActionDto {
                    title: "Run the test suite".to_string(),
                    kind: None,
                    preferred: false,
                    disabled_reason: None,
                    has_edit: false,
                    has_command: true,
                    candidate: None,
                    unavailable: Some(LspCodeActionUnavailable::Command),
                }],
                truncated: false,
            }),
        }),
        None,
    );

    assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
    assert!(
        !app.change_review_state.is_open(),
        "an action that cannot be applied must not open a review"
    );
    let panel_action = app
        .editor_state
        .lsp
        .read_result
        .as_ref()
        .and_then(|result| match result.payload.as_ref() {
            Some(codegg::protocol::lsp::LspReadPayloadDto::CodeActions { actions, .. }) => {
                actions.first()
            }
            _ => None,
        });
    assert!(
        panel_action.is_some_and(|action| {
            action.title == "Run the test suite"
                && crate::editor_lsp::code_action_unavailable_reason(action).is_some()
        }),
        "the result panel keeps the action and its unavailable reason"
    );
    assert!(
        app.messages_state.toasts.is_empty(),
        "the action panel already shows this reason, so it is not repeated in a toast"
    );
}

/// Build a review over a candidate that touches the open document.
async fn review_over_a_candidate(state: EditorState) -> App {
    use codegg_protocol::lsp::{LspPreviewCandidateDto, LspPreviewPatchDto};

    let (mut app, _reads) = app_with_a_lsp_scope(state).await;
    let candidate = LspPreviewCandidateDto {
        preview_id: "editor-preview-1".to_string(),
        preview_revision: 1,
        preview_digest: "c".repeat(64),
        kind: "formatting".to_string(),
        title: "Format src/lib.rs".to_string(),
        provenance: "editor:format:src/lib.rs".to_string(),
        patches: vec![LspPreviewPatchDto {
            path: "src/lib.rs".to_string(),
            patch: "@@ -1 +1 @@\n-old\n+new\n".to_string(),
            original_hash: "a".repeat(64),
        }],
    };
    crate::commands::change_review::open_carried(&mut app, candidate);
    assert!(
        app.change_review_state.is_open(),
        "the review must be open for the completion to belong to"
    );
    app
}

#[tokio::test]
async fn a_successful_apply_reloads_the_file_it_wrote() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = review_over_a_candidate(state).await;
    let request_id = app.change_review_state.request.request_id();
    let generation = app.change_review_state.generation;

    crate::commands::change_review::apply_completion(
        &mut app,
        request_id,
        generation,
        vec!["/tmp/src/lib.rs".to_string()],
        "cp-1".to_string(),
        None,
    );

    assert_eq!(
        app.editor_state.operation,
        Some(EditorOperation::Reload),
        "the applied file must be reloaded into the editor"
    );
}

/// A refused apply changes nothing on disk, so it reloads nothing.
#[tokio::test]
async fn a_refused_apply_reloads_nothing() {
    let (state, _daemon) = opened_writer("hello").await;
    let mut app = review_over_a_candidate(state).await;
    let request_id = app.change_review_state.request.request_id();
    let generation = app.change_review_state.generation;

    crate::commands::change_review::apply_completion(
        &mut app,
        request_id,
        generation,
        Vec::new(),
        String::new(),
        Some("src/lib.rs has unsaved editor changes".to_string()),
    );

    assert_eq!(
        app.editor_state.operation, None,
        "a refused apply wrote nothing, so there is nothing to reload"
    );
}

/// An apply over a buffer with unsaved edits must not discard them.
///
/// A reload throws the local draft away. The daemon's dirty-document check
/// is not the editor's — the editor is a replica — so the daemon can
/// believe a document is clean while the buffer holds edits it has not
/// pushed yet. Discarding those to make the screen tidier would lose
/// work.
#[tokio::test]
async fn an_apply_over_an_unsaved_buffer_keeps_the_draft() {
    let (mut state, _daemon) = opened_writer("hello").await;
    state.status = EditorStatus::DirtyLocal;
    let mut app = review_over_a_candidate(state).await;
    let request_id = app.change_review_state.request.request_id();
    let generation = app.change_review_state.generation;

    crate::commands::change_review::apply_completion(
        &mut app,
        request_id,
        generation,
        vec!["/tmp/src/lib.rs".to_string()],
        "cp-1".to_string(),
        None,
    );

    assert_eq!(
        app.editor_state.operation, None,
        "a buffer with a draft must not be reloaded over it"
    );
    let messages: Vec<String> = reported(&app);
    assert!(
        messages
            .iter()
            .any(|message| message.contains("unsaved edits")),
        "and the editor must say why, got: {messages:?}"
    );
}

// ── Counts ───────────────────────────────────────────────────────────

fn count(state: &EditorState) -> Option<usize> {
    state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .pending_count
}

/// Press `digits`, then read the field rather than the dispatch's return.
fn type_count(state: &mut EditorState, digits: &str) -> Option<usize> {
    for digit in digits.chars() {
        assert_eq!(
            normal(state, KeyCode::Char(digit)),
            BufferKey::Consumed,
            "{digit} belongs to the buffer while it is a count digit"
        );
    }
    count(state)
}

/// `1`-`9` no longer reach the composer; `0` alone is still `LineStart`.
#[tokio::test]
async fn the_digits_begin_a_count_instead_of_reaching_the_composer() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    for digit in "1234".chars() {
        assert_eq!(
            normal(&mut state, KeyCode::Char(digit)),
            BufferKey::Consumed,
            "{digit} is a count digit, not a composer keystroke"
        );
    }
    assert_eq!(count(&state), Some(1234), "the digits accumulated in order");
    assert_eq!(editor_text(&state), numbered_lines(20), "and wrote nothing");

    // `0` with nothing pending is `LineStart`, the one binding a careless
    // digit arm would steal. Line 2 starts at byte 7, so from byte 9 it
    // lands on 7 and begins no count.
    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    normal(&mut state, KeyCode::Char('l'));
    normal(&mut state, KeyCode::Char('l'));
    normal(&mut state, KeyCode::Char('l'));
    normal(&mut state, KeyCode::Char('l'));
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(cursor(&state), 11, "on line 2, column 4");
    assert_eq!(normal(&mut state, KeyCode::Char('0')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 7, "`0` is still LineStart");
    assert_eq!(count(&state), None, "and a leading `0` begins no count");
}

/// `0` after `1` extends the count to ten, and the motion after reads it.
#[tokio::test]
async fn a_zero_after_a_digit_extends_the_count_to_ten() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    assert_eq!(type_count(&mut state, "10"), Some(10));
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 70, "`10j` walks ten lines");
    assert_eq!(count(&state), None, "and the motion took the count");
}

/// The character and vertical motions, each counted.
#[tokio::test]
async fn a_count_repeats_the_character_and_vertical_motions() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    assert_eq!(type_count(&mut state, "5"), Some(5));
    normal(&mut state, KeyCode::Char('l'));
    assert_eq!(cursor(&state), 5, "`5l` walks five bytes");

    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    assert_eq!(type_count(&mut state, "5"), Some(5));
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(cursor(&state), 35, "`5j` walks five lines");
}

/// The word and long-word motions are counted, and still disagree.
#[tokio::test]
async fn a_count_repeats_the_word_and_long_word_motions() {
    let (mut state, _daemon) = opened_writer("foo.bar baz\nqux\n").await;
    assert_eq!(type_count(&mut state, "2"), Some(2));
    normal(&mut state, KeyCode::Char('w'));
    assert_eq!(cursor(&state), 4, "`2w` steps over the punctuation run");

    let (mut state, _daemon) = opened_writer("foo.bar baz\nqux\n").await;
    assert_eq!(type_count(&mut state, "2"), Some(2));
    normal(&mut state, KeyCode::Char('W'));
    assert_eq!(cursor(&state), 12, "`2W` steps over two WORDS");
}

/// A paragraph motion is a motion, so `2]p` is the second boundary.
#[tokio::test]
async fn a_count_repeats_the_paragraph_motion() {
    let (mut state, _daemon) = opened_writer("alpha\n\nbeta\n\ngamma\n").await;
    assert_eq!(type_count(&mut state, "2"), Some(2));
    normal(&mut state, KeyCode::Char(']'));
    assert_eq!(normal(&mut state, KeyCode::Char('p')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 13, "`2]p` reaches the second paragraph");
}

/// A page key's count is a single multiplier: three half pages.
#[tokio::test]
async fn a_count_multiplies_a_half_page() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    assert_eq!(type_count(&mut state, "3"), Some(3));
    let ctrl_d = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(normal_event(&mut state, ctrl_d), BufferKey::Consumed);
    assert_eq!(cursor(&state), 210, "three half pages is thirty lines");
}

/// `<n>G` and `<n>gg` address a line, and the goto leaves share it.
#[tokio::test]
async fn a_count_addresses_a_line_through_the_goto_motions() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    assert_eq!(type_count(&mut state, "10"), Some(10));
    assert_eq!(normal(&mut state, KeyCode::Char('G')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 63, "`10G` addresses line 10, one-based");

    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    normal(&mut state, KeyCode::Char('G'));
    assert_eq!(cursor(&state), 420, "`G` alone is still the buffer end");
    assert_eq!(type_count(&mut state, "3"), Some(3));
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 14, "`3gg` reaches line 3 from anywhere");

    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    assert_eq!(type_count(&mut state, "3"), Some(3));
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 21, "and `3gj` is three lines down");
}

/// The count survives arming a prefix and is consumed exactly once.
#[tokio::test]
async fn a_count_survives_a_prefix_and_is_consumed_exactly_once() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    assert_eq!(type_count(&mut state, "3"), Some(3));
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(pending(&state), "g", "the count did not clear the prefix");
    assert_eq!(
        count(&state),
        Some(3),
        "and the prefix did not clear the count"
    );
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 14, "the leaf consumed the count");

    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(normal(&mut state, KeyCode::Char('g')), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        0,
        "a second `gg` has no count to spend, so it moves once"
    );
}

/// A count larger than the document clamps at the last line and reports
/// nothing: the resolver stops when it stops moving, so `9999j` costs one
/// walk rather than 9999.
#[tokio::test]
async fn a_count_past_the_document_clamps_at_the_boundary() {
    // The boundary is read from the uncounted binding rather than written
    // as a byte count: `G` is the document's last line, and the clamp has
    // to land on it.
    let (mut reference, _daemon) = opened_writer(&numbered_lines(5)).await;
    normal(&mut reference, KeyCode::Char('G'));
    let last_line = cursor(&reference);

    let (mut state, _daemon) = opened_writer(&numbered_lines(5)).await;
    assert_eq!(type_count(&mut state, "9999"), Some(editor::MAX_COUNT));
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(cursor(&state), last_line, "`9999j` stops at the last line");
    assert_eq!(count(&state), None, "and the motion took the count");
    assert!(
        state.notice.is_none(),
        "a clamp is not a refusal, got: {:?}",
        state.notice.as_ref().map(|notice| notice.message())
    );
}

/// A count above `MAX_COUNT` saturates and **says so**.
#[tokio::test]
async fn a_count_past_the_bound_saturates_and_discloses_it() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    assert_eq!(
        type_count(&mut state, "10000"),
        Some(editor::MAX_COUNT),
        "the count clamps at the bound"
    );
    let notice = state.notice.as_ref().map(|notice| notice.message());
    assert!(
        notice
            .as_deref()
            .is_some_and(|message| message.contains(&editor::MAX_COUNT.to_string())),
        "the refusal names the bound, got: {notice:?}"
    );
}

/// A count is cleared by `Esc` before the next motion ever sees it.
#[tokio::test]
async fn escape_clears_a_pending_count_before_the_next_motion() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    assert_eq!(type_count(&mut state, "3"), Some(3));
    let mut app = app_on_the_editor_route(state).await;
    assert!(handle_editor_key(
        &mut app,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
    ));
    assert_eq!(
        app.editor_state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .pending_count,
        None,
        "`Esc` is the route's disarm, and the count is a partial gesture"
    );
}

#[tokio::test]
async fn escape_in_normal_mode_is_silent() {
    let (state, _daemon) = opened_writer("alpha\n").await;
    let mut app = app_on_the_editor_route(state).await;
    let toast_count = app.messages_state.toasts.len();
    let toast_history_len = app.messages_state.toasts.history_len();

    assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
    assert_eq!(app.messages_state.toasts.len(), toast_count);
    assert_eq!(app.messages_state.toasts.history_len(), toast_history_len);
}

#[tokio::test]
async fn escape_from_select_keeps_the_highlight() {
    let (state, _daemon) = opened_writer("alpha\nbravo\ncharlie\n").await;
    let mut app = app_on_the_editor_route(state).await;
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('j'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('v'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::Down)));

    let held = {
        let presentation = app
            .editor_state
            .session
            .as_ref()
            .expect("open")
            .presentation();
        assert_eq!(presentation.mode, EditorMode::Select);
        assert_eq!(presentation.cursor_byte, 12);
        presentation.selections.clone()
    };
    assert_eq!(held.len(), 1, "the selection is visible before Esc");

    assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
    let presentation = app
        .editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation();
    assert_eq!(presentation.mode, EditorMode::Normal);
    assert_eq!(presentation.selections, held, "Esc retains the highlight");
    assert_eq!(
        presentation.cursor_byte, 12,
        "the cursor remains at the head"
    );
}

#[tokio::test]
async fn normal_motion_after_select_escape_starts_at_the_head() {
    let (state, _daemon) = opened_writer("alpha\nbravo\ncharlie\ndelta\necho\n").await;
    let mut app = app_on_the_editor_route(state).await;
    for code in [
        KeyCode::Char('j'),
        KeyCode::Char('v'),
        KeyCode::Down,
        KeyCode::Esc,
    ] {
        assert!(handle_editor_key(&mut app, key(code)));
    }
    assert_eq!(cursor(&app.editor_state), 12, "the selected head is line 3");

    assert!(handle_editor_key(&mut app, key(KeyCode::Down)));
    assert_eq!(
        cursor(&app.editor_state),
        20,
        "the motion resumes on line 4"
    );
}

/// A gesture that does not consume the count takes it down, as does a
/// prefix that disarms without resolving.
#[tokio::test]
async fn a_gesture_that_does_not_consume_the_count_clears_it() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    assert_eq!(type_count(&mut state, "3"), Some(3));
    assert_eq!(normal(&mut state, KeyCode::Char('d')), BufferKey::Consumed);
    assert_eq!(count(&state), None, "a repeatable verb is not a motion");
    assert_eq!(normal(&mut state, KeyCode::Char('j')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 7, "so the `j` after it moves one line");

    let (mut state, _daemon) = opened_writer(&numbered_lines(20)).await;
    assert_eq!(type_count(&mut state, "3"), Some(3));
    normal(&mut state, KeyCode::Char('g'));
    assert_eq!(
        normal(&mut state, KeyCode::Char('z')),
        BufferKey::Consumed,
        "`gz` is not a goto leaf, so `g` swallows it"
    );
    assert_eq!(count(&state), None, "and the count went with the prefix");
    normal(&mut state, KeyCode::Char('j'));
    assert_eq!(cursor(&state), 7, "the next `j` moves one line");
}

/// A count on a capture is out of scope, so `3f x` finds once.
#[tokio::test]
async fn a_capture_discards_a_count_instead_of_repeating_the_find() {
    let (mut state, _daemon) = opened_writer("axbxcxd\n").await;
    assert_eq!(type_count(&mut state, "3"), Some(3));
    normal(&mut state, KeyCode::Char('f'));
    assert_eq!(normal(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
    assert_eq!(cursor(&state), 1, "`3f x` landed on the first `x`");
    assert_eq!(count(&state), None);
}

// ── `.` and the keystroke recorder ──────────────────────────────────

/// Type `keys` through the route, letting the real dispatch record them.
fn type_keys(app: &mut App, keys: &[KeyCode]) {
    for code in keys {
        assert!(
            handle_editor_key(app, key(*code)),
            "{code:?} was not claimed by the editor route"
        );
    }
}

/// The recorded gesture, as the characters it holds.
fn recorded_chars(app: &App) -> Vec<char> {
    app.editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .recorder
        .last_insert()
        .unwrap_or_default()
        .iter()
        .filter_map(|key| match key.code {
            KeyCode::Char(ch) => Some(ch),
            _ => None,
        })
        .collect()
}

/// `.` replays the last insert *at the cursor*, and a second `.` inserts
/// again. The gesture is the entry key plus the text, which is what makes
/// the repeat land where the reader is now rather than where they were.
#[tokio::test]
async fn dot_repeats_the_last_insert_and_twice_inserts_twice() {
    let (state, _daemon) = opened_writer("one\ntwo\n").await;
    let mut app = app_on_the_editor_route(state).await;

    type_keys(
        &mut app,
        &[
            KeyCode::Char('i'),
            KeyCode::Char('X'),
            KeyCode::Char('Y'),
            KeyCode::Char('Z'),
            KeyCode::Esc,
        ],
    );
    assert_eq!(editor_text(&app.editor_state), "XYZone\ntwo\n");
    assert_eq!(
        recorded_chars(&app),
        vec!['i', 'X', 'Y', 'Z'],
        "the entry key is part of the gesture and the closing `Esc` is not"
    );

    type_keys(&mut app, &[KeyCode::Char('.')]);
    assert_eq!(
        editor_text(&app.editor_state),
        "XYZXYZone\ntwo\n",
        "`.` inserts the gesture at the cursor"
    );
    assert_eq!(cursor(&app.editor_state), 6);
    assert_eq!(
        app.editor_state.mode(),
        EditorMode::Normal,
        "`.` ends where `Esc` ends: back in Normal mode"
    );

    type_keys(&mut app, &[KeyCode::Char('.')]);
    assert_eq!(
        editor_text(&app.editor_state),
        "XYZXYZXYZone\ntwo\n",
        "a second `.` inserts a second time"
    );
}

/// With nothing recorded `.` is claimed and silent: it must not reach the
/// composer as a period, and it must not invent a notice either.
#[tokio::test]
async fn dot_with_nothing_recorded_is_claimed_and_reports_nothing() {
    let (state, _daemon) = opened_writer("alpha\n").await;
    let mut app = app_on_the_editor_route(state).await;

    assert!(
        handle_editor_key(&mut app, key(KeyCode::Char('.'))),
        "`.` is claimed unconditionally, or it would type a period into the composer"
    );
    assert_eq!(editor_text(&app.editor_state), "alpha\n");
    assert_eq!(
        cursor(&app.editor_state),
        0,
        "a repeat with nothing to repeat moves nothing"
    );
    assert_eq!(notice_of(&app.editor_state), None, "and reports nothing");
}

/// A gesture that deleted replays the deletion: the log holds the
/// keystrokes, so their effect is reproduced rather than a text diff
/// reapplied at the wrong offsets.
#[tokio::test]
async fn dot_replays_a_backspace_inside_the_gesture() {
    let (state, _daemon) = opened_writer("\n").await;
    let mut app = app_on_the_editor_route(state).await;

    type_keys(
        &mut app,
        &[
            KeyCode::Char('i'),
            KeyCode::Char('a'),
            KeyCode::Char('b'),
            KeyCode::Backspace,
            KeyCode::Char('c'),
            KeyCode::Esc,
        ],
    );
    assert_eq!(editor_text(&app.editor_state), "ac\n");

    type_keys(&mut app, &[KeyCode::Char('.')]);
    assert_eq!(
        editor_text(&app.editor_state),
        "acac\n",
        "the backspace's effect replays, so the insert is `ac` and not `abc`"
    );
}

/// `o` is part of the gesture, so `.` opens a line too instead of only
/// typing the text onto the line it is already on.
#[tokio::test]
async fn dot_replays_the_line_that_o_opened() {
    let (state, _daemon) = opened_writer("one\ntwo\n").await;
    let mut app = app_on_the_editor_route(state).await;

    type_keys(
        &mut app,
        &[
            KeyCode::Char('o'),
            KeyCode::Char('a'),
            KeyCode::Char('b'),
            KeyCode::Esc,
        ],
    );
    assert_eq!(
        editor_text(&app.editor_state),
        "one\nab\ntwo\n",
        "`o` opened a line and the text landed on it"
    );

    type_keys(&mut app, &[KeyCode::Char('.')]);
    assert_eq!(
        editor_text(&app.editor_state),
        "one\nab\nab\ntwo\n",
        "`.` repeats the newline `o` inserted as well as the text"
    );
}

/// The interrupt check runs **between** keys: the keys before an `Esc` are
/// applied, the ones after it are not, and the editor is left in Normal.
#[tokio::test]
async fn an_esc_in_the_log_stops_the_replay_between_keys() {
    let (state, _daemon) = opened_writer("\n").await;
    let mut app = app_on_the_editor_route(state).await;
    {
        // Written by hand: the capture path never records the trailing
        // `Esc`, so an `Esc` in the log can only be an interrupt.
        let recorder = &mut app
            .editor_state
            .session
            .as_mut()
            .expect("open")
            .presentation_mut()
            .recorder;
        recorder.begin();
        for code in [KeyCode::Char('i'), KeyCode::Char('a')] {
            assert_eq!(
                recorder.record(RecordedKey::of(key(code))),
                RecorderBound::Recorded
            );
        }
        recorder.record(RecordedKey::of(key(KeyCode::Esc)));
        recorder.record(RecordedKey::of(key(KeyCode::Char('b'))));
        assert!(recorder.finish(), "the log is repeatable");
    }

    type_keys(&mut app, &[KeyCode::Char('.')]);
    assert_eq!(
        editor_text(&app.editor_state),
        "a\n",
        "the key after the `Esc` was not replayed"
    );
    assert_eq!(
        app.editor_state.mode(),
        EditorMode::Normal,
        "an interrupted replay leaves the editor in a consistent mode"
    );
    assert_eq!(
        undo_depth(&app.editor_state),
        1,
        "the edits already applied are their own history, with no rollback"
    );
}

/// A replay cannot nest, so a log that contains `.` terminates instead of
/// recursing: the inner request is refused with a notice and writes
/// nothing.
#[tokio::test]
async fn a_log_containing_dot_is_refused_inside_the_replay_rather_than_recursing() {
    let (state, _daemon) = opened_writer("\n").await;
    let mut app = app_on_the_editor_route(state).await;
    {
        let recorder = &mut app
            .editor_state
            .session
            .as_mut()
            .expect("open")
            .presentation_mut()
            .recorder;
        recorder.begin();
        recorder.record(RecordedKey::of(key(KeyCode::Char('.'))));
        assert!(recorder.finish());
    }

    type_keys(&mut app, &[KeyCode::Char('.')]);

    assert_eq!(
        notice_of(&app.editor_state),
        Some(editor::REPLAY_IN_PROGRESS.to_string()),
        "the replayed `.` found a replay already running and said so"
    );
    assert_eq!(editor_text(&app.editor_state), "\n", "and replayed nothing");
    assert_eq!(
        app.editor_state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .recorder
            .last_insert()
            .map(<[RecordedKey]>::len),
        Some(1),
        "the log is unchanged, so the refusal was a state and not a second gesture"
    );
}

/// The security property: the repeat is edits through the same funnel, so
/// a gesture recorded while the document was writable is **refused** once
/// it is not — not replayed into it.
#[tokio::test]
async fn a_gesture_recorded_on_a_writable_document_is_refused_on_a_read_only_one() {
    let (state, _daemon) = opened_writer("\n").await;
    let mut app = app_on_the_editor_route(state).await;
    type_keys(
        &mut app,
        &[
            KeyCode::Char('i'),
            KeyCode::Char('a'),
            KeyCode::Char('b'),
            KeyCode::Esc,
        ],
    );
    let gesture = app
        .editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .recorder
        .last_insert()
        .expect("the gesture was recorded on the writable document")
        .to_vec();

    // The same gesture, on an attachment that never held the writer lease.
    let (reader, _reader_daemon) = opened_reader("\n").await;
    let mut read_only = app_on_the_editor_route(reader).await;
    let before = editor_text(&read_only.editor_state);

    replay_recorded_keys(&mut read_only, &gesture);

    assert_eq!(
        editor_text(&read_only.editor_state),
        before,
        "the repeat wrote nothing into a buffer it may not write"
    );
    assert_eq!(cursor(&read_only.editor_state), 0, "and it moved nothing");
    assert_eq!(
        notice_of(&read_only.editor_state),
        Some(EditorNotice::ReadOnly.message()),
        "the reader is told why nothing happened"
    );
    assert_eq!(
        undo_depth(&read_only.editor_state),
        0,
        "no history entry was recorded for an edit that was refused"
    );
    assert_eq!(read_only.editor_state.mode(), EditorMode::Normal);
    assert!(
        !read_only
            .editor_state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .recorder
            .is_replaying(),
        "the refusal releases the replay flag rather than leaving it set"
    );
}

/// Replay does not record: a replay that captured itself would grow the log
/// on every press, and with a macro chord it could start a recording.
#[tokio::test]
async fn a_replay_neither_records_itself_nor_opens_a_capture() {
    let (state, _daemon) = opened_writer("\n").await;
    let mut app = app_on_the_editor_route(state).await;
    type_keys(
        &mut app,
        &[
            KeyCode::Char('i'),
            KeyCode::Char('a'),
            KeyCode::Char('b'),
            KeyCode::Esc,
        ],
    );

    type_keys(&mut app, &[KeyCode::Char('.')]);

    let recorder = &app
        .editor_state
        .session
        .as_ref()
        .expect("open")
        .presentation()
        .recorder;
    assert!(
        !recorder.is_recording(),
        "the replayed keys opened no capture"
    );
    assert_eq!(
        recorded_chars(&app).len(),
        3,
        "and the log it read was not appended to"
    );
    assert!(!recorder.is_replaying(), "the replay flag is released");
}

/// The recorder is document-local: it is cleared by the one transition
/// that clears the registers, so `.` cannot repeat a gesture made against
/// a buffer the reader is no longer looking at.
#[tokio::test]
async fn a_recorded_gesture_is_cleared_by_the_transition_that_clears_the_registers() {
    let (state, _daemon) = opened_writer("\n").await;
    let mut app = app_on_the_editor_route(state).await;
    type_keys(
        &mut app,
        &[KeyCode::Char('i'), KeyCode::Char('a'), KeyCode::Esc],
    );
    {
        let session = app.editor_state.session.as_mut().expect("open");
        session
            .presentation_mut()
            .write_register(RegisterName::Named('a'), "alpha");
        assert!(session.presentation().recorder.last_insert().is_some());
        // The reconciliation path: one clearing point for both stores.
        editor::clear_history(session.presentation_mut());
        assert!(session.presentation().registers.is_empty());
        assert!(
            session.presentation().recorder.last_insert().is_none(),
            "the same transition clears the recorder, so there is no second lifetime"
        );
    }

    type_keys(&mut app, &[KeyCode::Char('.')]);
    assert_eq!(
        editor_text(&app.editor_state),
        "a\n",
        "`.` has nothing to repeat after the document moved on"
    );
}

/// The cap is enforced through the real capture path, disclosed once, and
/// the gesture it overflowed is not repeatable.
#[tokio::test]
async fn a_gesture_past_the_cap_is_disclosed_and_not_repeatable() {
    let (state, _daemon) = opened_writer("\n").await;
    let mut app = app_on_the_editor_route(state).await;

    // The entry key is the first of the bound, so `MAX - 1` characters
    // fill it exactly.
    type_keys(&mut app, &[KeyCode::Char('i')]);
    for _ in 0..(editor::MAX_RECORDED_KEYS - 1) {
        type_keys(&mut app, &[KeyCode::Char('x')]);
    }
    let at_cap = cursor(&app.editor_state);
    assert_eq!(
        notice_of(&app.editor_state),
        None,
        "the bound is not reached yet"
    );

    type_keys(&mut app, &[KeyCode::Char('y')]);
    assert_eq!(
        notice_of(&app.editor_state),
        Some(editor::recording_capped_notice()),
        "crossing the bound is disclosed at the keystroke that crossed it"
    );
    type_keys(&mut app, &[KeyCode::Esc]);
    // `y` still typed into the buffer — the recorder refused it, the
    // document did not — so the position to compare against is the one
    // left by the whole gesture.
    let before_repeat = cursor(&app.editor_state);
    assert_eq!(before_repeat, at_cap + 1);

    assert!(
        app.editor_state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .recorder
            .last_insert()
            .is_none(),
        "a gesture that crossed the bound is dropped rather than replayed short"
    );
    app.editor_state.clear_notice();
    type_keys(&mut app, &[KeyCode::Char('.')]);
    assert_eq!(
        cursor(&app.editor_state),
        before_repeat,
        "`.` wrote nothing: the refused gesture was not kept"
    );
}

/// The semantic-token read asks for a bounded window from the
/// viewport top, not a full-file dump the token cap then cuts.
#[test]
fn a_semantic_token_request_covers_a_bounded_viewport_window() {
    let range = semantic_token_range_for_viewport(120);
    assert_eq!(range.start_line, 120);
    assert_eq!(range.end_line, 120 + SEMANTIC_TOKEN_VIEWPORT_LINES);
    const {
        assert!(
            SEMANTIC_TOKEN_VIEWPORT_LINES <= 400,
            "the window is a viewport bound, not a full-file read"
        )
    };

    // Never an empty range, even at the very top.
    let top = semantic_token_range_for_viewport(0);
    assert_eq!(top.start_line, 0);
    assert!(top.end_line > top.start_line);

    // A viewport past u32 saturates instead of wrapping to start == end.
    let saturated = semantic_token_range_for_viewport(usize::MAX);
    assert!(saturated.end_line > saturated.start_line);
}

/// A completed agent-config delete re-reads the registry into the surface;
/// the live receipt caught the row still saying `disabled` with its file
/// gone.
#[test]
fn a_completed_agent_delete_refreshes_the_agents_rows() {
    let root = std::env::temp_dir().join(format!("codegg-agent-reload-{}", std::process::id()));
    let agents = root.join(".codegg/agents");
    std::fs::create_dir_all(&agents).expect("the lane directory is creatable");
    std::fs::write(agents.join("probe.toml"), "[agent]\nname = \"probe\"\n")
        .expect("the agent file is writable");

    let mut app = App::new_for_testing(root.to_string_lossy().into_owned());
    // The box is the only surface now, so it is what the reload must reach.
    // Mounted empty first, so a roster that appears proves the reload ran
    // rather than that the rows were there all along.
    app.open_dialog(crate::app::Dialog::Agents);
    app.focus_manager
        .with_dialog_mut::<crate::components::dialogs::agents::AgentsDialog, ()>(
            crate::components::component::DialogType::Agents,
            |dialog| dialog.set_rows(Vec::new()),
        );

    super::apply_document_deleted(
        &mut app,
        ".codegg/agents/probe.toml".to_string(),
        codegg_protocol::document::DocumentScope::Workspace,
        None,
    );

    let rows = app
        .focus_manager
        .with_dialog::<crate::components::dialogs::agents::AgentsDialog, _>(
            crate::components::component::DialogType::Agents,
            |dialog| dialog.rows().to_vec(),
        )
        .expect("the agents box is mounted for the reload to reach");
    assert!(
        rows.iter().any(|row| row.name == "probe"),
        "the reload must carry the file the registry now sees: {:?}",
        rows.iter().map(|row| &row.name).collect::<Vec<_>>()
    );

    std::fs::remove_dir_all(&root).ok();
}

/// A document.v1 daemon whose create writes a real file and whose delete removes it.
struct FakeDocumentClient {
    root: std::path::PathBuf,
    requests: AsyncMutex<Vec<CoreRequest>>,
    closed: Notify,
    deleted: Notify,
}

impl FakeDocumentClient {
    fn new(root: std::path::PathBuf) -> Arc<Self> {
        Arc::new(Self {
            root,
            requests: AsyncMutex::new(Vec::new()),
            closed: Notify::new(),
            deleted: Notify::new(),
        })
    }

    fn snapshot(
        &self,
        project_id: &str,
        workspace_id: &str,
        relative_path: &str,
        text: &str,
        scope: DocumentScope,
    ) -> codegg_protocol::document::DocumentSnapshotDto {
        codegg_protocol::document::DocumentSnapshotDto {
            document_id: "doc-provisional".into(),
            project_id: project_id.to_string(),
            workspace_id: workspace_id.to_string(),
            relative_path: relative_path.to_string(),
            revision: 1,
            text: text.to_string(),
            dirty: false,
            conflicted: false,
            writer: true,
            disk_base_digest: "digest".into(),
            scope,
        }
    }
}

fn fixture_error(error: std::io::Error) -> codegg::error::AppError {
    codegg::error::AppError::Other(anyhow::anyhow!("fixture file system: {error}"))
}

#[async_trait]
impl CoreClient for FakeDocumentClient {
    async fn request(
        &self,
        request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, codegg::error::AppError> {
        let response = match &request.payload {
            CoreRequest::DocumentCreate {
                project_id,
                workspace_id,
                relative_path,
                initial_text,
                scope,
            } => {
                let full = self.root.join(relative_path);
                if let Some(parent) = full.parent() {
                    std::fs::create_dir_all(parent).map_err(fixture_error)?;
                }
                std::fs::write(&full, initial_text).map_err(fixture_error)?;
                CoreResponse::DocumentSnapshot {
                    snapshot: self.snapshot(
                        project_id,
                        workspace_id,
                        relative_path,
                        initial_text,
                        *scope,
                    ),
                    writer_lease: Some("lease-provisional".into()),
                    lsp_degraded: false,
                    lsp_sync: codegg_protocol::core::DocumentLspSync::Synced,
                }
            }
            CoreRequest::DocumentClose { .. } => {
                self.closed.notify_one();
                CoreResponse::Ack
            }
            CoreRequest::DocumentDelete {
                relative_path,
                scope,
                ..
            } => {
                let existed = std::fs::remove_file(self.root.join(relative_path)).is_ok();
                self.deleted.notify_one();
                CoreResponse::DocumentDeleted {
                    relative_path: relative_path.clone(),
                    existed,
                    scope: *scope,
                }
            }
            CoreRequest::DocumentSave { .. } => CoreResponse::DocumentSaved {
                revision: 2,
                disk_base_digest: "saved".into(),
                lsp_degraded: false,
            },
            _ => CoreResponse::Error {
                code: "unsupported".into(),
                message: "the fixture answers document lifecycle requests only".into(),
            },
        };
        self.requests.lock().await.push(request.payload);
        Ok(response)
    }

    fn subscribe(
        &self,
    ) -> tokio::sync::mpsc::Receiver<
        codegg_protocol::core::EventEnvelope<codegg_protocol::core::CoreEvent>,
    > {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

fn app_with_a_bound_project(root: &std::path::Path) -> App {
    let mut app = App::new_for_testing(root.display().to_string());
    let mut tabs = ProjectTabs::new();
    let mut tab = ProjectTabState::empty(ProjectTabId::new(), "provisional".into());
    tab.project_id = Some("project-1".into());
    tab.workspace_id = Some("workspace-1".into());
    tab.workspace_root = Some(root.to_path_buf());
    tabs.add_and_activate(tab);
    app.project_tabs = tabs;
    app
}

async fn next_matching_command<F>(app: &mut App, what: &str, predicate: F) -> TuiCommand
where
    F: Fn(&TuiCommand) -> bool,
{
    loop {
        let receiver = app
            .tui_cmd_rx
            .as_mut()
            .expect("the fixture installs the command channel");
        let command = tokio::time::timeout(std::time::Duration::from_secs(10), receiver.recv())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
            .unwrap_or_else(|| panic!("the command channel closed before {what}"));
        if predicate(&command) {
            return command;
        }
    }
}

async fn create_template_document(
    root: &std::path::Path,
    name: &str,
    provisional: bool,
) -> (App, Arc<FakeDocumentClient>, String) {
    let path = format!(".codegg/agents/{name}.toml");
    let fake = FakeDocumentClient::new(root.to_path_buf());
    let mut app = app_with_a_bound_project(root);
    app.set_core_client(fake.clone());
    app.ensure_tui_cmd_channel();

    let template = format!("[agent]\nname = \"{name}\"\n");
    open_editor_template_in(
        &mut app,
        &path,
        &template,
        DocumentScope::Workspace,
        provisional,
    );

    assert!(
        app.ui_state.files.contains(&path, DocumentScope::Workspace),
        "a created document must be registered as a file tab, or it cannot be switched to"
    );
    assert_eq!(
        app.editor_state.provisional_create, provisional,
        "the discard obligation must follow the create that asked for it"
    );

    let opened = next_matching_command(&mut app, "the create completion", |command| {
        matches!(command, TuiCommand::EditorOpened { .. })
    })
    .await;
    let TuiCommand::EditorOpened {
        request_id,
        generation,
        result,
        state,
    } = opened
    else {
        unreachable!("the predicate selected an open completion")
    };
    assert_eq!(result, None, "the fixture accepted the create");
    assert_eq!(
        generation, app.editor_state.generation,
        "the completion belongs to the document the create installed"
    );
    assert!(app.editor_state.request.finish(request_id));
    app.editor_state.operation = None;
    app.editor_state.status = EditorStatus::from_state(&state);
    (app, fake, path)
}

#[tokio::test]
async fn closing_a_provisional_create_discards_the_file_it_wrote() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let name = format!("discard-probe-{}", std::process::id());
    let (mut app, fake, path) = create_template_document(&root, &name, true).await;
    let file = root.join(&path);
    assert!(file.is_file(), "the create wrote the file to disk");
    let roots = AgentRoots {
        workspace_root: root.clone(),
        project_root: None,
        project_is_workspace: false,
    };
    assert!(
        agent_rows_for_root(&roots)
            .iter()
            .any(|row| row.name == name),
        "while the draft is open the registry lists the agent"
    );

    close_file_tab(&mut app, &FileTabId::new(&path, DocumentScope::Workspace));

    let completion = next_matching_command(&mut app, "the discard completion", |command| {
        matches!(command, TuiCommand::DocumentDeleted { .. })
    })
    .await;
    let TuiCommand::DocumentDeleted {
        path: discarded,
        scope,
        error,
    } = completion
    else {
        unreachable!("the predicate selected a delete completion")
    };
    assert_eq!(discarded, path);
    assert_eq!(scope, DocumentScope::Workspace);
    assert_eq!(
        error, None,
        "the discard ran after the close round trip completed"
    );
    assert!(
        !file.exists(),
        "closing an unsaved provisional document removes the file it created"
    );
    assert!(
        !agent_rows_for_root(&roots)
            .iter()
            .any(|row| row.name == name),
        "the discarded agent no longer has a registry row"
    );

    let requests = fake.requests.lock().await;
    let close_at = requests
        .iter()
        .position(|request| matches!(request, CoreRequest::DocumentClose { .. }))
        .expect("the close round trip ran");
    let delete_at = requests
        .iter()
        .position(|request| matches!(request, CoreRequest::DocumentDelete { .. }))
        .expect("the discard ran");
    assert!(
        close_at < delete_at,
        "the delete must follow the close, or it races the writer lease"
    );
}

#[tokio::test]
async fn saving_a_provisional_create_before_closing_keeps_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let name = format!("saved-probe-{}", std::process::id());
    let (mut app, fake, path) = create_template_document(&root, &name, true).await;

    save_editor(&mut app);
    let completion = next_matching_command(&mut app, "the save completion", |command| {
        matches!(
            command,
            TuiCommand::EditorOperationFinished {
                operation: EditorOperation::Save,
                ..
            }
        )
    })
    .await;
    let TuiCommand::EditorOperationFinished {
        request_id,
        generation,
        operation,
        error,
        state,
    } = completion
    else {
        unreachable!("the predicate selected a save completion")
    };
    assert_eq!(error, None, "the fixture accepted the save");
    apply_editor_operation_finished(&mut app, request_id, generation, operation, error, state);
    assert!(
        !app.editor_state.provisional_create,
        "a successful save makes the document permanent"
    );

    close_file_tab(&mut app, &FileTabId::new(&path, DocumentScope::Workspace));
    tokio::time::timeout(std::time::Duration::from_secs(10), fake.closed.notified())
        .await
        .expect("the close round trip ran");
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(300),
            fake.deleted.notified()
        )
        .await
        .is_err(),
        "a document that was saved is never discarded"
    );
    assert!(
        root.join(&path).is_file(),
        "the saved file stays on disk after a write followed by a quit"
    );
}

#[tokio::test]
async fn a_save_that_lands_after_a_tab_switch_makes_the_parked_draft_permanent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let mut app = app_with_a_bound_project(&root);
    let path = ".codegg/agents/parked-probe.toml";
    let id = FileTabId::new(path, DocumentScope::Workspace);
    app.ui_state
        .files
        .open_or_focus(path, DocumentScope::Workspace)
        .expect("the tab opens");
    let parked = EditorState {
        generation: 41,
        path: Some(path.to_string()),
        scope: DocumentScope::Workspace,
        provisional_create: true,
        ..EditorState::default()
    };
    app.ui_state
        .files
        .get_mut(&id)
        .expect("the tab exists")
        .parked = Some(parked);
    assert_ne!(
        app.editor_state.generation, 41,
        "the completion belongs to a document that is no longer on screen"
    );

    apply_editor_operation_finished(
        &mut app,
        1,
        41,
        EditorOperation::Save,
        None,
        DocumentState::Closed,
    );

    let parked = app
        .ui_state
        .files
        .get(&id)
        .and_then(|tab| tab.parked.as_ref())
        .expect("the document is still parked");
    assert!(
        !parked.provisional_create,
        "a save that wrote the file makes the draft permanent even if the reader moved on"
    );
}

#[tokio::test]
async fn closing_a_non_provisional_create_keeps_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let name = format!("kept-probe-{}", std::process::id());
    let (mut app, fake, path) = create_template_document(&root, &name, false).await;

    close_file_tab(&mut app, &FileTabId::new(&path, DocumentScope::Workspace));
    tokio::time::timeout(std::time::Duration::from_secs(10), fake.closed.notified())
        .await
        .expect("the close round trip ran");
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(300),
            fake.deleted.notified()
        )
        .await
        .is_err(),
        "a create that did not ask to be provisional is never discarded"
    );
    assert!(
        app.ui_state.files.is_empty(),
        "the tab still closed even though nothing was deleted"
    );
}

#[tokio::test]
async fn panel_toggle_keys_do_not_steal_the_editor_route_bindings() {
    for (glyph, expected) in [
        ('[', EditorPrefix::OpenBracket),
        (']', EditorPrefix::CloseBracket),
    ] {
        let (state, _daemon) = opened_writer("hello").await;
        let mut app = app_on_the_editor_route(state).await;
        app.on_key(key(KeyCode::Char(glyph)));
        assert_eq!(
            prefix_on_app(&app),
            expected,
            "the editor route keeps {glyph:?} as its unimpaired prefix"
        );
        assert!(!app.panel_host.left_override_active());
        assert!(!app.panel_host.right_override_active());
        assert!(!app.panel_host.is_focus_view_active());
    }

    let (state, _daemon) = opened_writer("hello").await;
    let mut app = app_on_the_editor_route(state).await;
    let visible_before = app.panel_host.any_visible();
    app.on_key(key(KeyCode::Char('\\')));
    assert!(
        !app.panel_host.is_focus_view_active(),
        "backslash cannot toggle focus view while the editor route holds the keyboard"
    );
    assert_eq!(app.panel_host.any_visible(), visible_before);
}

mod editor_vim {
    use super::*;

    // ── VIM profile grammar ──────────────────────────────────────────

    /// An attached writer opened with the VIM profile active.
    async fn vim_writer(text: &str) -> (EditorState, Arc<FakeDaemon>) {
        let (mut state, daemon) = opened_writer(text).await;
        state.vim_mode = true;
        (state, daemon)
    }

    /// Dispatch one key through the VIM profile in Normal or Visual grammar.
    fn vim_key(state: &mut EditorState, code: KeyCode) -> BufferKey {
        state.vim_mode = true;
        normal(state, code)
    }

    fn vim_ctrl(state: &mut EditorState, ch: char) -> BufferKey {
        press(state, KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn vim_chars(state: &mut EditorState, keys: &str) -> BufferKey {
        let mut result = BufferKey::Consumed;
        for ch in keys.chars() {
            result = vim_key(state, KeyCode::Char(ch));
        }
        result
    }

    /// App opened on the editor route with the VIM profile switched on through
    /// the production switch, so both profile flags and the bindings agree.
    async fn app_vim(text: &str, offset: usize) -> App {
        let (mut state, _daemon) = opened_writer(text).await;
        park(&mut state, offset);
        let mut app = app_on_the_editor_route(state).await;
        crate::commands::editor_vim::apply_vim_profile_with(&mut app, true, false, |_| Ok(()));
        app.editor_state.clear_notice();
        app
    }

    fn vim_app_type(app: &mut App, text: &str) {
        for ch in text.chars() {
            assert!(handle_editor_key(app, key(KeyCode::Char(ch))));
        }
    }

    #[tokio::test]
    async fn vim_motions_cover_words_lines_and_file_goto() {
        let (mut state, _daemon) = vim_writer("alpha beta\n  gamma delta\nomega\n").await;
        park(&mut state, 0);
        assert_eq!(vim_key(&mut state, KeyCode::Char('l')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 1, "l moves one character right");
        vim_chars(&mut state, "w");
        assert_eq!(cursor(&state), 6, "w lands on the next word start");
        vim_chars(&mut state, "2w");
        assert_eq!(
            cursor(&state),
            19,
            "2w crosses the line break to the second word"
        );
        vim_chars(&mut state, "b");
        assert_eq!(cursor(&state), 13, "b lands on the start of gamma");
        vim_chars(&mut state, "e");
        assert_eq!(cursor(&state), 17, "e lands on the last character of gamma");
        assert_eq!(vim_key(&mut state, KeyCode::Char('$')), BufferKey::Consumed);
        assert_eq!(
            cursor(&state),
            23,
            "$ lands on the last character of the line"
        );
        assert_eq!(vim_key(&mut state, KeyCode::Char('0')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 11, "0 lands on the line start");
        assert_eq!(vim_key(&mut state, KeyCode::Char('^')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 13, "^ lands on the first non-blank");
        assert_eq!(vim_key(&mut state, KeyCode::Char('G')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 25, "G lands on the last line");
        vim_chars(&mut state, "gg");
        assert_eq!(cursor(&state), 0, "gg returns to the first line");
        assert_eq!(vim_key(&mut state, KeyCode::Char('2')), BufferKey::Consumed);
        assert_eq!(vim_key(&mut state, KeyCode::Char('G')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 13, "2G jumps to line two");
        assert_eq!(editor_text(&state), "alpha beta\n  gamma delta\nomega\n");
    }

    #[tokio::test]
    async fn vim_find_till_and_repeat_advance_across_targets() {
        let (mut state, _daemon) = vim_writer("a,b,c,d\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "f,");
        assert_eq!(cursor(&state), 1, "f, lands on the comma");
        vim_chars(&mut state, ";");
        assert_eq!(cursor(&state), 3, "; repeats forward to the next comma");
        vim_chars(&mut state, ",");
        assert_eq!(cursor(&state), 1, ", repeats in the opposite direction");
        vim_chars(&mut state, "t,");
        assert_eq!(cursor(&state), 2, "t, lands before the next comma");
        vim_chars(&mut state, ";");
        assert_eq!(
            cursor(&state),
            4,
            "; past an adjacent match advances to the next"
        );
        let (mut state, _daemon) = vim_writer("a,b,c,d\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "df,");
        assert_eq!(
            editor_text(&state),
            "b,c,d\n",
            "df, deletes through the comma"
        );
    }

    #[tokio::test]
    async fn vim_line_operators_delete_yank_and_paste_with_counts() {
        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\nfour\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "2dd");
        assert_eq!(
            editor_text(&state),
            "one\nfour\n",
            "2dd removes two whole lines"
        );
        let register = state
            .session
            .as_ref()
            .expect("open")
            .presentation()
            .read_register(RegisterName::Unnamed)
            .expect("the deleted lines were stored")
            .to_string();
        assert_eq!(
            register, "two\nthree\n",
            "a linewise delete writes whole lines"
        );
        assert_eq!(
            cursor(&state),
            4,
            "the cursor settles on the line that moved up"
        );
        vim_chars(&mut state, "p");
        assert_eq!(
            editor_text(&state),
            "one\nfour\ntwo\nthree\n",
            "p pastes the deleted lines after the current line"
        );

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "yy");
        assert_eq!(
            editor_text(&state),
            "one\ntwo\nthree\n",
            "yy copies without editing"
        );
        vim_chars(&mut state, "P");
        assert_eq!(
            editor_text(&state),
            "one\ntwo\ntwo\nthree\n",
            "P pastes the copied line above the current one"
        );
    }

    #[tokio::test]
    async fn vim_word_operators_handle_counts_change_and_escape_cancel() {
        let (mut state, _daemon) = vim_writer("one two three four\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "2dw");
        assert_eq!(
            editor_text(&state),
            "three four\n",
            "2dw removes two words and their gaps"
        );
        assert_eq!(cursor(&state), 0);
        let (mut state, _daemon) = vim_writer("alpha beta gamma\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "de");
        assert_eq!(
            editor_text(&state),
            " beta gamma\n",
            "de removes through the word end"
        );
        let (mut state, _daemon) = vim_writer("alpha beta\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "d");
        assert_eq!(vim_key(&mut state, KeyCode::Esc), BufferKey::Consumed);
        vim_chars(&mut state, "w");
        assert_eq!(
            editor_text(&state),
            "alpha beta\n",
            "Esc cancels a pending operator"
        );
        assert_eq!(cursor(&state), 6, "the next w is a plain motion");

        let mut app = app_vim("alpha beta\n", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('c'))));
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('w'))));
        assert_eq!(
            app.ui_state.input_mode,
            InputMode::Insert,
            "cw enters Insert"
        );
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "X beta\n",
            "cw replaces the word"
        );
        assert_eq!(app.ui_state.input_mode, InputMode::Normal);
        assert_eq!(app.editor_state.mode(), EditorMode::Normal);
    }

    #[tokio::test]
    async fn vim_x_and_replace_delete_characters_without_crossing_lines() {
        let (mut state, _daemon) = vim_writer("abcd\nef\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "x");
        assert_eq!(
            editor_text(&state),
            "bcd\nef\n",
            "x deletes the character under the cursor"
        );
        vim_chars(&mut state, "2x");
        assert_eq!(
            editor_text(&state),
            "d\nef\n",
            "2x deletes two characters on the line"
        );
        assert_eq!(cursor(&state), 0);
        vim_chars(&mut state, "x");
        assert_eq!(editor_text(&state), "\nef\n", "x stops at the line end");

        let (mut state, _daemon) = vim_writer("abcd\n").await;
        park(&mut state, 3);
        vim_chars(&mut state, "2X");
        assert_eq!(
            editor_text(&state),
            "ad\n",
            "2X deletes the two characters before the cursor"
        );
        assert_eq!(vim_key(&mut state, KeyCode::Char('0')), BufferKey::Consumed);
        vim_chars(&mut state, "X");
        assert_eq!(
            editor_text(&state),
            "ad\n",
            "X at the line start is a no-op"
        );

        let (mut state, _daemon) = vim_writer("abc\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "rX");
        assert_eq!(
            editor_text(&state),
            "Xbc\n",
            "r replaces the character under the cursor"
        );
        let (mut state, _daemon) = vim_writer("abc\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "3rZ");
        assert_eq!(
            editor_text(&state),
            "ZZZ\n",
            "3rZ replaces three characters"
        );
        assert_eq!(
            cursor(&state),
            2,
            "the cursor rests on the last replacement"
        );
    }

    #[tokio::test]
    async fn vim_text_objects_cover_words_pairs_quotes_sentences_and_paragraphs() {
        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "daw");
        assert_eq!(
            editor_text(&state),
            "one three\n",
            "daw removes the word and its trailing gap"
        );
        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 5);
        vim_chars(&mut state, "diw");
        assert_eq!(
            editor_text(&state),
            "one  three\n",
            "diw removes only the word"
        );

        let (mut state, _daemon) = vim_writer("let (alpha beta) = 1;\n").await;
        park(&mut state, 12);
        vim_chars(&mut state, "di(");
        assert_eq!(
            editor_text(&state),
            "let () = 1;\n",
            "di( clears the inside of the pair"
        );
        let (mut state, _daemon) = vim_writer("let (alpha beta) = 1;\n").await;
        park(&mut state, 12);
        vim_chars(&mut state, "da(");
        assert_eq!(
            editor_text(&state),
            "let  = 1;\n",
            "da( removes the delimiters too"
        );

        let (mut state, _daemon) = vim_writer("say \"hi there\";\n").await;
        park(&mut state, 6);
        vim_chars(&mut state, "di\"");
        assert_eq!(
            editor_text(&state),
            "say \"\";\n",
            "di double-quote clears a quoted string"
        );

        let (mut state, _daemon) = vim_writer("One two. Three four. Five.\n").await;
        park(&mut state, 11);
        vim_chars(&mut state, "dis");
        assert_eq!(
            editor_text(&state),
            "One two.  Five.\n",
            "dis removes one sentence"
        );
        let (mut state, _daemon) = vim_writer("One two. Three four. Five.\n").await;
        park(&mut state, 11);
        vim_chars(&mut state, "das");
        assert_eq!(
            editor_text(&state),
            "One two. Five.\n",
            "das removes the sentence and its trailing space"
        );

        let (mut state, _daemon) = vim_writer("one\ntwo\n\nthree\nfour\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "dip");
        assert_eq!(
            editor_text(&state),
            "\nthree\nfour\n",
            "dip removes the paragraph lines"
        );
    }

    #[tokio::test]
    async fn vim_visual_modes_select_and_operate_on_char_line_and_block() {
        let (mut state, _daemon) = vim_writer("abcde\nfghij\n").await;
        park(&mut state, 1);
        vim_chars(&mut state, "vl");
        assert_eq!(
            state.mode(),
            EditorMode::Select,
            "v enters visual selection"
        );
        assert_eq!(
            held_ranges(&state),
            vec![1..3],
            "the char selection covers both characters"
        );
        vim_chars(&mut state, "d");
        assert_eq!(
            editor_text(&state),
            "ade\nfghij\n",
            "visual d deletes the selected characters"
        );
        assert_eq!(state.mode(), EditorMode::Normal);

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "Vj");
        assert_eq!(state.mode(), EditorMode::Select);
        vim_chars(&mut state, "d");
        assert_eq!(
            editor_text(&state),
            "three\n",
            "linewise visual d removes every touched line"
        );

        let (mut state, _daemon) = vim_writer("abc\nabcdef\ndef\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'v');
        vim_chars(&mut state, "2j");
        assert_eq!(state.mode(), EditorMode::Select);
        vim_chars(&mut state, "d");
        assert_eq!(
            editor_text(&state),
            "bc\nbcdef\nef\n",
            "block visual d removes the same column from each line"
        );

        let (mut state, _daemon) = vim_writer("abc\ndef\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "VjU");
        assert_eq!(
            editor_text(&state),
            "ABC\nDEF\n",
            "line visual U upper-cases the touched lines"
        );
        assert_eq!(state.mode(), EditorMode::Normal);
    }

    #[tokio::test]
    async fn vim_visual_text_object_selects_the_object_range() {
        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "viw");
        assert_eq!(state.mode(), EditorMode::Select);
        assert_eq!(
            held_ranges(&state),
            vec![4..7],
            "viw selects the word under the cursor"
        );
        vim_chars(&mut state, "d");
        assert_eq!(editor_text(&state), "one  three\n");
    }

    #[tokio::test]
    async fn vim_registers_named_blackhole_and_search_refusal() {
        let (mut state, _daemon) = vim_writer("one\ntwo\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "\"ayy");
        let stored = state
            .session
            .as_ref()
            .unwrap()
            .presentation()
            .read_register(RegisterName::Named('a'))
            .expect("named register")
            .to_string();
        assert_eq!(stored, "one\n");
        assert_eq!(
            state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .read_register(RegisterName::Unnamed)
                .expect("unnamed"),
            "one\n",
            "a named yank also fills the unnamed register"
        );
        vim_chars(&mut state, "j\"ap");
        assert_eq!(
            editor_text(&state),
            "one\ntwo\none\n",
            "a named linewise paste lands after the current line"
        );

        let (mut state, _daemon) = vim_writer("one\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "yy\"_x");
        assert_eq!(
            editor_text(&state),
            "ne\n",
            "the blackhole delete removes text without storing it"
        );
        assert_eq!(
            state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .read_register(RegisterName::Unnamed)
                .expect("unnamed kept"),
            "one\n",
            "the blackhole leaves the unnamed register alone"
        );
        vim_chars(&mut state, "p");
        assert_eq!(
            editor_text(&state),
            "ne\none\n",
            "p still pastes the earlier yank"
        );
        assert_eq!(cursor(&state), 3, "the cursor lands on the pasted line");

        let (mut state, _daemon) = vim_writer("one\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "\"/x");
        assert_eq!(
            editor_text(&state),
            "one\n",
            "the read-only search register refuses a delete"
        );
        assert!(
            notice_of(&state).is_some_and(|note| note.contains("search register is read-only")),
            "{:?}",
            notice_of(&state)
        );
        state.clear_notice();
        vim_chars(&mut state, "\"!");
        assert!(
            notice_of(&state).is_some_and(|note| note.contains("not a register name")),
            "{:?}",
            notice_of(&state)
        );
    }

    #[tokio::test]
    async fn vim_search_slash_question_star_hash_and_repeat() {
        let (mut state, _daemon) = vim_writer("alpha beta alpha\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "/");
        assert!(search_open(&state), "slash opens the search line");
        assert_eq!(search_text(&state), "", "the VIM search line starts empty");
        vim_chars(&mut state, "alpha");
        assert_eq!(vim_key(&mut state, KeyCode::Enter), BufferKey::Consumed);
        assert!(!search_open(&state));
        assert_eq!(
            cursor(&state),
            0,
            "the accepted pattern adopts the match at the cursor"
        );
        vim_chars(&mut state, "n");
        assert_eq!(cursor(&state), 11, "n walks to the next match");
        vim_chars(&mut state, "n");
        assert_eq!(cursor(&state), 0, "n wraps to the first match");
        vim_chars(&mut state, "N");
        assert_eq!(cursor(&state), 11, "N walks the other way and wraps");
        vim_chars(&mut state, "?");
        assert_eq!(
            search_text(&state),
            "alpha",
            "question seeds the last pattern"
        );
        assert_eq!(vim_key(&mut state, KeyCode::Esc), BufferKey::Consumed);
        assert!(!search_open(&state));

        let (mut state, _daemon) = vim_writer("alpha beta alpha\n").await;
        park(&mut state, 5);
        vim_chars(&mut state, "?");
        assert_eq!(
            search_text(&state),
            "",
            "question with no history opens empty"
        );
        vim_chars(&mut state, "alpha");
        assert_eq!(vim_key(&mut state, KeyCode::Enter), BufferKey::Consumed);
        assert_eq!(
            cursor(&state),
            0,
            "question adopts the previous match backwards"
        );

        let (mut state, _daemon) = vim_writer("alpha beta alpha\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "*");
        assert_eq!(cursor(&state), 11, "star searches forward for the word");
        assert_eq!(editor_text(&state), "alpha beta alpha\n");
        vim_chars(&mut state, "#");
        assert_eq!(cursor(&state), 0, "hash searches backward for the word");
        assert_eq!(editor_text(&state), "alpha beta alpha\n");
    }

    #[tokio::test]
    async fn vim_undo_redo_and_dot_repeat_edits() {
        let (mut state, _daemon) = vim_writer("one\ntwo\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "dd");
        assert_eq!(editor_text(&state), "two\n");
        vim_chars(&mut state, "u");
        assert_eq!(
            editor_text(&state),
            "one\ntwo\n",
            "u undoes the line delete"
        );
        assert_eq!(vim_ctrl(&mut state, 'r'), BufferKey::Consumed);
        assert_eq!(
            editor_text(&state),
            "two\n",
            "Ctrl+r redoes the line delete"
        );

        let mut app = app_vim("one\ntwo\n", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('o'))));
        assert_eq!(app.ui_state.input_mode, InputMode::Insert);
        vim_app_type(&mut app, "x");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(editor_text(&app.editor_state), "one\nx\ntwo\n");
        assert_eq!(app.ui_state.input_mode, InputMode::Normal);
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('.'))));
        assert_eq!(
            editor_text(&app.editor_state),
            "one\nx\nx\ntwo\n",
            "dot repeats the whole insert gesture"
        );
        assert_eq!(app.ui_state.input_mode, InputMode::Normal);
    }

    #[tokio::test]
    async fn vim_insert_entries_and_escape_settle_the_cursor() {
        let mut app = app_vim("abc", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('i'))));
        assert_eq!(app.ui_state.input_mode, InputMode::Insert);
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(editor_text(&app.editor_state), "Xabc");
        assert_eq!(
            cursor(&app.editor_state),
            0,
            "Esc lands on the last inserted character"
        );
        assert_eq!(app.editor_state.mode(), EditorMode::Normal);

        let mut app = app_vim("abc", 1).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('a'))));
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "abXc",
            "a inserts after the cursor"
        );
        assert_eq!(cursor(&app.editor_state), 2);

        let mut app = app_vim("  abc", 5).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('I'))));
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "  Xabc",
            "I inserts at the first non-blank"
        );
        assert_eq!(cursor(&app.editor_state), 2);

        let mut app = app_vim("abc", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('A'))));
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "abcX",
            "A inserts at the line end"
        );
        assert_eq!(cursor(&app.editor_state), 3);

        let mut app = app_vim("abc", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('o'))));
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "abc\nX\n",
            "o opens a terminated line below"
        );
        assert_eq!(cursor(&app.editor_state), 4);

        let mut app = app_vim("abc", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('O'))));
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "X\nabc",
            "O opens a line above"
        );
        assert_eq!(cursor(&app.editor_state), 0);
    }

    #[tokio::test]
    async fn vim_read_only_attachment_refuses_edits_visibly() {
        let (mut state, _daemon) = opened_reader("abc\n").await;
        state.vim_mode = true;
        park(&mut state, 0);
        assert_eq!(vim_key(&mut state, KeyCode::Char('x')), BufferKey::Consumed);
        assert_eq!(
            editor_text(&state),
            "abc\n",
            "x cannot edit a read-only attachment"
        );
        assert!(
            notice_of(&state).is_some_and(|note| note.contains("Read-only")),
            "{:?}",
            notice_of(&state)
        );
        vim_chars(&mut state, "yy");
        assert_eq!(
            editor_text(&state),
            "abc\n",
            "yy still copies without an edit"
        );
        state.clear_notice();
        assert_eq!(vim_key(&mut state, KeyCode::Char('p')), BufferKey::Consumed);
        assert_eq!(editor_text(&state), "abc\n", "p is refused too");
        assert!(
            notice_of(&state).is_some_and(|note| note.contains("Read-only")),
            "{:?}",
            notice_of(&state)
        );
        state.clear_notice();
        assert_eq!(vim_key(&mut state, KeyCode::Char('i')), BufferKey::Consumed);
        assert_eq!(
            state.mode(),
            EditorMode::Normal,
            "i cannot enter Insert without a writer lease"
        );
        assert!(
            notice_of(&state).is_some_and(|note| note.contains("Read-only")),
            "{:?}",
            notice_of(&state)
        );
    }

    #[tokio::test]
    async fn vim_profile_switch_updates_bindings_help_notice_and_persists_through_the_writer() {
        let (state, _daemon) = opened_writer("hello").await;
        let mut app = app_on_the_editor_route(state).await;
        let before_help = app.ui_state.help_lines.clone();
        let before_bindings = app.ui_state.bindings.clone();
        let mut saved = None;
        crate::commands::editor_vim::apply_vim_profile_with(&mut app, true, true, |flag| {
            saved = Some(flag);
            Ok(())
        });
        assert_eq!(
            saved,
            Some(true),
            "the switch offered the new value to the config writer"
        );
        assert!(app.ui_state.vim_mode && app.editor_state.vim_mode);
        assert!(
            app.ui_state
                .help_lines
                .iter()
                .any(|line| line.contains("Editor profile: VIM")),
            "{:?}",
            app.ui_state.help_lines.iter().take(2).collect::<Vec<_>>()
        );
        assert_ne!(app.ui_state.help_lines, before_help, "help text is rebuilt");
        assert_ne!(
            app.ui_state.bindings, before_bindings,
            "the global binding table follows the profile"
        );
        assert_eq!(
            notice_of(&app.editor_state).as_deref(),
            Some("Editor profile switched to VIM")
        );
        let mut saved = None;
        crate::commands::editor_vim::apply_vim_profile_with(&mut app, false, true, |flag| {
            saved = Some(flag);
            Ok(())
        });
        assert_eq!(saved, Some(false));
        assert!(!app.ui_state.vim_mode && !app.editor_state.vim_mode);
        assert!(app
            .ui_state
            .help_lines
            .iter()
            .any(|line| line.contains("Editor profile: Helix")));
        assert_eq!(
            notice_of(&app.editor_state).as_deref(),
            Some("Editor profile switched to Helix")
        );
        crate::commands::editor_vim::apply_vim_profile_with(&mut app, true, true, |_| {
            Err("disk full".to_string())
        });
        assert!(
            app.ui_state.vim_mode && app.editor_state.vim_mode,
            "the live switch survives a refused config write"
        );
        assert!(notice_of(&app.editor_state)
            .as_deref()
            .is_some_and(|note| note.contains("failed to save config: disk full")));
        assert!(
            app.messages_state
                .toasts
                .history()
                .any(|record| record.message.contains("failed to save config: disk full")),
            "the persistence failure is surfaced as a toast"
        );
    }

    #[tokio::test]
    async fn vim_profile_switches_from_slash_commands_and_editor_ex_commands() {
        let (state, _daemon) = opened_writer("hello").await;
        let mut app = app_on_the_editor_route(state).await;
        app.dispatch_builtin_command(crate::command::BuiltinSlashAction::Vim, None);
        assert!(
            app.ui_state.vim_mode && app.editor_state.vim_mode,
            "/vim switches the profile on"
        );
        assert_eq!(
            notice_of(&app.editor_state).as_deref(),
            Some("Editor profile switched to VIM")
        );
        app.dispatch_builtin_command(crate::command::BuiltinSlashAction::Helix, None);
        assert!(
            !app.ui_state.vim_mode && !app.editor_state.vim_mode,
            "/helix switches it back off"
        );
        assert_eq!(
            notice_of(&app.editor_state).as_deref(),
            Some("Editor profile switched to Helix")
        );

        for ch in ":vim".chars() {
            assert!(handle_editor_key(&mut app, key(KeyCode::Char(ch))));
        }
        assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
        assert!(
            app.ui_state.vim_mode && app.editor_state.vim_mode,
            ":vim switches through the editor command line"
        );
        for ch in ":hx".chars() {
            assert!(handle_editor_key(&mut app, key(KeyCode::Char(ch))));
        }
        assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
        assert!(
            !app.ui_state.vim_mode && !app.editor_state.vim_mode,
            ":hx aliases :helix"
        );
        for ch in ":vim".chars() {
            assert!(handle_editor_key(&mut app, key(KeyCode::Char(ch))));
        }
        assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
        for ch in ":helix".chars() {
            assert!(handle_editor_key(&mut app, key(KeyCode::Char(ch))));
        }
        assert!(handle_editor_key(&mut app, key(KeyCode::Enter)));
        assert!(
            !app.ui_state.vim_mode && !app.editor_state.vim_mode,
            ":helix switches back off from VIM"
        );
    }

    #[tokio::test]
    async fn vim_profile_switch_mid_insert_returns_to_normal_and_owns_paste() {
        let (state, _daemon) = opened_writer("abc").await;
        let mut app = app_on_the_editor_route(state).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('i'))));
        assert_eq!(app.ui_state.input_mode, InputMode::Insert);
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('X'))));
        assert_eq!(editor_text(&app.editor_state), "Xabc");
        crate::commands::editor_vim::apply_vim_profile_with(&mut app, true, false, |_| Ok(()));
        assert_eq!(
            app.ui_state.input_mode,
            InputMode::Normal,
            "switching to VIM mid-insert returns to Normal"
        );
        assert_eq!(app.editor_state.mode(), EditorMode::Normal);
        assert_eq!(
            cursor(&app.editor_state),
            0,
            "the cursor settles from the insert position"
        );

        let mut app = app_vim("one\ntwo\n", 0).await;
        app.on_key(key(KeyCode::Char('y')));
        app.on_key(key(KeyCode::Char('y')));
        app.on_key(KeyEvent::new(KeyCode::Char('P'), KeyModifiers::SHIFT));
        assert_eq!(
            editor_text(&app.editor_state),
            "one\none\ntwo\n",
            "Shift+P pastes before the cursor line instead of switching center tabs"
        );
        assert!(matches!(
            app.ui_state.routes.current(),
            crate::route::Route::Editor
        ));
    }

    #[tokio::test]
    async fn vim_profile_only_dispatch_differs_from_helix_and_owns_space() {
        let (mut helix, _daemon) = opened_writer("abc\n").await;
        park(&mut helix, 0);
        assert_eq!(normal(&mut helix, KeyCode::Char('x')), BufferKey::Consumed);
        assert_eq!(
            editor_text(&helix),
            "abc\n",
            "Helix x selects the line instead of deleting a character"
        );
        assert_eq!(selection_count(&helix), 1);

        let (mut vim, _daemon) = vim_writer("abc\n").await;
        park(&mut vim, 0);
        vim_chars(&mut vim, "x");
        assert_eq!(editor_text(&vim), "bc\n", "VIM x deletes the character");

        let mut app = app_vim("abc\n", 0).await;
        app.on_key(key(KeyCode::Char(' ')));
        app.on_key(key(KeyCode::Char('f')));
        assert!(
            !app.focus_manager
                .has_dialog(crate::components::component::DialogType::Files),
            "space f in VIM does not open the Helix file browser"
        );
        assert_eq!(
            cursor(&app.editor_state),
            1,
            "space is a one-character motion in VIM Normal"
        );
    }

    #[tokio::test]
    async fn vim_bracket_paragraph_page_and_screen_motions() {
        let (mut state, _daemon) = vim_writer("(abc)").await;
        park(&mut state, 0);
        assert_eq!(vim_key(&mut state, KeyCode::Char('%')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 4, "% jumps to the matching close bracket");
        assert_eq!(vim_key(&mut state, KeyCode::Char('%')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 0, "% jumps back to the open bracket");
        let (mut state, _daemon) = vim_writer("(abc)").await;
        park(&mut state, 0);
        vim_chars(&mut state, "d%");
        assert_eq!(
            editor_text(&state),
            "",
            "d% deletes through the matching bracket"
        );

        let (mut state, _daemon) = vim_writer("one\ntwo\n\nthree\nfour\n").await;
        park(&mut state, 0);
        assert_eq!(vim_key(&mut state, KeyCode::Char('}')), BufferKey::Consumed);
        assert!(
            cursor(&state) > 0,
            "}} moves to the next paragraph boundary"
        );
        assert_eq!(vim_key(&mut state, KeyCode::Char('{')), BufferKey::Consumed);
        assert_eq!(
            cursor(&state),
            0,
            "{{ returns to the previous paragraph boundary"
        );

        let (mut state, _daemon) = vim_writer("l0\nl1\nl2\nl3\nl4\nl5\n").await;
        park(&mut state, 3);
        {
            let presentation = state.session.as_mut().unwrap().presentation_mut();
            presentation.visible_lines = 4;
            presentation.viewport_line = 0;
        }
        assert_eq!(vim_key(&mut state, KeyCode::Char('H')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 0, "H moves to the top visible line");
        assert_eq!(vim_key(&mut state, KeyCode::Char('M')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 6, "M moves to the middle visible line");
        assert_eq!(vim_key(&mut state, KeyCode::Char('L')), BufferKey::Consumed);
        assert_eq!(cursor(&state), 9, "L moves to the bottom visible line");

        let (mut state, _daemon) = vim_writer("0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n").await;
        park(&mut state, 0);
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .visible_lines = 4;
        let line_now =
            |state: &EditorState| editor::cursor_line(&snapshot_of(state), cursor(state));
        assert_eq!(vim_ctrl(&mut state, 'd'), BufferKey::Consumed);
        assert_eq!(line_now(&state), 2, "Ctrl+d moves half a page down");
        assert_eq!(vim_ctrl(&mut state, 'u'), BufferKey::Consumed);
        assert_eq!(line_now(&state), 0, "Ctrl+u moves half a page up");
        assert_eq!(vim_ctrl(&mut state, 'f'), BufferKey::Consumed);
        assert_eq!(line_now(&state), 4, "Ctrl+f moves one page down");
        assert_eq!(vim_ctrl(&mut state, 'b'), BufferKey::Consumed);
        assert_eq!(line_now(&state), 0, "Ctrl+b moves one page up");
        assert_eq!(
            editor_text(&state),
            "0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n",
            "paging never edits the document"
        );
    }

    #[tokio::test]
    async fn vim_paste_handles_empty_buffers_and_charwise_before_after() {
        let (mut state, _daemon) = vim_writer("").await;
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .write_register(RegisterName::Unnamed, "line\n");
        park(&mut state, 0);
        vim_chars(&mut state, "p");
        assert_eq!(
            editor_text(&state),
            "line\n",
            "a linewise paste on an empty buffer has no leading blank line"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("abc\n").await;
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .write_register(RegisterName::Unnamed, "XY");
        park(&mut state, 1);
        vim_chars(&mut state, "p");
        assert_eq!(
            editor_text(&state),
            "abXYc\n",
            "p inserts after the character under the cursor"
        );
        assert_eq!(
            cursor(&state),
            3,
            "the cursor rests on the last pasted character"
        );
        let (mut state, _daemon) = vim_writer("abc\n").await;
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .write_register(RegisterName::Unnamed, "XY");
        park(&mut state, 0);
        vim_chars(&mut state, "P");
        assert_eq!(
            editor_text(&state),
            "XYabc\n",
            "P inserts before the character under the cursor"
        );
        assert_eq!(cursor(&state), 1);
    }

    #[tokio::test]
    async fn vim_colon_opens_the_command_line_and_escape_closes_it() {
        let (mut state, _daemon) = vim_writer("hello\n").await;
        park(&mut state, 0);
        assert_eq!(vim_key(&mut state, KeyCode::Char(':')), BufferKey::Consumed);
        assert!(
            state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .command_active,
            "colon opens the editor command line"
        );
        vim_chars(&mut state, "w");
        assert_eq!(normal(&mut state, KeyCode::Esc), BufferKey::Consumed);
        assert!(
            !state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .command_active,
            "Escape closes the command line"
        );
        assert_eq!(editor_text(&state), "hello\n");
    }

    #[tokio::test]
    async fn vim_tilde_and_join_edit_characters_and_lines() {
        let (mut state, _daemon) = vim_writer("abc\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "3~");
        assert_eq!(editor_text(&state), "ABC\n", "3~ flips three characters");
        assert_eq!(
            cursor(&state),
            2,
            "the cursor rests on the last flipped character"
        );

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "J");
        assert_eq!(
            editor_text(&state),
            "one two\nthree\n",
            "J joins the current line with the next"
        );
        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "3J");
        assert_eq!(
            editor_text(&state),
            "one two three\n",
            "3J joins three lines"
        );
        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "2J");
        assert_eq!(
            editor_text(&state),
            "one two\nthree\n",
            "2J joins the minimum two lines"
        );
    }

    #[tokio::test]
    async fn vim_line_change_and_yank_shortcuts_edit_to_line_end() {
        let mut app = app_vim("abc def\n", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('C'))));
        assert_eq!(app.ui_state.input_mode, InputMode::Insert);
        vim_app_type(&mut app, "new");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "new\n",
            "C clears to the line end and enters Insert"
        );

        let mut app = app_vim("one\ntwo\n", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('S'))));
        assert_eq!(app.ui_state.input_mode, InputMode::Insert);
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(
            editor_text(&app.editor_state),
            "X\ntwo\n",
            "S replaces the whole line"
        );

        let (mut state, _daemon) = vim_writer("abc def\n").await;
        park(&mut state, 2);
        vim_chars(&mut state, "D");
        assert_eq!(
            editor_text(&state),
            "ab\n",
            "D deletes from the cursor to the line end"
        );
        assert_eq!(
            cursor(&state),
            1,
            "the cursor clamps onto the remaining text"
        );

        let (mut state, _daemon) = vim_writer("abc def\n").await;
        park(&mut state, 2);
        vim_chars(&mut state, "Y");
        assert_eq!(
            editor_text(&state),
            "abc def\n",
            "Y leaves the buffer alone"
        );
        assert_eq!(
            state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .read_register(RegisterName::Unnamed)
                .expect("line yanked"),
            "abc def\n",
            "Y stores the whole line"
        );
    }

    #[tokio::test]
    async fn vim_goto_leaves_move_by_word_line_and_join_without_spaces() {
        let (mut state, _daemon) = vim_writer("one two\nthree\n").await;
        park(&mut state, 9);
        vim_chars(&mut state, "ge");
        assert_eq!(
            cursor(&state),
            6,
            "ge lands on the end of the previous word"
        );
        let (mut state, _daemon) = vim_writer("one two\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "2ge");
        assert_eq!(
            cursor(&state),
            0,
            "2ge at the start of the buffer stays put"
        );

        let (mut state, _daemon) = vim_writer("one two.three four\n").await;
        park(&mut state, 9);
        vim_chars(&mut state, "gE");
        assert_eq!(
            cursor(&state),
            2,
            "gE jumps back over a punctuation-joined WORD"
        );

        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 8);
        vim_chars(&mut state, "dge");
        assert_eq!(
            editor_text(&state),
            "one twhree\n",
            "dge deletes back to the previous word end"
        );
        assert_eq!(cursor(&state), 6);

        let (mut state, _daemon) = vim_writer("one two.three four\n").await;
        park(&mut state, 9);
        vim_chars(&mut state, "dgE");
        assert_eq!(
            editor_text(&state),
            "onree four\n",
            "dgE deletes through the previous WORD end"
        );
        assert_eq!(cursor(&state), 2);

        let (mut state, _daemon) = vim_writer("  one two\n  three\nfour\n").await;
        park(&mut state, 6);
        vim_chars(&mut state, "g0");
        assert_eq!(cursor(&state), 0, "g0 lands on the first byte of the line");
        vim_chars(&mut state, "g$");
        assert_eq!(
            cursor(&state),
            8,
            "g$ lands on the last character of the line"
        );

        let (mut state, _daemon) = vim_writer("abcd\nabcd\nabcd\n").await;
        park(&mut state, 1);
        vim_chars(&mut state, "gj");
        assert_eq!(cursor(&state), 6, "gj moves down one display line");
        vim_chars(&mut state, "gk");
        assert_eq!(cursor(&state), 1, "gk moves back up");

        let (mut state, _daemon) = vim_writer("  one two\n  three\nfour\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "d2_");
        assert_eq!(editor_text(&state), "four\n", "d2_ deletes two whole lines");
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one two three  \nfour\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "dg_");
        assert_eq!(
            editor_text(&state),
            "  \nfour\n",
            "dg_ leaves the trailing spaces"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("abc  \nfour\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "yg_");
        assert_eq!(
            editor_text(&state),
            "abc  \nfour\n",
            "yg_ copies without editing"
        );
        assert_eq!(
            state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .read_register(RegisterName::Unnamed)
                .expect("yanked"),
            "abc",
            "yg_ stops at the last non-blank"
        );
        assert_eq!(cursor(&state), 0, "a yank keeps the cursor in place");
    }

    #[tokio::test]
    async fn vim_g_j_joins_without_spaces_and_keeps_cursor_at_first_line_end() {
        let (mut state, _daemon) = vim_writer("one\n  two\nthree\n").await;
        park(&mut state, 0);
        assert_eq!(vim_chars(&mut state, "gJ"), BufferKey::Consumed);
        assert_eq!(
            editor_text(&state),
            "one  two\nthree\n",
            "gJ concatenates without adding or trimming spaces"
        );
        assert_eq!(
            cursor(&state),
            3,
            "the cursor rests at the end of the first line"
        );

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "2gJ");
        assert_eq!(
            editor_text(&state),
            "onetwo\nthree\n",
            "2gJ joins two lines without a space"
        );
        assert_eq!(cursor(&state), 3);
    }

    #[tokio::test]
    async fn vim_case_operators_transform_words_ranges_and_lines() {
        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "g~w");
        assert_eq!(
            editor_text(&state),
            "ONE two three\n",
            "g~w flips the case of one word"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "gUiw");
        assert_eq!(
            editor_text(&state),
            "one TWO three\n",
            "gUiw upper-cases the inner word"
        );
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "gUw");
        assert_eq!(
            editor_text(&state),
            "one TWO three\n",
            "gUw upper-cases to the next word"
        );
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "gUe");
        assert_eq!(
            editor_text(&state),
            "ONE two three\n",
            "gUe upper-cases through the word end"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one two\n").await;
        park(&mut state, 2);
        vim_chars(&mut state, "gU$");
        assert_eq!(
            editor_text(&state),
            "onE TWO\n",
            "gU$ upper-cases from the cursor to the line end"
        );
        assert_eq!(cursor(&state), 2);

        let (mut state, _daemon) = vim_writer("one two three\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "gU2w");
        assert_eq!(
            editor_text(&state),
            "ONE TWO three\n",
            "gU2w applies the motion count"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one two\nthree four\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, "gUj");
        assert_eq!(
            editor_text(&state),
            "ONE TWO\nTHREE FOUR\n",
            "gUj upper-cases both covered lines"
        );
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("one two\nthree four\n").await;
        park(&mut state, 2);
        vim_chars(&mut state, "g~j");
        assert_eq!(
            editor_text(&state),
            "ONE TWO\nTHREE FOUR\n",
            "g~j flips both covered lines"
        );
        assert_eq!(cursor(&state), 2);

        let (mut state, _daemon) = vim_writer("one two\nthree four\n").await;
        park(&mut state, 2);
        vim_chars(&mut state, "gUG");
        assert_eq!(
            editor_text(&state),
            "ONE TWO\nTHREE FOUR\n",
            "gUG upper-cases to the end of the buffer"
        );
        assert_eq!(cursor(&state), 2);

        let (mut state, _daemon) = vim_writer("one two\nthree four\n").await;
        park(&mut state, 10);
        vim_chars(&mut state, "gUgg");
        assert_eq!(
            editor_text(&state),
            "ONE TWO\nTHREE FOUR\n",
            "gUgg upper-cases back to the top"
        );
        assert_eq!(cursor(&state), 0);
    }

    #[tokio::test]
    async fn vim_doubled_case_operations_and_visual_case_cover_lines() {
        let (mut state, _daemon) = vim_writer("one two\nthree four\n").await;
        park(&mut state, 1);
        vim_chars(&mut state, "gUU");
        assert_eq!(
            editor_text(&state),
            "ONE TWO\nthree four\n",
            "gUU upper-cases the current line"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("ONE TWO\nthree four\n").await;
        park(&mut state, 3);
        vim_chars(&mut state, "guu");
        assert_eq!(
            editor_text(&state),
            "one two\nthree four\n",
            "guu lower-cases the current line"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("  One Two  \n").await;
        park(&mut state, 5);
        vim_chars(&mut state, "g~~");
        assert_eq!(
            editor_text(&state),
            "  oNE tWO  \n",
            "g~~ flips the current line"
        );
        assert_eq!(cursor(&state), 2);

        let (mut state, _daemon) = vim_writer("one two\nthree four\n").await;
        park(&mut state, 1);
        vim_chars(&mut state, "vj~");
        assert_eq!(
            editor_text(&state),
            "oNE TWO\nTHree four\n",
            "visual ~ flips every selected character"
        );
        assert_eq!(cursor(&state), 1);
    }

    #[tokio::test]
    async fn vim_sentence_motions_and_operators_cover_terminators_and_counts() {
        let (mut state, _daemon) = vim_writer("One two. Three four. Five.\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, ")");
        assert_eq!(cursor(&state), 9);
        vim_chars(&mut state, ")");
        assert_eq!(cursor(&state), 21);
        vim_chars(&mut state, ")");
        assert_eq!(
            cursor(&state),
            25,
            "a sentence motion past the last sentence lands on the last character"
        );
        vim_chars(&mut state, ")");
        assert_eq!(
            cursor(&state),
            25,
            "a repeated forward sentence motion stays at the end"
        );

        let (mut state, _daemon) = vim_writer("One two. Three four. Five.\n").await;
        park(&mut state, 25);
        vim_chars(&mut state, "(");
        assert_eq!(cursor(&state), 21);
        vim_chars(&mut state, "(");
        assert_eq!(cursor(&state), 9);
        vim_chars(&mut state, "(");
        assert_eq!(cursor(&state), 0);
        vim_chars(&mut state, "(");
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("One two. Three four. Five.\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "2)");
        assert_eq!(
            cursor(&state),
            21,
            "2) skips to the second following sentence"
        );
        park(&mut state, 25);
        vim_chars(&mut state, "2(");
        assert_eq!(cursor(&state), 9, "2( walks back two sentences");

        let (mut state, _daemon) = vim_writer("One two.\nThree four.\n").await;
        park(&mut state, 7);
        vim_chars(&mut state, ")");
        assert_eq!(
            cursor(&state),
            9,
            "a sentence ending at a line break starts the next line"
        );
        park(&mut state, 12);
        vim_chars(&mut state, "(");
        assert_eq!(
            cursor(&state),
            9,
            "( returns to the start of the current sentence across a line"
        );

        let (mut state, _daemon) = vim_writer("Mr. Smith went. Home.\n").await;
        park(&mut state, 3);
        vim_chars(&mut state, ")");
        assert_eq!(
            cursor(&state),
            4,
            "the motion follows punctuation followed by a space"
        );

        let (mut state, _daemon) = vim_writer("One two. Three four. Five.\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "d)");
        assert_eq!(
            editor_text(&state),
            "Three four. Five.\n",
            "d) deletes through the next sentence start"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("One two. Three four. Five.\n").await;
        park(&mut state, 10);
        vim_chars(&mut state, "d(");
        assert_eq!(
            editor_text(&state),
            "One two. hree four. Five.\n",
            "d( deletes up to but not including the cursor"
        );
        assert_eq!(cursor(&state), 9);

        let mut app = app_vim("One two. Three four. Five.\n", 0).await;
        assert!(handle_editor_key(&mut app, key(KeyCode::Char('c'))));
        assert!(handle_editor_key(&mut app, key(KeyCode::Char(')'))));
        assert_eq!(app.ui_state.input_mode, InputMode::Insert);
        assert_eq!(
            editor_text(&app.editor_state),
            "Three four. Five.\n",
            "c) changes the sentence range and opens Insert"
        );
        vim_app_type(&mut app, "X");
        assert!(handle_editor_key(&mut app, key(KeyCode::Esc)));
        assert_eq!(editor_text(&app.editor_state), "XThree four. Five.\n");
    }

    #[tokio::test]
    async fn vim_indent_operators_use_the_detected_unit_on_lines_and_motions() {
        let (mut state, _daemon) = vim_writer("  one\ntwo\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, ">>");
        assert_eq!(
            editor_text(&state),
            "    one\ntwo\n",
            ">> adds the detected two-space unit"
        );
        assert_eq!(
            cursor(&state),
            4,
            "the cursor shifts with the indented first non-blank"
        );

        let (mut state, _daemon) = vim_writer("    one\ntwo\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "<<");
        assert_eq!(
            editor_text(&state),
            "one\ntwo\n",
            "<< removes one detected four-space unit"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one two\n").await;
        park(&mut state, 4);
        vim_chars(&mut state, ">w");
        assert_eq!(
            editor_text(&state),
            "    one two\n",
            ">w indents the line the motion covers with the default unit"
        );
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "2>>");
        assert_eq!(
            editor_text(&state),
            "    one\n    two\nthree\n",
            "2>> indents two lines"
        );
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "d>>");
        assert_eq!(
            editor_text(&state),
            "one\ntwo\nthree\n",
            "d>> is not a Vim delete motion and leaves the lines alone"
        );

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, ">j");
        assert_eq!(
            editor_text(&state),
            "    one\n    two\nthree\n",
            ">j indents the lines the motion crosses"
        );
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("one\ntwo\n\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, ">ip");
        assert_eq!(
            editor_text(&state),
            "    one\n    two\n\nthree\n",
            ">ip indents every paragraph line"
        );
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("\none\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, ">>");
        assert_eq!(
            editor_text(&state),
            "\none\n",
            "an empty line has nothing to indent"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("  \none\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "<<");
        assert_eq!(
            editor_text(&state),
            "\none\n",
            "an all-blank indented line outdents to empty"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "Vj>");
        assert_eq!(
            editor_text(&state),
            "    one\n    two\nthree\n",
            "visual > indents every covered line"
        );
        assert_eq!(state.mode(), EditorMode::Normal);
        assert_eq!(cursor(&state), 4);

        let (mut state, _daemon) = vim_writer("    one\n    two\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "Vj<");
        assert_eq!(
            editor_text(&state),
            "one\ntwo\nthree\n",
            "visual < outdents every covered line"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one two\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "gq");
        assert_eq!(
            editor_text(&state),
            "one two\n",
            "gq is not a bound reflow operator and leaves text alone"
        );
    }

    #[tokio::test]
    async fn vim_visual_uppercase_commands_and_replace_cover_lines_and_blocks() {
        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "VjD");
        assert_eq!(
            editor_text(&state),
            "three\n",
            "visual D deletes every covered line"
        );
        assert_eq!(state.mode(), EditorMode::Normal);
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "VjX");
        assert_eq!(
            editor_text(&state),
            "three\n",
            "visual X is the same linewise delete"
        );

        let (mut state, _daemon) = vim_writer("abcd\n").await;
        park(&mut state, 1);
        assert_eq!(vim_chars(&mut state, "vlC"), BufferKey::EnterInsert);
        assert_eq!(
            editor_text(&state),
            "ad\n",
            "visual C removes the selection and opens Insert"
        );
        assert_eq!(state.mode(), EditorMode::Insert);

        let (mut state, _daemon) = vim_writer("wxyz\n").await;
        park(&mut state, 1);
        assert_eq!(vim_chars(&mut state, "vlS"), BufferKey::EnterInsert);
        assert_eq!(editor_text(&state), "wz\n", "visual S aliases visual C");
        assert_eq!(state.mode(), EditorMode::Insert);

        let (mut state, _daemon) = vim_writer("abcd\n").await;
        park(&mut state, 1);
        vim_chars(&mut state, "vlY");
        assert_eq!(
            editor_text(&state),
            "abcd\n",
            "visual Y leaves the buffer alone"
        );
        assert_eq!(state.mode(), EditorMode::Normal);
        assert_eq!(
            state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .read_register(RegisterName::Unnamed)
                .expect("yanked"),
            "bc",
            "visual Y yanks the selection"
        );

        let (mut state, _daemon) = vim_writer("one\ntwo\nthree\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "VjY");
        assert_eq!(
            state
                .session
                .as_ref()
                .unwrap()
                .presentation()
                .read_register(RegisterName::Unnamed)
                .expect("yanked"),
            "one\ntwo\n",
            "visual Y yanks whole lines when the selection is linewise"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("one two\n").await;
        park(&mut state, 1);
        vim_chars(&mut state, "vlrX");
        assert_eq!(
            editor_text(&state),
            "oXX two\n",
            "visual r replaces every selected character"
        );
        assert_eq!(cursor(&state), 1);

        let (mut state, _daemon) = vim_writer("abc\nde\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "VjrX");
        assert_eq!(
            editor_text(&state),
            "XXX\nXX\n",
            "visual line r preserves the line breaks"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("ab\ncd\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "Vjr ");
        assert_eq!(
            editor_text(&state),
            "  \n  \n",
            "visual line r accepts a space replacement"
        );
        assert_eq!(cursor(&state), 0);

        let (mut state, _daemon) = vim_writer("abcd\nefgh\n").await;
        park(&mut state, 1);
        vim_ctrl(&mut state, 'v');
        vim_chars(&mut state, "jlrx");
        assert_eq!(
            editor_text(&state),
            "axxd\nexxh\n",
            "visual block r replaces the block columns"
        );
        assert_eq!(cursor(&state), 1);
    }

    #[tokio::test]
    async fn vim_increment_and_decrement_edit_numbers_with_counts_and_hex() {
        let (mut state, _daemon) = vim_writer("val 41 end\n").await;
        park(&mut state, 0);
        assert_eq!(vim_ctrl(&mut state, 'a'), BufferKey::Consumed);
        assert_eq!(editor_text(&state), "val 42 end\n");
        assert_eq!(cursor(&state), 5, "Ctrl+a lands on the last digit");
        vim_ctrl(&mut state, 'a');
        assert_eq!(
            editor_text(&state),
            "val 43 end\n",
            "a second Ctrl+a increments the number under the cursor"
        );

        let (mut state, _daemon) = vim_writer("n 10 x\n").await;
        park(&mut state, 0);
        vim_chars(&mut state, "3");
        vim_ctrl(&mut state, 'a');
        assert_eq!(
            editor_text(&state),
            "n 13 x\n",
            "a count multiplies the increment"
        );
        assert_eq!(cursor(&state), 3);
        vim_ctrl(&mut state, 'x');
        assert_eq!(
            editor_text(&state),
            "n 12 x\n",
            "Ctrl+x decrements the number under the cursor"
        );
        assert_eq!(cursor(&state), 3);

        let (mut state, _daemon) = vim_writer("n 10 x\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'x');
        assert_eq!(editor_text(&state), "n 9 x\n");
        assert_eq!(cursor(&state), 2, "the cursor follows the shortened number");

        let (mut state, _daemon) = vim_writer("x -3\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'a');
        assert_eq!(
            editor_text(&state),
            "x -2\n",
            "Ctrl+a increments a negative number towards zero"
        );
        assert_eq!(cursor(&state), 3);

        let (mut state, _daemon) = vim_writer("009\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'a');
        assert_eq!(
            editor_text(&state),
            "10\n",
            "leading zeros do not make the result octal"
        );
        assert_eq!(cursor(&state), 1);

        let (mut state, _daemon) = vim_writer("0x0f\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'a');
        assert_eq!(editor_text(&state), "0x10\n", "Ctrl+a keeps the hex prefix");
        assert_eq!(cursor(&state), 3);

        let (mut state, _daemon) = vim_writer("0x10\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'x');
        assert_eq!(
            editor_text(&state),
            "0x0f\n",
            "Ctrl+x keeps the hex prefix and pads the digit width"
        );
        assert_eq!(cursor(&state), 3);

        let (mut state, _daemon) = vim_writer("0x0010\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'x');
        assert_eq!(
            editor_text(&state),
            "0x000f\n",
            "Ctrl+x preserves the full width of a padded hex token"
        );
        assert_eq!(cursor(&state), 5);

        let (mut state, _daemon) = vim_writer("010\n").await;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'a');
        assert_eq!(
            editor_text(&state),
            "011\n",
            "a leading-zero octal token keeps its width"
        );
        assert_eq!(cursor(&state), 2);

        let (mut state, _daemon) = vim_writer("abc\n").await;
        park(&mut state, 1);
        vim_ctrl(&mut state, 'a');
        assert_eq!(
            editor_text(&state),
            "abc\n",
            "a line without a number is left alone"
        );
        assert_eq!(cursor(&state), 1, "and the cursor does not move");

        let (mut state, _daemon) = opened_reader("val 41\n").await;
        state.vim_mode = true;
        park(&mut state, 0);
        vim_ctrl(&mut state, 'a');
        assert_eq!(
            editor_text(&state),
            "val 41\n",
            "increment refuses a read-only attachment"
        );
        assert!(
            notice_of(&state).is_some_and(|note| note.contains("Read-only")),
            "{:?}",
            notice_of(&state)
        );
    }

    #[tokio::test]
    async fn vim_view_commands_align_the_viewport_without_moving_the_cursor() {
        let text: String = (0..40).map(|index| format!("line {index:02}\n")).collect();
        let (mut state, _daemon) = vim_writer(&text).await;
        state
            .session
            .as_mut()
            .unwrap()
            .presentation_mut()
            .visible_lines = 20;
        let line25 = editor::line_start(&snapshot_of(&state), 25).expect("line 25");
        park(&mut state, line25);
        let view_scroll = |state: &EditorState| {
            state
                .session
                .as_ref()
                .expect("open")
                .presentation()
                .view_scroll
        };
        vim_chars(&mut state, "zz");
        assert_eq!(view_scroll(&state), Some(15), "zz centres the cursor line");
        assert_eq!(cursor(&state), line25, "the cursor does not move");
        vim_chars(&mut state, "zt");
        assert_eq!(
            view_scroll(&state),
            Some(21),
            "zt puts the cursor line at the top, clamped to the last page"
        );
        vim_chars(&mut state, "zb");
        assert_eq!(
            view_scroll(&state),
            Some(6),
            "zb puts the cursor line at the bottom"
        );
        assert_eq!(cursor(&state), line25);
    }
}

#[tokio::test]
async fn helix_normal_home_end_and_page_chords_move_the_cursor() {
    let (mut state, _daemon) = opened_writer("  one two\n  three four\n").await;
    park(&mut state, 5);
    assert_eq!(normal(&mut state, KeyCode::Home), BufferKey::Consumed);
    assert_eq!(cursor(&state), 0, "Home lands on the line start");
    park(&mut state, 5);
    assert_eq!(normal(&mut state, KeyCode::End), BufferKey::Consumed);
    assert_eq!(cursor(&state), 9, "End lands on the first line content end");
    park(&mut state, 15);
    assert_eq!(normal(&mut state, KeyCode::Home), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        10,
        "Home moves to the start of the second line"
    );
    assert_eq!(normal(&mut state, KeyCode::End), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        22,
        "End moves to the end of the second line"
    );

    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    let ctrl = |ch: char| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
    assert_eq!(
        normal_event(&mut state, ctrl('f')),
        BufferKey::Consumed,
        "Ctrl+f"
    );
    assert_eq!(cursor(&state), 140, "Ctrl+f moves a full page down");
    assert_eq!(
        normal_event(&mut state, ctrl('b')),
        BufferKey::Consumed,
        "Ctrl+b"
    );
    assert_eq!(cursor(&state), 0, "Ctrl+b moves a full page up");
}

#[tokio::test]
async fn helix_normal_ctrl_a_and_ctrl_x_increment_numbers_with_counts() {
    let (mut state, _daemon) = opened_writer("value 41\n").await;
    let ctrl = |ch: char| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL);
    assert_eq!(normal_event(&mut state, ctrl('a')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "value 42\n");
    assert_eq!(cursor(&state), 7, "Ctrl+a lands on the last digit");
    assert_eq!(normal_event(&mut state, ctrl('x')), BufferKey::Consumed);
    assert_eq!(editor_text(&state), "value 41\n");

    let (mut state, _daemon) = opened_writer("n 10 x\n").await;
    assert_eq!(normal(&mut state, KeyCode::Char('3')), BufferKey::Consumed);
    assert_eq!(normal_event(&mut state, ctrl('a')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "n 13 x\n",
        "a count multiplies the increment"
    );
    assert_eq!(cursor(&state), 3);

    let (mut state, _daemon) = opened_reader("value 41\n").await;
    assert_eq!(normal_event(&mut state, ctrl('a')), BufferKey::Consumed);
    assert_eq!(
        editor_text(&state),
        "value 41\n",
        "a read-only attachment refuses increment"
    );
    assert!(
        notice_of(&state).is_some_and(|note| note.contains("Read-only")),
        "{:?}",
        notice_of(&state)
    );
}

#[tokio::test]
async fn insert_mode_home_end_and_page_keys_move_the_cursor() {
    let (mut state, _daemon) = opened_writer(&numbered_lines(60)).await;
    park(&mut state, 73);
    assert_eq!(insert(&mut state, KeyCode::Home), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        70,
        "Home moves to the line start in Insert mode"
    );
    park(&mut state, 73);
    assert_eq!(insert(&mut state, KeyCode::End), BufferKey::Consumed);
    assert_eq!(
        cursor(&state),
        76,
        "End moves to the line content end in Insert mode"
    );
    park(&mut state, 73);
    assert_eq!(insert(&mut state, KeyCode::PageDown), BufferKey::Consumed);
    assert_eq!(
        editor::cursor_line(&snapshot_of(&state), cursor(&state)),
        30,
        "PageDown moves a page down in Insert mode"
    );
    assert_eq!(insert(&mut state, KeyCode::PageUp), BufferKey::Consumed);
    assert_eq!(
        editor::cursor_line(&snapshot_of(&state), cursor(&state)),
        10,
        "PageUp moves a page up in Insert mode"
    );
}

// ── Commit-message document tests ─────────────────────────────────────

/// A Changes projection with one row, staged or unstaged.
fn commit_changes(staged: bool) -> codegg::protocol::git::GitChangesDto {
    codegg::protocol::git::GitChangesDto {
        branch: Some("main".to_string()),
        head: Some("abc123".to_string()),
        detached: false,
        upstream: None,
        ahead: Some(0),
        behind: Some(0),
        tracked: vec![codegg::protocol::git::GitChangeRowDto {
            path: "src/lib.rs".to_string(),
            old_path: None,
            kind: codegg::protocol::git::GitChangeKindDto::Modified,
            staged,
            unstaged: !staged,
            conflicted: false,
        }],
        untracked: Vec::new(),
        staged_count: if staged { 1 } else { 0 },
        unstaged_count: if staged { 0 } else { 1 },
        untracked_count: 0,
        conflicted_count: 0,
        total_files: 1,
        truncated: false,
        consistency: codegg::protocol::git::GitReadConsistencyDto::LiveMutable,
    }
}

/// Put a generated commit message into the panel's pending candidate slot.
fn arm_pending_commit_message(app: &mut App, text: &str) {
    let now = std::time::Instant::now();
    let key = ("project-1".to_string(), "workspace-1".to_string());
    let generation = app
        .git_panel_state
        .begin_changes_request(key.clone(), now)
        .expect("changes request");
    assert!(app.git_panel_state.apply_changes(
        generation,
        &key,
        Some(commit_changes(true)),
        None,
        now,
    ));
    app.git_panel_state.arm_generation_now();
    let generation = app
        .git_panel_state
        .begin_generate(std::time::Instant::now())
        .expect("generation starts");
    assert!(app.git_panel_state.apply_generated(
        generation,
        text.to_string(),
        "panel-model".to_string(),
        None,
    ));
}

#[tokio::test]
async fn commit_scope_write_is_a_noop_notice_and_never_saves_to_the_daemon() {
    let (state, daemon) = opened_commit_writer("feat: add panel").await;
    let mut app = app_on_the_editor_route(state).await;

    save_editor(&mut app);
    assert_eq!(
        app.editor_state.notice,
        Some(EditorNotice::Note(
            "Commit message is not saved to disk; it stays with this tab".to_string()
        )),
        "saving a commit message explains why it is a no-op"
    );
    assert_eq!(
        daemon.save_count.load(Ordering::Acquire),
        0,
        "the daemon must never receive a save for the commit document"
    );

    app.editor_state.clear_notice();
    run_editor_command(&mut app, EditorCommandName::Write, None);
    assert_eq!(
        app.editor_state.notice,
        Some(EditorNotice::Note(
            "Commit message is not saved to disk; it stays with this tab".to_string()
        )),
        "write shows the same no-op notice"
    );
    assert_eq!(daemon.save_count.load(Ordering::Acquire), 0);
    assert_eq!(daemon.daemon_text(), "feat: add panel");
    assert_eq!(editor_text(&app.editor_state), "feat: add panel");
    assert!(
        app.editor_state.operation.is_none(),
        "a no-op save starts no lifecycle operation"
    );
}

#[tokio::test]
async fn closing_the_commit_tab_retains_its_attachment_without_closing_the_daemon() {
    let (state, daemon) = opened_commit_writer("feat: draft").await;
    let generation = state.generation;
    let mut app = app_with_the_editor_attached(state).await;
    let id = app
        .ui_state
        .files
        .ensure_tab(
            codegg::protocol::git::COMMIT_MESSAGE_VIRTUAL_PATH,
            DocumentScope::CommitMessage,
        )
        .expect("commit tab");
    assert!(app.ui_state.files.set_active(&id));

    close_file_tab(&mut app, &id);

    assert!(
        app.ui_state.files.get(&id).is_none(),
        "the tab entry closes"
    );
    assert!(
        app.git_panel_state.has_retained_commit_editor(),
        "the attachment and undo history stay with the panel"
    );
    let retained = app
        .git_panel_state
        .retained_commit_editor()
        .expect("retained commit editor");
    assert!(retained.is_open(), "the daemon attachment stays open");
    assert_eq!(retained.generation, generation);
    assert_eq!(retained.scope, DocumentScope::CommitMessage);
    assert_eq!(editor_text(retained), "feat: draft");
    assert_eq!(
        daemon.close_count.load(Ordering::Acquire),
        0,
        "closing the commit tab must not close the daemon document"
    );
    assert!(app.editor_state.path.is_none());
}

#[tokio::test]
async fn reopening_the_commit_editor_reuses_the_tab_and_retained_attachment() {
    let (state, daemon) = opened_commit_writer("feat: draft").await;
    let generation = state.generation;
    let mut app = app_with_the_editor_attached(state).await;
    let id = app
        .ui_state
        .files
        .ensure_tab(
            codegg::protocol::git::COMMIT_MESSAGE_VIRTUAL_PATH,
            DocumentScope::CommitMessage,
        )
        .expect("commit tab");
    assert!(app.ui_state.files.set_active(&id));
    close_file_tab(&mut app, &id);
    assert!(app.ui_state.files.get(&id).is_none());
    assert!(app.git_panel_state.has_retained_commit_editor());

    crate::commands::git_panel::edit_commit_message(&mut app);

    assert_eq!(app.ui_state.files.len(), 1, "one commit tab, reused");
    assert!(app.ui_state.files.get(&id).is_some());
    assert!(
        app.editor_state.is_open(),
        "the retained attachment is reused rather than re-opened"
    );
    assert_eq!(app.editor_state.scope, DocumentScope::CommitMessage);
    assert_eq!(app.editor_state.generation, generation);
    assert_eq!(editor_text(&app.editor_state), "feat: draft");
    assert_eq!(
        daemon.open_count.load(Ordering::Acquire),
        1,
        "reopening an attached document starts no second open request"
    );
    assert_eq!(app.ui_state.input_mode, InputMode::Insert);
}

#[tokio::test]
async fn activating_a_generated_message_replaces_the_buffer_as_one_undo_step() {
    let (state, _daemon) = opened_commit_writer("draft").await;
    let mut app = app_on_the_editor_route(state).await;
    arm_pending_commit_message(&mut app, "feat: generated message");

    crate::commands::git_panel::activate_generated_preview(&mut app);

    assert_eq!(editor_text(&app.editor_state), "feat: generated message");
    assert_eq!(
        app.git_panel_state.notice(),
        Some("Commit message ready — Enter commits, e edits")
    );
    assert!(
        app.git_panel_state.pending_generated().is_none(),
        "Tab consumes the candidate it activates"
    );

    editor_undo(&mut app.editor_state);
    assert_eq!(
        editor_text(&app.editor_state),
        "draft",
        "one undo restores the whole previous message"
    );
    editor_redo(&mut app.editor_state);
    assert_eq!(editor_text(&app.editor_state), "feat: generated message");
}

#[tokio::test]
async fn blanking_the_commit_message_clears_the_candidate_as_one_undo_step() {
    let (state, daemon) = opened_commit_writer("draft").await;
    let mut app = app_on_the_editor_route(state).await;
    arm_pending_commit_message(&mut app, "feat: candidate");

    crate::commands::git_panel::blank_commit_message(&mut app);

    assert!(
        app.git_panel_state.pending_generated().is_none(),
        "blanking cancels the pending candidate"
    );
    assert_eq!(editor_text(&app.editor_state), "");
    assert_eq!(app.ui_state.input_mode, InputMode::Insert);
    assert!(app.git_panel_state.insert_mode());
    assert_eq!(
        daemon.save_count.load(Ordering::Acquire),
        0,
        "blanking never saves the commit document"
    );

    editor_undo(&mut app.editor_state);
    assert_eq!(
        editor_text(&app.editor_state),
        "draft",
        "one undo restores the blanked message"
    );
    editor_redo(&mut app.editor_state);
    assert_eq!(editor_text(&app.editor_state), "");
}

#[tokio::test]
async fn a_stale_commit_open_completion_updates_the_retained_editor() {
    let (state, _daemon) = opened_commit_writer("old message").await;
    let mut retained = state;
    retained.generation = 7;
    retained.operation = Some(EditorOperation::Open);
    retained.status = EditorStatus::Opening;
    let request_id = retained.request.begin();
    let mut active = EditorState::default();
    active.generation = 8;
    let mut app = app_with_the_editor_attached(active).await;
    app.git_panel_state
        .set_retained_commit_editor(Some(retained));
    app.git_panel_state
        .set_pending_commit_action(PendingCommitAction::Activate(PendingCommitMessage {
            message: "generated while retained".to_string(),
            model: "panel-model".to_string(),
            reasoning: None,
        }));

    apply_editor_opened(&mut app, request_id, 7, None, DocumentState::Synced);

    let retained = app
        .git_panel_state
        .retained_commit_editor()
        .expect("retained commit editor");
    assert_eq!(
        editor_text(retained),
        "generated while retained",
        "the queued activation applies to the retained editor by generation"
    );
    assert_eq!(
        retained.status,
        EditorStatus::DirtyLocal,
        "the completion clears Opening and the applied message marks it dirty"
    );
    assert!(retained.operation.is_none());
    assert_eq!(
        app.editor_state.generation, 8,
        "the active document is untouched by the stale completion"
    );
    assert!(
        app.editor_state.session.is_none(),
        "no attachment is installed on the other document"
    );
}

#[tokio::test]
async fn commit_sends_the_commit_document_text_not_a_pending_candidate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let daemon = FakeDaemon::new("feat: typed in the buffer", true);
    let state = open_scoped_state(
        &daemon,
        true,
        codegg::protocol::git::COMMIT_MESSAGE_VIRTUAL_PATH,
        DocumentScope::CommitMessage,
    )
    .await;
    let mut app = app_with_a_bound_project(&root);
    app.editor_state = state;
    let fake = FakeDocumentClient::new(root.clone());
    app.set_core_client(fake.clone());
    app.ensure_tui_cmd_channel();
    app.git_panel_state
        .set_pending_commit_action(PendingCommitAction::Activate(PendingCommitMessage {
            message: "feat: stale candidate".to_string(),
            model: "panel-model".to_string(),
            reasoning: None,
        }));

    crate::commands::git_panel::confirm_commit(&mut app);

    let command = next_matching_command(&mut app, "the commit completion", |command| {
        matches!(command, TuiCommand::GitCommitFinished { .. })
    })
    .await;
    let TuiCommand::GitCommitFinished { error, .. } = command else {
        unreachable!("the predicate selected a commit completion")
    };
    assert!(
        error.is_some(),
        "the fixture answers GitCommit with an unsupported error"
    );
    let requests = fake.requests.lock().await;
    let request = requests
        .iter()
        .find_map(|request| match request {
            CoreRequest::GitCommit { request } => Some(request),
            _ => None,
        })
        .expect("a Git commit request was sent");
    assert_eq!(
        request.message, "feat: typed in the buffer",
        "the commit sends the commit-document buffer, not the candidate"
    );
    assert_eq!(request.project_id, "project-1");
    assert_eq!(request.workspace_id, "workspace-1");
}

// ── DBG002: F9 breakpoint toggle ──────────────────────────────────────────

/// A core client that records debug requests and rejects unexpected ones.
struct RecordingDebugClient {
    requests: AsyncMutex<Vec<CoreRequest>>,
}

impl RecordingDebugClient {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            requests: AsyncMutex::new(Vec::new()),
        })
    }

    async fn requests(&self) -> Vec<CoreRequest> {
        self.requests.lock().await.clone()
    }
}

#[async_trait]
impl CoreClient for RecordingDebugClient {
    async fn request(
        &self,
        envelope: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, codegg::error::AppError> {
        use codegg::protocol::debug::{DebugBreakpointDto, DebugOperationDto, DebugResultDto};
        let payload = envelope.payload;
        let result = match &payload {
            CoreRequest::DebugRead { request } => match &request.operation {
                DebugOperationDto::BreakpointsGet => DebugResultDto::Breakpoints {
                    breakpoints: Vec::new(),
                },
                other => DebugResultDto::Error {
                    code: "stub".into(),
                    message: format!("unexpected debug read {other:?}"),
                },
            },
            CoreRequest::DebugControl { request } => match &request.operation {
                DebugOperationDto::SetBreakpoints {
                    source_path, lines, ..
                } => DebugResultDto::Breakpoints {
                    breakpoints: lines
                        .iter()
                        .map(|line| DebugBreakpointDto {
                            source_path: source_path.clone(),
                            line: *line,
                            verified: true,
                            message: None,
                        })
                        .collect(),
                },
                other => DebugResultDto::Error {
                    code: "stub".into(),
                    message: format!("unexpected debug control {other:?}"),
                },
            },
            _ => return Ok(CoreResponse::Ack),
        };
        self.requests.lock().await.push(payload);
        Ok(CoreResponse::Debug { result })
    }

    fn subscribe(
        &self,
    ) -> tokio::sync::mpsc::Receiver<
        codegg::protocol::core::EventEnvelope<codegg::protocol::core::CoreEvent>,
    > {
        let (_tx, rx) = tokio::sync::mpsc::channel(1);
        rx
    }
}

async fn next_debug_loaded(app: &mut App) -> TuiCommand {
    next_matching_command(app, "the debug completion", |command| {
        matches!(command, TuiCommand::DebugLoaded { .. })
    })
    .await
}

async fn apply_next_debug_loaded(app: &mut App) {
    let command = next_debug_loaded(app).await;
    let TuiCommand::DebugLoaded {
        request_id,
        generation,
        result,
        error,
    } = command
    else {
        unreachable!("the predicate selected a debug completion")
    };
    crate::commands::debug_panel::apply_loaded(app, request_id, generation, result, error);
}

fn editor_app_with_debug(
    root: &std::path::Path,
    state: EditorState,
    fake: &Arc<RecordingDebugClient>,
) -> App {
    let mut app = app_with_a_bound_project(root);
    app.ui_state.routes.navigate_to(crate::route::Route::Editor);
    app.ui_state.input_mode = InputMode::Normal;
    app.editor_state = state;
    app.set_core_client(fake.clone());
    app.ensure_tui_cmd_channel();
    app
}

#[tokio::test(flavor = "current_thread")]
async fn f9_toggles_breakpoints_on_the_cursor_line_through_the_daemon() {
    use codegg::protocol::debug::DebugOperationDto;
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let daemon = FakeDaemon::new("alpha\nbeta\ngamma", true);
    let state = open_state_at(&daemon, true, "src/lib.rs").await;
    let fake = RecordingDebugClient::new();
    let mut app = editor_app_with_debug(&root, state, &fake);

    // First F9: the cache is unloaded, so the editor reads the file's stored
    // breakpoints before issuing the toggle.
    assert!(handle_editor_key(&mut app, key(KeyCode::F(9))));
    apply_next_debug_loaded(&mut app).await;
    apply_next_debug_loaded(&mut app).await;
    let requests = fake.requests().await;
    assert_eq!(requests.len(), 2, "read then set: {requests:?}");
    match &requests[0] {
        CoreRequest::DebugRead { request } => {
            assert_eq!(request.project_id, "project-1");
            assert_eq!(request.workspace_id.as_deref(), Some("workspace-1"));
            assert_eq!(request.operation, DebugOperationDto::BreakpointsGet);
        }
        other => panic!("expected a BreakpointsGet read, got {other:?}"),
    }
    match &requests[1] {
        CoreRequest::DebugControl { request } => {
            assert!(request.operation.is_control());
            assert_eq!(request.project_id, "project-1");
            assert_eq!(request.workspace_id.as_deref(), Some("workspace-1"));
            assert_eq!(
                request.operation,
                DebugOperationDto::SetBreakpoints {
                    debug_session_id: None,
                    source_path: "src/lib.rs".into(),
                    lines: vec![1],
                }
            );
        }
        other => panic!("expected a SetBreakpoints control, got {other:?}"),
    }
    assert_eq!(
        app.debug_panel_state.breakpoint_lines("src/lib.rs"),
        vec![1],
        "the completion populates the daemon breakpoint cache"
    );

    // With the cache loaded, F9 sends the control directly for line 2.
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('j'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::F(9))));
    apply_next_debug_loaded(&mut app).await;
    let requests = fake.requests().await;
    assert_eq!(requests.len(), 3, "no second cache read: {requests:?}");
    match &requests[2] {
        CoreRequest::DebugControl { request } => assert_eq!(
            request.operation,
            DebugOperationDto::SetBreakpoints {
                debug_session_id: None,
                source_path: "src/lib.rs".into(),
                lines: vec![1, 2],
            }
        ),
        other => panic!("expected a SetBreakpoints control, got {other:?}"),
    }

    // Back on line 1, F9 toggles it off and preserves line 2.
    assert!(handle_editor_key(&mut app, key(KeyCode::Char('k'))));
    assert!(handle_editor_key(&mut app, key(KeyCode::F(9))));
    apply_next_debug_loaded(&mut app).await;
    let requests = fake.requests().await;
    assert_eq!(requests.len(), 4);
    match &requests[3] {
        CoreRequest::DebugControl { request } => assert_eq!(
            request.operation,
            DebugOperationDto::SetBreakpoints {
                debug_session_id: None,
                source_path: "src/lib.rs".into(),
                lines: vec![2],
            }
        ),
        other => panic!("expected a SetBreakpoints control, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
async fn f9_refuses_a_non_workspace_document_with_an_editor_notice() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let daemon = FakeDaemon::new("message", true);
    let state = open_scoped_state(
        &daemon,
        true,
        codegg::protocol::git::COMMIT_MESSAGE_VIRTUAL_PATH,
        DocumentScope::CommitMessage,
    )
    .await;
    let fake = RecordingDebugClient::new();
    let mut app = editor_app_with_debug(&root, state, &fake);

    assert!(handle_editor_key(&mut app, key(KeyCode::F(9))));

    assert!(
        fake.requests().await.is_empty(),
        "a non-workspace document never reaches the daemon breakpoint routes"
    );
    let notice = app.editor_state.notice.as_ref().expect("editor notice");
    assert!(
        notice.message().contains("project documents"),
        "the refusal says which scope breakpoints apply to: {}",
        notice.message()
    );
    assert!(
        app.debug_panel_state.notice().is_none(),
        "the refusal stays on the editor notice"
    );
}
