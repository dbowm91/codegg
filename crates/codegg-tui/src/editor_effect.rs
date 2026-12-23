//! The TUI editor's pending-effect mechanism.
//! See `architecture/tui.md` for its authority and consumption contract.
//!
//! The two halves of a leaf live at different authority levels: the prefix
//! resolver holds `&mut EditorState` and decides *what* was asked for, and
//! only the App layer holds a core client, a task registry and toasts, so it
//! owns *how* the request runs. The resolver parks the effect on
//! [`EditorState::pending_effect`] and `handle_editor_key` drains it on the
//! very next statement.

use codegg_protocol::lsp::LspReadOperation;

use crate::document_session::TuiDocumentPresentation;
use crate::editor::{self, EditorCommandName, EditorEdit};
use crate::editor_lsp::EditorDiagnosticStep;

/// One verb whose payload is a block of text — the clipboard's, or a
/// register's.
///
/// The clipboard is not editor state, so a clipboard-backed paste is reported
/// to the App layer and performed there, in the same division of labour as
/// `yank_editor_range`: the buffer resolves the *target*, the App layer owns
/// the *bytes*.
///
/// The **source** is split from the verb without a fourth variant.
/// These three describe *where the text lands* — after, before, or in place of
/// the target — and that is all they ever described. Whether the bytes come
/// from the system clipboard (`space p`) or from a register (`p`, or `"ap`) is
/// the App layer's other axis, so a register paste is the same builder with
/// different text rather than a fourth destination. A register is not a place
/// in the document, and adding one here would have made this enum answer two
/// questions.
///
/// Public rather than `pub(crate)` because [`EditorPendingEffect`] is public —
/// it is named by the public `PrefixAction::Effect` arm — and a `pub` type
/// may not hold a `pub(crate)` one without a `private_interfaces` warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardVerb {
    /// `p` — paste after the selection, or after the character under the
    /// cursor.
    PasteAfter,
    /// `P` — paste before the selection, or before the character under the
    /// cursor.
    PasteBefore,
    /// `R` — replace the selection, or the character under the cursor, with
    /// the clipboard's contents.
    Replace,
}

impl ClipboardVerb {
    /// Build this verb's edit against `snapshot` with the clipboard's `text`.
    pub fn build(
        self,
        snapshot: &codegg_document::DocumentSnapshot,
        presentation: &TuiDocumentPresentation,
        text: &str,
    ) -> Option<EditorEdit> {
        match self {
            Self::PasteAfter => editor::paste_after(snapshot, presentation, text),
            Self::PasteBefore => editor::paste_before(snapshot, presentation, text),
            Self::Replace => editor::replace_with_text(snapshot, presentation, text),
        }
    }
}

/// What one completed prefix gesture asks the App layer to do.
///
/// Split out from [`PrefixAction`](crate::editor::PrefixAction) because
/// the two halves of a leaf live at different authority levels. The prefix
/// resolver holds `&mut EditorState` and can decide *what* was asked for; only
/// the App layer holds a core client, a task registry and toasts, so it owns
/// *how* the request runs. The leaf names the effect and the App drains it.
///
/// The type is **editor-level**, not LSP-level. the version could only say
/// "ask a language server", which is why a file picker and a clipboard verb
/// had nowhere to live: they are not LSP facts, and `EditorLspState` is
/// reset wholesale on a scope change, which is the wrong fate for an effect
/// that is not about the language server at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorPendingEffect {
    /// Issue one read. Workspace symbols are resolved by the App from the
    /// token under the cursor, exactly as F7 does — a read with no query is
    /// not a request the daemon can answer.
    Read(LspReadOperation),
    /// Refresh and open the active-file diagnostics panel.
    OpenDiagnostics,
    /// Refresh and open the bounded project-wide diagnostics panel.
    OpenWorkspaceDiagnostics,
    /// Step to the next or previous diagnostic and move the cursor there.
    ///
    /// Not an `LspReadOperation`: nothing is asked of a language server. The
    /// answer is already in hand, in `EditorLspState::diagnostics`. It lives
    /// in this enum because it shares the leaf's plumbing — a prefix gesture
    /// naming an effect the App layer must perform.
    DiagnosticStep(EditorDiagnosticStep),
    /// Run one clipboard verb against the system clipboard.
    ///
    /// The `space` family, and only that family: `space p`/`P`/`R` mean the
    /// clipboard whatever `"` selected. The bare `p`/`P`/`R` chords read a
    /// register instead, which is why they are a `BufferKey` rather than an
    /// effect — see `ClipboardVerb`'s own doc.
    Clipboard(ClipboardVerb),
    /// Yank **only** the primary selection to the system clipboard.
    YankPrimary,
    /// Open the workspace file picker.
    OpenFilePicker,
    /// Open the editor's `:` command palette.
    OpenCommandPalette,
    /// Toggle a daemon-stored breakpoint on the cursor line.
    ///
    /// The key names the line; the App layer owns the cached daemon
    /// breakpoint projection and the request fence, so the buffer cannot
    /// invent or drop a breakpoint on its own.
    ToggleBreakpoint,
    /// Open the **jumplist picker** — the editor's own history of visited
    /// positions, newest first.
    ///
    /// Not a read: the list is on the presentation already
    /// ([`Jumplist`](crate::document_session::Jumplist)) and nothing is
    /// asked of the daemon. A new variant rather than a reuse of
    /// [`OpenFilePicker`](Self::OpenFilePicker) or the LSP picker: the file
    /// browser lists the workspace and the LSP panel lists a server's answer,
    /// and neither can carry this editor's own byte offsets.
    OpenJumplist,
    /// Open the **rename prompt** — the `:` line, pre-filled with the rename
    /// command, waiting for the new name.
    ///
    /// Not a read: the read follows the prompt, and the prompt needs a name
    /// the reader has not typed yet. The leaf names the *step*, and the
    /// request is issued when the `:` line is submitted.
    RenamePrompt,
    /// A Helix leaf this build deliberately leaves unbound, with the reason a
    /// user needs.
    ///
    /// Present so the key says *why* rather than doing nothing. An unbound
    /// letter is the failure mode: the user cannot tell a missing
    /// feature from a key that never arrived. The message says which, and the
    /// reason is the same text the docs carry.
    Unavailable(&'static str),
    RunCommand(EditorCommandName),
}
