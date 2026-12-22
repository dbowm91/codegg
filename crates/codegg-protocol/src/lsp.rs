//! Protocol DTOs for LSP mutation application and the read surface.
//!
//! The mutation half (`LspPreviewApply*`) is the ADR-0008 write path and is
//! unchanged. The read half below is ADR-0012: a bounded, authorized way for
//! a daemon-connected client to ask semantic questions about a project's
//! files, and to receive diagnostics that a project-scoped subscriber can
//! resynchronize from.
//!
//! Two rules shape these types:
//!
//! - A read is **warm-only**. [`LspReadStatus::NotReady`] is a first-class
//!   outcome, deliberately distinct from both an error and an empty success.
//!   A client that cannot tell "nothing to report" from "no server yet" will
//!   show a warming workspace as clean code.
//! - Diagnostics are a **replace-set**, never a delta. Every payload carries
//!   the complete current set for one file plus a monotonic `sequence` and a
//!   content `digest`, so a client that missed envelopes can detect the gap
//!   and re-pull rather than trusting a partial view.
//!
//! Three facts are kept apart rather than collapsed, because each one needs a
//! different response from a client: [`LspReadStatus::NotReady`] (no server —
//! start one), [`LspReadStatus::Ambiguous`] (several — name one), and
//! [`LspReadStatus::Unsupported`] (a live server that does not do this — none
//! of the above will help).

use serde::{Deserialize, Serialize};

/// Maximum bytes accepted for a free-text symbol query.
pub const MAX_LSP_SYMBOL_QUERY_BYTES: usize = 200;
/// Maximum characters returned for a hover payload.
pub const MAX_LSP_HOVER_CHARS: usize = 2000;
/// Maximum locations returned by definition or references.
pub const MAX_LSP_LOCATIONS: usize = 100;
/// Maximum symbols returned by a document or workspace symbol read.
pub const MAX_LSP_SYMBOLS: usize = 300;
/// Maximum semantic tokens returned for one file.
pub const MAX_LSP_SEMANTIC_TOKENS: usize = 1000;
/// Maximum diagnostic entries returned or published for one file.
pub const MAX_LSP_DIAGNOSTICS_PER_FILE: usize = 100;
/// Maximum document highlights returned for one position.
pub const MAX_LSP_HIGHLIGHTS: usize = 200;
pub const MAX_LSP_SELECTION_RANGE_DEPTH: usize = 32;
pub const MAX_LSP_SELECTION_RANGE_RESPONSE_BYTES: usize = 64 * 1024;
pub const MAX_LSP_STATUS_SERVERS: usize = 32;
/// Maximum signatures returned by a signature-help read.
pub const MAX_LSP_SIGNATURES: usize = 50;
/// Maximum characters of a signature label or its documentation.
pub const MAX_LSP_SIGNATURE_CHARS: usize = 2000;
/// Maximum characters of a format-preview diff.
pub const MAX_LSP_FORMAT_DIFF_CHARS: usize = 64 * 1024;
/// Maximum files reported by a rename preview.
pub const MAX_LSP_RENAME_FILES: usize = 100;
/// Maximum edits reported across a rename preview.
pub const MAX_LSP_RENAME_EDITS: usize = 1000;
/// Maximum warnings carried by a rename preview.
pub const MAX_LSP_PREVIEW_WARNINGS: usize = 16;
/// Maximum bytes of a proposed rename target.
pub const MAX_LSP_NEW_NAME_BYTES: usize = 200;

/// One already-normalized text patch in a reviewed LSP preview.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LspPreviewPatchDto {
    pub path: String,
    pub patch: String,
    pub original_hash: String,
}

/// Explicitly authorized request to apply one reviewed LSP preview.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LspPreviewApplyRequestDto {
    pub preview_id: String,
    pub preview_revision: u64,
    pub preview_digest: String,
    pub kind: String,
    pub title: String,
    pub provenance: String,
    pub workspace_id: String,
    pub session_id: String,
    #[serde(default)]
    pub turn_id: Option<String>,
    pub patches: Vec<LspPreviewPatchDto>,
}

/// Read one minted candidate by its project and workspace (ADR-0089).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LspPreviewReadDto {
    pub preview_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub session_id: String,
}

/// Result of a controlled LSP preview application.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LspPreviewApplyResultDto {
    pub preview_id: String,
    pub preview_revision: u64,
    pub preview_digest: String,
    pub kind: String,
    pub title: String,
    pub written_files: Vec<String>,
    pub checkpoint_id: String,
    #[serde(default)]
    pub synchronization_errors: Vec<String>,
}

/// Maximum patches in one reviewable candidate — the apply path's own bound.
pub const MAX_LSP_PREVIEW_CANDIDATE_PATCHES: usize = 100;

/// Maximum bytes in one patch of a reviewable candidate, as the apply path bounds it.
pub const MAX_LSP_PREVIEW_CANDIDATE_PATCH_BYTES: usize = 50_000;

/// Maximum total patch bytes in one reviewable candidate.
///
/// A read result travels over the wire, so the candidate it carries is
/// bounded. A preview whose patches exceed this is still a preview; it is
/// simply not a candidate.
pub const MAX_LSP_PREVIEW_CANDIDATE_BYTES: usize = 1024 * 1024;

/// Maximum bytes in one of the candidate's identifying strings.
///
/// Mirrors the apply path's own metadata bound, so a candidate that passes
/// validation is one the daemon will not refuse for its shape alone.
pub const MAX_LSP_PREVIEW_CANDIDATE_STRING_BYTES: usize = 4_096;

/// The preview kinds the apply path accepts.
///
/// These are the kinds ADR-0008's apply path can check and apply. A candidate
/// of any other kind is refused rather than passed through.
pub const LSP_PREVIEW_KINDS: [&str; 3] = ["rename", "code_action", "formatting"];

/// Maximum total patch bytes across every candidate in one read result.
///
/// One read result may carry several candidates — a code-action read carries
/// one per action — so the per-candidate bound is not enough on its own. The
/// daemon stops minting when this is reached and says so, rather than
/// silently offering fewer.
pub const MAX_LSP_READ_CANDIDATE_BYTES: usize = 2 * 1024 * 1024;

/// Maximum code actions returned for one code-action read.
///
/// The server's own list is bounded by what it chose to send; this is the
/// ceiling on what the daemon carries, and a list that reached it says so.
pub const MAX_LSP_CODE_ACTIONS: usize = 50;

/// Why a reviewable candidate was refused.
///
/// Every variant names the bound it broke, because the reader of a refusal
/// needs to know what to change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspPreviewCandidateInvalid {
    /// The candidate has no identity.
    MissingIdentity,
    /// The candidate's revision is zero, which the apply path rejects.
    InvalidRevision,
    /// The candidate's digest is not a SHA-256 hex digest.
    InvalidDigest,
    /// The candidate's kind is not one the apply path accepts.
    UnsupportedKind(String),
    /// The candidate carries no patches.
    NoPatches,
    /// The candidate carries more patches than the apply path accepts.
    TooManyPatches(usize),
    /// One patch is malformed.
    MalformedPatch(String),
    /// One of the candidate's identifying strings is too long.
    OversizedMetadata(String),
    /// The candidate's patches exceed the total byte bound.
    TooLarge(usize),
}

impl LspPreviewCandidateInvalid {
    /// Why the candidate was refused, in one line.
    ///
    /// The reader of a refusal needs to know what to change, so every variant
    /// names the bound it broke rather than saying "invalid".
    pub fn message(&self) -> String {
        match self {
            LspPreviewCandidateInvalid::MissingIdentity => {
                "the candidate has no preview id".to_string()
            }
            LspPreviewCandidateInvalid::InvalidRevision => {
                "the candidate's revision is zero, which the apply path rejects".to_string()
            }
            LspPreviewCandidateInvalid::InvalidDigest => {
                "the candidate's digest is not a SHA-256 digest".to_string()
            }
            LspPreviewCandidateInvalid::UnsupportedKind(kind) => {
                format!("the apply path does not implement the \"{kind}\" preview kind")
            }
            LspPreviewCandidateInvalid::NoPatches => "the candidate carries no patches".to_string(),
            LspPreviewCandidateInvalid::TooManyPatches(count) => {
                format!("the candidate carries {count} patches, more than the apply path accepts")
            }
            LspPreviewCandidateInvalid::MalformedPatch(detail) => {
                format!("a patch is malformed: {detail}")
            }
            LspPreviewCandidateInvalid::OversizedMetadata(detail) => {
                format!("the candidate's metadata is too long: {detail}")
            }
            LspPreviewCandidateInvalid::TooLarge(bytes) => {
                format!("the candidate's patches total {bytes} bytes, more than the limit")
            }
        }
    }
}

/// One reviewable candidate, ready for the apply path.
///
/// This is the **bridge** between a preview and an apply. A preview says what
/// *would* change; a candidate carries the material the apply needs — the
/// patches, the base each patch was computed against, and the identity the
/// apply path binds its request to.
///
/// The daemon mints it, because the daemon owns the language server. It
/// travels in the read result, and **nothing is registered**: the apply path
/// verifies a digest recomputed over the request's *own* patches rather than
/// resolving an id in a registry, so a candidate that has been altered in
/// transit fails the check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspPreviewCandidateDto {
    /// The candidate's identity. Opaque to the client.
    pub preview_id: String,
    /// The candidate's revision. Must be non-zero.
    pub preview_revision: u64,
    /// The digest binding the request to this exact candidate.
    pub preview_digest: String,
    /// One of [`LSP_PREVIEW_KINDS`].
    pub kind: String,
    /// Human-readable title.
    pub title: String,
    /// Where the candidate came from.
    pub provenance: String,
    /// The patches, in the order the apply path will apply them.
    pub patches: Vec<LspPreviewPatchDto>,
}

impl LspPreviewCandidateDto {
    /// Whether this candidate can be handed to the apply path.
    ///
    /// The bounds are the apply path's own, so a candidate that passes here
    /// is one the daemon can at least *shape* into a request. The daemon still
    /// decides whether the change may be applied.
    pub fn validate(&self) -> Result<(), LspPreviewCandidateInvalid> {
        if self.preview_id.trim().is_empty() {
            return Err(LspPreviewCandidateInvalid::MissingIdentity);
        }
        if self.preview_revision == 0 {
            return Err(LspPreviewCandidateInvalid::InvalidRevision);
        }
        if self.preview_digest.len() != 64 {
            return Err(LspPreviewCandidateInvalid::InvalidDigest);
        }
        if !LSP_PREVIEW_KINDS.contains(&self.kind.as_str()) {
            return Err(LspPreviewCandidateInvalid::UnsupportedKind(
                self.kind.clone(),
            ));
        }
        for (label, value) in [
            ("the preview id", &self.preview_id),
            ("the title", &self.title),
            ("the provenance", &self.provenance),
        ] {
            if value.len() > MAX_LSP_PREVIEW_CANDIDATE_STRING_BYTES {
                return Err(LspPreviewCandidateInvalid::OversizedMetadata(format!(
                    "{label} is longer than the {MAX_LSP_PREVIEW_CANDIDATE_STRING_BYTES}-byte limit"
                )));
            }
        }
        if self.patches.is_empty() {
            return Err(LspPreviewCandidateInvalid::NoPatches);
        }
        if self.patches.len() > MAX_LSP_PREVIEW_CANDIDATE_PATCHES {
            return Err(LspPreviewCandidateInvalid::TooManyPatches(
                self.patches.len(),
            ));
        }
        let mut total = 0usize;
        for patch in &self.patches {
            if patch.path.trim().is_empty() {
                return Err(LspPreviewCandidateInvalid::MalformedPatch(
                    "a patch has no path".to_string(),
                ));
            }
            if patch.path.len() > MAX_LSP_PREVIEW_CANDIDATE_STRING_BYTES {
                return Err(LspPreviewCandidateInvalid::OversizedMetadata(format!(
                    "{}: the path is longer than the {MAX_LSP_PREVIEW_CANDIDATE_STRING_BYTES}-byte limit",
                    patch.path
                )));
            }
            if patch.patch.len() > MAX_LSP_PREVIEW_CANDIDATE_PATCH_BYTES {
                return Err(LspPreviewCandidateInvalid::MalformedPatch(format!(
                    "{}: the patch is longer than the {}-byte limit",
                    patch.path, MAX_LSP_PREVIEW_CANDIDATE_PATCH_BYTES
                )));
            }
            if patch.original_hash.len() != 64 {
                return Err(LspPreviewCandidateInvalid::MalformedPatch(format!(
                    "{}: the base hash is not a SHA-256 digest",
                    patch.path
                )));
            }
            total += patch.patch.len();
        }
        if total > MAX_LSP_PREVIEW_CANDIDATE_BYTES {
            return Err(LspPreviewCandidateInvalid::TooLarge(total));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Read surface
// ---------------------------------------------------------------------------

/// The read operations ADR-0012 exposes.
///
/// Navigation operations are point reads and remain warm-only through the
/// daemon. Type-definition navigation has its own capability check and wire
/// method rather than reusing definition support.
///
/// The **raw** `CodeAction` is absent for a stronger reason — its answers are
/// edits, and this family is read-only by construction (see
/// [`LspReadPayloadDto`]). The *preview* of a code action is not absent: a
/// preview's payload is a diff, exactly as the format and rename previews'
/// are, so [`Self::CodeActionPreview`] answers with what each action *would*
/// change and never writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspReadOperation {
    Hover,
    Definition,
    TypeDefinition,
    Declaration,
    Implementation,
    References,
    DocumentHighlight,
    SelectionRange,
    DocumentSymbols,
    WorkspaceSymbols,
    SemanticTokens,
    SignatureHelp,
    /// Preview of `textDocument/formatting`. A **preview**: it returns a diff
    /// and never writes. Applying a format needs an accepted ADR for LSP write
    /// authorization, which does not exist.
    FormatPreview,
    /// Preview of `textDocument/rename`. A **preview** for the same reason, and
    /// it needs a `new_name` to ask about at all.
    RenamePreview,
    /// Preview of `textDocument/codeAction`. A **preview** for the same reason.
    ///
    /// A code action is about a position, so this is a point operation. It
    /// answers with the actions the server would offer there, each carrying
    /// the diff of its own edit — and never the edit itself as a write.
    CodeActionPreview,
}

impl LspReadOperation {
    /// Whether this operation is anchored to a position in a file.
    ///
    /// Point operations carry `path` plus `line`/`column`. File-scoped
    /// operations carry `path` and no position; workspace symbols carry
    /// `query` and no path. Keeping the three shapes distinct is what stops a
    /// malformed request from being silently reinterpreted.
    pub fn is_point(&self) -> bool {
        matches!(
            self,
            Self::Hover
                | Self::Definition
                | Self::TypeDefinition
                | Self::Declaration
                | Self::Implementation
                | Self::References
                | Self::DocumentHighlight
                | Self::SelectionRange
                | Self::SignatureHelp
                | Self::RenamePreview
                | Self::CodeActionPreview
        )
    }

    /// Whether this operation names a file but no position within it.
    ///
    /// Split out from [`Self::is_point`] rather than left as an exception to
    /// it. Document symbols and semantic tokens are file-scoped, and a format
    /// preview is the whole document — none of them takes a cursor position,
    /// so requiring one would have made the request incoherent.
    pub fn is_file_scoped(&self) -> bool {
        matches!(
            self,
            Self::DocumentSymbols | Self::SemanticTokens | Self::FormatPreview
        )
    }

    /// Whether this operation is answered by a query rather than a target.
    pub fn is_workspace(&self) -> bool {
        matches!(self, Self::WorkspaceSymbols)
    }

    /// The LSP server capability key this operation depends on.
    ///
    /// Carried so an [`LspReadStatus::Unsupported`] result can name what the
    /// server lacks instead of saying only "unsupported". These are the real
    /// `ServerCapabilities` field names, not a protocol-invented taxonomy:
    /// a client that wants to explain the gap to a user can point at the
    /// server's own documentation for the same key.
    pub fn capability(&self) -> &'static str {
        match self {
            Self::Hover => "hoverProvider",
            Self::Definition => "definitionProvider",
            Self::TypeDefinition => "typeDefinitionProvider",
            Self::Declaration => "declarationProvider",
            Self::Implementation => "implementationProvider",
            Self::References => "referencesProvider",
            Self::DocumentHighlight => "documentHighlightProvider",
            Self::SelectionRange => "selectionRangeProvider",
            Self::DocumentSymbols => "documentSymbolProvider",
            Self::WorkspaceSymbols => "workspaceSymbolProvider",
            Self::SemanticTokens => "semanticTokensProvider",
            Self::SignatureHelp => "signatureHelpProvider",
            Self::FormatPreview => "documentFormattingProvider",
            Self::RenamePreview => "renameProvider",
            Self::CodeActionPreview => "codeActionProvider",
        }
    }
}

/// Why a read could not be answered.
///
/// `NotReady` is not an error. ADR-0012 requires that a read against a
/// cold server report this rather than launch a server, and requires it to be
/// distinguishable from an empty result.
///
/// `Ambiguous` exists because "no server" and "several servers" are different
/// facts. Reporting the second as the first makes a perfectly healthy
/// polyglot workspace indistinguishable from a cold one — and the client has
/// no way to tell the user which is wrong. It is **not** a readiness state and
/// must not be treated as one: retrying will not make the ambiguity go away.
///
/// `Unsupported` exists because a warm server that lacks a capability has
/// still answered. It is the same distinction the completion family draws with
/// `LspCompletionStatus::Unsupported`, and it is deliberately not folded into
/// `NotReady`: "start a server" cannot fix a server that never advertised this
/// in the first place, so a client that retried would retry forever.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspReadStatus {
    Ready,
    NotReady,
    /// More than one warm client is rooted at the session's workspace and
    /// neither an explicit `server_id` nor the target's extension selected
    /// one. The payload names the candidates.
    Ambiguous,
    /// The resolved warm client does not advertise
    /// [`LspReadOperation::capability`]. The payload names it.
    Unsupported,
}

/// A rejected read request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspReadInvalid {
    /// The operation's fields do not match its shape (a query on a point
    /// operation, or a position on workspace symbols).
    IncoherentFields,
    /// The path was empty, absolute, or escaped the workspace.
    InvalidPath,
    /// The symbol query exceeded [`MAX_LSP_SYMBOL_QUERY_BYTES`].
    QueryTooLong,
    /// The document attachment locator was empty. Carried here so the
    /// completion read shares the read family's rejection taxonomy rather
    /// than inventing a parallel one.
    InvalidAttachment,
    /// A rename preview arrived without the `new_name` it is defined by.
    MissingNewName,
    /// The proposed rename exceeded [`MAX_LSP_NEW_NAME_BYTES`].
    NewNameTooLong,
    /// The request named no locator at all (ADR-0088).
    InvalidLocator,
}

/// A zero-based line range for a semantic-token viewport. `end_line` is
/// exclusive, matching the LSP `Range` end position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspSemanticTokenRangeDto {
    pub start_line: u32,
    pub end_line: u32,
}

/// Authorized request for one bounded LSP read. The locators carry no
/// authority of their own (ADR-0088): a read is a project fact, named by
/// `project_id` and `workspace_id`, or by a session for a turn-scoped caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspReadRequestDto {
    pub operation: LspReadOperation,
    #[serde(default)]
    pub session_id: String,
    /// Direct project locator: the read is authorized against it, with no session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Exact workspace locator, preferred over the project's catalogue fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Workspace-relative path. Required for point operations.
    pub path: String,
    /// Zero-based line, required for point operations that take a position.
    #[serde(default)]
    pub line: Option<u32>,
    /// Zero-based column, required for point operations that take a position.
    #[serde(default)]
    pub column: Option<u32>,
    /// Free-text query, required for and only for workspace symbols.
    #[serde(default)]
    pub query: Option<String>,
    /// Optional server id to select among the warm clients rooted at this
    /// read's workspace. Absent means "let the daemon resolve it", which
    /// answers [`LspReadStatus::Ambiguous`] rather than guessing. It grants
    /// nothing: it only picks *which* already-warm server answers.
    #[serde(default)]
    pub server_id: Option<String>,
    /// The proposed identifier, required for and only for
    /// [`LspReadOperation::RenamePreview`].
    ///
    /// A rename preview has nothing to ask about without one: the whole point
    /// is to show what this *specific* new name would touch. The request stays
    /// read-only — the name is only ever sent to the server in a
    /// `textDocument/rename` whose result is rendered, never applied.
    #[serde(default)]
    pub new_name: Option<String>,
    /// Optional zero-based, end-exclusive viewport range for semantic tokens.
    /// Missing means the legacy full-document semantic-token read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<LspSemanticTokenRangeDto>,
}

impl LspReadRequestDto {
    /// Whether a direct locator is present; an empty string is absent and
    /// names no scope.
    pub fn direct_locator(&self) -> Option<(&str, Option<&str>)> {
        let project = self.project_id.as_deref().filter(|id| !id.is_empty())?;
        let workspace = self.workspace_id.as_deref().filter(|id| !id.is_empty());
        Some((project, workspace))
    }

    /// Whether this request is coherent for its operation.
    ///
    /// Validation happens before any service call so a malformed request
    /// can never reach a language server.
    pub fn validate(&self) -> Result<(), LspReadInvalid> {
        if self.session_id.is_empty() && self.direct_locator().is_none() {
            return Err(LspReadInvalid::InvalidLocator);
        }
        if self.operation.is_workspace() {
            if self.line.is_some()
                || self.column.is_some()
                || !self.path.is_empty()
                || self.range.is_some()
            {
                return Err(LspReadInvalid::IncoherentFields);
            }
            if self.new_name.is_some() {
                return Err(LspReadInvalid::IncoherentFields);
            }
            let query = self.query.as_deref().unwrap_or_default();
            if query.is_empty() {
                return Err(LspReadInvalid::IncoherentFields);
            }
            if query.len() > MAX_LSP_SYMBOL_QUERY_BYTES {
                return Err(LspReadInvalid::QueryTooLong);
            }
            return Ok(());
        }

        if self.path.is_empty() {
            return Err(LspReadInvalid::InvalidPath);
        }
        if self.query.is_some() {
            return Err(LspReadInvalid::IncoherentFields);
        }

        if self.operation.is_point() && self.line.is_none() {
            return Err(LspReadInvalid::IncoherentFields);
        }

        if let Some(range) = self.range {
            if self.operation != LspReadOperation::SemanticTokens
                || range.start_line >= range.end_line
            {
                return Err(LspReadInvalid::IncoherentFields);
            }
        }

        match self.operation {
            LspReadOperation::RenamePreview => {
                let Some(new_name) = self.new_name.as_deref() else {
                    return Err(LspReadInvalid::MissingNewName);
                };
                if new_name.is_empty() {
                    return Err(LspReadInvalid::MissingNewName);
                }
                if new_name.len() > MAX_LSP_NEW_NAME_BYTES {
                    return Err(LspReadInvalid::NewNameTooLong);
                }
            }
            // `new_name` belongs to rename alone. Accepting it elsewhere would
            // let a rename name ride along on an unrelated read, where nothing
            // would ever consume it and its absence elsewhere would look like
            // an oversight rather than a rule.
            _ if self.new_name.is_some() => return Err(LspReadInvalid::IncoherentFields),
            _ => {}
        }

        Ok(())
    }
}

/// A source range in a project file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspRangeDto {
    pub path: String,
    /// Daemon-validated target relative to the request's authorized workspace.
    /// Missing values from older daemons remain display-only.
    #[serde(default)]
    pub workspace_relative_path: Option<String>,
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

/// A symbol entry in a document or workspace symbol read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspSymbolDto {
    pub name: String,
    /// LSP `SymbolKind` as an integer, preserved rather than reinterpreted so
    /// a client can style it without the protocol owning a symbol taxonomy.
    pub kind: u32,
    /// Enclosing symbol, when the server reports one.
    #[serde(default)]
    pub container: Option<String>,
    /// Selection range, falling back to the full range when absent.
    pub range: LspRangeDto,
}

/// One semantic token, with absolute line/character and the server's own
/// type and modifier names.
///
/// Names are carried verbatim rather than renumbered into a protocol-owned
/// taxonomy: egglsp reports the server's own strings, and inventing a numeric
/// mapping here would mean the protocol owned a symbol taxonomy it does not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspSemanticTokenDto {
    pub line: u32,
    pub character: u32,
    pub length: u32,
    pub token_type: String,
    pub modifiers: Vec<String>,
}

/// One `textDocument/documentHighlight` entry.
///
/// `kind` is the LSP `DocumentHighlightKind` as an integer (1 = text,
/// 2 = read, 3 = write), absent when the server reports no kind. Carried
/// verbatim for the same reason as [`LspSymbolDto::kind`]: the protocol does
/// not own a highlight taxonomy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspHighlightDto {
    pub range: LspRangeDto,
    #[serde(default)]
    pub kind: Option<u32>,
}

/// One signature in a signature-help answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspSignatureDto {
    /// Bounded by [`MAX_LSP_SIGNATURE_CHARS`].
    pub label: String,
    #[serde(default)]
    pub documentation: Option<String>,
    #[serde(default)]
    pub parameters: Vec<LspSignatureParameterDto>,
}

/// One parameter of one signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspSignatureParameterDto {
    /// Already resolved to a substring of the signature label.
    pub label: String,
    #[serde(default)]
    pub documentation: Option<String>,
}

/// A previewed document-formatting result.
///
/// `diff` is what *would* change and `before_hash`/`after_hash` let a client
/// prove the base it was computed against. Nothing here has been written.
///
/// `candidate` is the material ADR-0008's apply path needs, and it is present
/// only when the preview is complete enough to become one. Its absence is not
/// a failure: a truncated preview, a preview with no edits, and a preview
/// whose diff is too large to apply are all still previews.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspFormatPreviewDto {
    /// Workspace-relative path, derived by the daemon after containment.
    pub path: String,
    pub edit_count: usize,
    pub before_hash: String,
    pub after_hash: String,
    /// Bounded by [`MAX_LSP_FORMAT_DIFF_CHARS`].
    pub diff: String,
    pub truncated: bool,
    /// The file changed on disk while the preview was being built, so this
    /// preview may no longer describe what is on disk.
    pub base_stale: bool,
    /// The reviewable candidate, when this preview can become one.
    #[serde(default)]
    pub candidate: Option<LspPreviewCandidateDto>,
}

/// One file a rename preview would touch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspRenameFileDto {
    /// Workspace-relative path, empty when the file is outside the session's
    /// workspace and was therefore dropped by containment.
    pub path: String,
    pub edit_count: usize,
}

/// A previewed rename result.
///
/// `new_name` echoes the request so a client never has to correlate a preview
/// with the input that produced it, and `old_name` is `None` when the server
/// advertised no `prepareRename` — fabricating a placeholder there would be a
/// guess about what the user is renaming.
///
/// `candidate` is the material ADR-0008's apply path needs, and it is present
/// only when every file's patch is complete. A rename whose preview was
/// truncated, or one of whose files had its patch omitted, stays a preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspRenamePreviewDto {
    #[serde(default)]
    pub old_name: Option<String>,
    pub new_name: String,
    /// Bounded by [`MAX_LSP_RENAME_FILES`].
    pub files: Vec<LspRenameFileDto>,
    pub edit_count: usize,
    /// Bounded by [`MAX_LSP_PREVIEW_WARNINGS`].
    pub warnings: Vec<String>,
    pub truncated: bool,
    pub base_stale: bool,
    /// The reviewable candidate, when this preview can become one.
    #[serde(default)]
    pub candidate: Option<LspPreviewCandidateDto>,
}

/// Why a code action cannot be reviewed and applied.
///
/// Present exactly when the action carries no candidate. Every variant names a
/// cause the daemon observed; none of them is a guess about what the server
/// meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspCodeActionUnavailable {
    /// The action carries no edit: the server sent an action with nothing in
    /// it, and there is nothing to preview.
    NoEdit,
    /// The action carries a `Command` payload.
    ///
    /// This surface never runs commands, and the LSP specification has the
    /// client apply an action's edit *and then* its command. Applying the
    /// edit of a mixed action would apply half of what the action means, so
    /// an action that carries a command is never applied here — not even one
    /// that also carries an edit.
    Command,
    /// The server marked the action disabled, and said why.
    Disabled,
    /// The action's edit could not be previewed completely: a truncated
    /// preview, a file whose patch was omitted, or a file outside the
    /// workspace.
    IncompletePreview,
    /// The action's edit is larger than the apply path accepts, so it cannot
    /// become a candidate however much room the result has.
    TooLarge,
    /// The read result reached its total candidate bound, so this action's
    /// candidate was not minted.
    BoundReached,
}

/// One code action the server would offer at the requested position.
///
/// The action is the server's own: its title, its kind and its disabled
/// reason are carried verbatim rather than re-worded, so what the panel says
/// can be matched against what the server said.
///
/// `candidate` is present only when the action can become one — that is, when
/// it carries an editable edit, carries no command, is not disabled, and the
/// result had room for it. `unavailable` is present exactly when `candidate`
/// is not, and says which of the reasons applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCodeActionDto {
    /// The action's title, as the server wrote it.
    pub title: String,
    /// The LSP `CodeActionKind`, when the server gave one.
    #[serde(default)]
    pub kind: Option<String>,
    /// Whether the server marked this action preferred.
    #[serde(default)]
    pub preferred: bool,
    /// The server's own reason, when it marked the action disabled.
    #[serde(default)]
    pub disabled_reason: Option<String>,
    /// Whether the action carried a `WorkspaceEdit` payload.
    #[serde(default)]
    pub has_edit: bool,
    /// Whether the action carried a `Command` payload.
    ///
    /// Carried so the panel can say *why* an action cannot be applied, rather
    /// than only that it cannot.
    #[serde(default)]
    pub has_command: bool,
    /// The reviewable candidate, when this action can become one.
    #[serde(default)]
    pub candidate: Option<LspPreviewCandidateDto>,
    /// Why this action cannot be reviewed and applied.
    ///
    /// `None` exactly when the action carries a candidate.
    #[serde(default)]
    pub unavailable: Option<LspCodeActionUnavailable>,
}

/// The payload of a successful read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LspReadPayloadDto {
    Hover {
        /// Truncated to [`MAX_LSP_HOVER_CHARS`]; `truncated` says so.
        text: String,
        truncated: bool,
    },
    Locations {
        locations: Vec<LspRangeDto>,
        truncated: bool,
    },
    Symbols {
        symbols: Vec<LspSymbolDto>,
        truncated: bool,
    },
    SemanticTokens {
        tokens: Vec<LspSemanticTokenDto>,
        truncated: bool,
    },
    /// The warm clients a read could have used, when the daemon would not
    /// guess between them.
    ///
    /// This carries **no answer** — only the candidate server ids to choose
    /// from. It appears solely alongside [`LspReadStatus::Ambiguous`], so a
    /// client that renders candidates cannot accidentally render them as
    /// results.
    AmbiguousClients { candidates: Vec<String> },
    /// Highlights within the requested file, with the server's own read/write
    /// classification preserved.
    Highlights {
        highlights: Vec<LspHighlightDto>,
        truncated: bool,
    },
    SelectionRanges {
        ranges: Vec<LspRangeDto>,
        truncated: bool,
    },
    /// One or more call signatures at the requested position.
    ///
    /// Absent `active_*` fields mean the server named no active item, which is
    /// different from zero — index 0 is a real answer.
    SignatureHelp {
        signatures: Vec<LspSignatureDto>,
        #[serde(default)]
        active_signature: Option<u32>,
        #[serde(default)]
        active_parameter: Option<u32>,
    },
    /// What formatting this document would receive. Never applied.
    FormatPreview(LspFormatPreviewDto),
    /// What this rename would touch. Never applied.
    RenamePreview(LspRenamePreviewDto),
    /// The code actions the server would offer at the requested position.
    ///
    /// A **preview**: every candidate is a diff, and nothing here has been
    /// written. Several actions can carry candidates at once, which is why
    /// this is a list and not a single preview.
    CodeActions {
        actions: Vec<LspCodeActionDto>,
        /// True when the action list itself was capped, so a client knows it
        /// is not the whole set the server offered.
        #[serde(default)]
        truncated: bool,
    },
    /// The capability the resolved server does not advertise.
    ///
    /// Carries no answer — like [`Self::AmbiguousClients`], it exists so a
    /// client can explain the refusal, and it appears only alongside
    /// [`LspReadStatus::Unsupported`].
    UnsupportedCapability {
        /// The [`LspReadOperation::capability`] key that is missing.
        capability: String,
    },
}

impl LspReadPayloadDto {
    /// Construct the bounded semantic-token payload. The extra server token
    /// is retained only as evidence for the existing truncation caveat.
    pub fn semantic_tokens(tokens: Vec<LspSemanticTokenDto>) -> Self {
        let cap = MAX_LSP_SEMANTIC_TOKENS;
        let truncated = tokens.len() > cap;
        Self::SemanticTokens {
            tokens: tokens.into_iter().take(cap).collect(),
            truncated,
        }
    }
}

/// Result of one LSP read.
///
/// `status` is authoritative and comes first in meaning: a caller must check
/// it before reading `payload`, and a `NotReady` result never carries one.
/// An `Ambiguous` result carries only its candidates, never an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspReadResultDto {
    pub operation: LspReadOperation,
    pub status: LspReadStatus,
    #[serde(default)]
    pub payload: Option<LspReadPayloadDto>,
}

impl LspReadResultDto {
    /// A read that could not be answered because no server is warm.
    ///
    /// The payload is absent by construction, so a client cannot mistake a
    /// warming workspace for one with no findings.
    pub fn not_ready(operation: LspReadOperation) -> Self {
        Self {
            operation,
            status: LspReadStatus::NotReady,
            payload: None,
        }
    }

    /// A read that could not be answered because the daemon would not choose
    /// between warm servers on the caller's behalf.
    ///
    /// Constructed only through this function, so the invariant — an
    /// ambiguity always names its candidates and never carries an answer —
    /// holds for every `Ambiguous` result on the wire. An empty candidate
    /// list is not representable; a caller that cannot enumerate them has a
    /// cold root, not an ambiguous one.
    pub fn ambiguous(operation: LspReadOperation, candidates: Vec<String>) -> Self {
        debug_assert!(
            !candidates.is_empty(),
            "an ambiguous read must name at least one candidate"
        );
        Self {
            operation,
            status: LspReadStatus::Ambiguous,
            payload: Some(LspReadPayloadDto::AmbiguousClients { candidates }),
        }
    }

    /// A read the resolved warm server cannot answer because it does not
    /// advertise the capability.
    ///
    /// Constructed only through this function, from the operation's own
    /// [`LspReadOperation::capability`] key rather than a caller-supplied
    /// string, so the name on the wire always matches the operation that
    /// produced it.
    pub fn unsupported(operation: LspReadOperation) -> Self {
        Self {
            operation,
            status: LspReadStatus::Unsupported,
            payload: Some(LspReadPayloadDto::UnsupportedCapability {
                capability: operation.capability().to_string(),
            }),
        }
    }

    /// A read that succeeded.
    pub fn ready(operation: LspReadOperation, payload: LspReadPayloadDto) -> Self {
        Self {
            operation,
            status: LspReadStatus::Ready,
            payload: Some(payload),
        }
    }
}

/// Authorized request for the authoritative current diagnostics of a project.
///
/// This is ADR-0012's correctness authority. The push stream is a latency
/// optimization; this is what a client uses to reconcile after a detected
/// gap, a reconnect, or a resync requirement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnosticsGetRequestDto {
    pub project_id: String,
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerStatusGetRequestDto {
    #[serde(default)]
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub server_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerStatusDto {
    pub server_id: String,
    pub generation: u64,
    pub state: String,
    pub pending_requests: usize,
    pub open_documents: usize,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub stderr_tail: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspServerStatusResultDto {
    pub servers: Vec<LspServerStatusDto>,
    pub server_not_found: bool,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspControlActionDto {
    Restart,
    Stop,
    CacheStatus,
    CacheClear,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspControlRequestDto {
    #[serde(default)]
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    pub server_id: String,
    pub action: LspControlActionDto,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspControlResultDto {
    #[serde(default)]
    pub server_id: String,
    #[serde(default)]
    pub previous_generation: u64,
    #[serde(default)]
    pub generation: u64,
    pub state: String,
    #[serde(default)]
    pub cache_enabled: bool,
    #[serde(default)]
    pub cache_entries: usize,
    #[serde(default)]
    pub cache_bytes: usize,
    #[serde(default)]
    pub cleared_entries: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspWorkflowRequestDto {
    #[serde(default)]
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    pub workflow: LspWorkflowKindDto,
    #[serde(default)]
    pub primary_path: String,
    #[serde(default)]
    pub related_paths: Vec<String>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub column: Option<u32>,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub failure_text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspWorkflowKindDto {
    RootDiagnosis,
    RepairLocal,
    ReviewFile,
    ImpactAnalysis,
    TestFailureRepair,
    InterfaceBoundary,
    CrossFileRepair,
    CallNeighborhood,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspWorkflowResultDto {
    pub workflow: LspWorkflowKindDto,
    pub title: String,
    pub target: String,
    pub rendered: String,
    pub evidence_count: usize,
    pub fresh_count: usize,
    pub stale_count: usize,
    pub truncated: bool,
    pub notes: Vec<String>,
}

/// The authoritative diagnostic set for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspFileDiagnosticsDto {
    /// Workspace-relative path.
    pub path: String,
    /// Monotonic per-file sequence, incremented on every published change.
    /// A client comparing this against the last streamed `sequence` detects a
    /// missed envelope and re-pulls.
    pub sequence: u64,
    /// Content digest of the diagnostic set. Identity of the set, independent
    /// of how old it is.
    pub digest: String,
    /// The **complete** current set for this file. Never a delta.
    pub diagnostics: Vec<LspDiagnosticDto>,
    /// `true` when the producing server has restarted since it last emitted.
    pub post_restart: bool,
    /// `true` when the set was capped at
    /// [`MAX_LSP_DIAGNOSTICS_PER_FILE`].
    pub truncated: bool,
}

/// One diagnostic entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnosticDto {
    pub range: LspRangeDto,
    /// LSP `DiagnosticSeverity` as an integer (1 = error).
    pub severity: u32,
    /// LSP `DiagnosticTag` as an integer, 0 when absent.
    #[serde(default)]
    pub tag: u32,
    #[serde(default)]
    pub code: Option<String>,
    pub message: String,
    pub source: Option<String>,
}

/// Whether a diagnostics response is a complete snapshot or not ready yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspDiagnosticsStatus {
    Ready,
    #[default]
    NotReady,
}

/// The authoritative diagnostics for a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnosticsResultDto {
    pub project_id: String,
    /// Readiness is separate from the contents: an unavailable service must
    /// never be interpreted as an authoritative empty diagnostic set.
    #[serde(default)]
    pub status: LspDiagnosticsStatus,
    pub files: Vec<LspFileDiagnosticsDto>,
    /// `true` when the file list itself was capped, so a client knows the set
    /// it received is not the whole project.
    pub truncated: bool,
}

/// Authorized request to subscribe to a project's LSP diagnostics stream.
///
/// This exists as its own request rather than a flag on `ProjectionSubscribe`
/// because the generic subscribe is gated at `Opaque + project.observe`, which
/// cannot express the `file.read` that ADR-0012 requires for
/// content-bearing reads. Diagnostics carry source messages, code, and
/// snippets, so reusing the generic gate would disclose them to a principal
/// that may only observe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnosticsSubscribeRequestDto {
    pub project_id: String,
    /// Replay cursor, when resuming a subscription that was resync-required.
    #[serde(default)]
    pub cursor: Option<crate::projection::replay::ProjectionCursor>,
    #[serde(default = "default_lsp_projection_version")]
    pub projection_version: u32,
}

fn default_lsp_projection_version() -> u32 {
    1
}

impl LspDiagnosticsSubscribeRequestDto {
    /// Validate before any subscription state is created.
    ///
    /// An unparseable project locator is rejected here rather than deeper in
    /// the projection service, so a malformed request cannot create a
    /// subscription that later resolves to an unexpected project.
    pub fn validate(&self) -> Result<(), LspReadInvalid> {
        if self.project_id.is_empty() {
            return Err(LspReadInvalid::InvalidPath);
        }
        if self.project_id.contains('/') || self.project_id.contains('\\') {
            return Err(LspReadInvalid::InvalidPath);
        }
        Ok(())
    }
}

/// The pushed form of a diagnostics change.
///
/// Byte-for-byte the same content as the authoritative
/// [`LspFileDiagnosticsDto`], because a stream that disagreed with the pull
/// would defeat the purpose of having a pull.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnosticsProjectionDto {
    pub project_id: String,
    pub file: LspFileDiagnosticsDto,
}

// ---------------------------------------------------------------------------
// Completion read surface (ADR-0021, Option B)
// ---------------------------------------------------------------------------

/// Maximum candidates returned for one completion read.
pub const MAX_LSP_COMPLETION_CANDIDATES: usize = 100;
/// Maximum total bytes across one completion result's labels, details and
/// replacement text. Past this the daemon stops adding candidates and sets
/// `truncated`.
pub const MAX_LSP_COMPLETION_RESULT_BYTES: usize = 256 * 1024;
/// Maximum characters for a candidate label or its filter/sort text.
/// Display strings are truncated; edits never are.
pub const MAX_LSP_COMPLETION_LABEL_CHARS: usize = 200;
/// Maximum characters for candidate detail text.
pub const MAX_LSP_COMPLETION_DETAIL_CHARS: usize = 200;
/// Maximum bytes for one candidate's replacement text. An oversized edit is
/// reported non-applicable, never silently truncated: truncating an edit
/// changes what would be inserted.
pub const MAX_LSP_COMPLETION_EDIT_BYTES: usize = 8192;
/// Maximum characters for an explicit trigger-character string.
pub const MAX_LSP_COMPLETION_TRIGGER_CHARS: usize = 8;

/// Authorized request for one bounded inert LSP completion read.
///
/// The locators mirror [`LspReadRequestDto`] (ADR-0088). `revision` is a
/// precondition, not authority: the daemon answers `Ready` only when it equals
/// its current revision for the attachment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCompletionRequestDto {
    #[serde(default)]
    pub session_id: String,
    /// Direct project locator (ADR-0088), exactly as the read DTO carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Exact workspace locator, preferred over the catalogue fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Workspace-relative path. Must agree with the attachment's path; the
    /// two locators disagreeing is a client bug, rejected outright.
    pub path: String,
    /// Actual document attachment identity (`document.v1`).
    pub document_id: String,
    /// Caller's view of the daemon revision. Must equal the daemon's current
    /// revision for a `Ready` answer.
    pub revision: u64,
    /// Zero-based UTF-16 line of the cursor.
    pub line: u32,
    /// Zero-based UTF-16 character of the cursor.
    pub character: u32,
    /// Explicit trigger character, when the user typed one.
    #[serde(default)]
    pub trigger_character: Option<String>,
    /// Desired candidate cap. Must be within
    /// [`MAX_LSP_COMPLETION_CANDIDATES`]; the daemon additionally clamps, so
    /// a newer client can never coax an older bound out of a newer daemon.
    pub max_candidates: u32,
}

impl LspCompletionRequestDto {
    /// Whether a direct project or workspace locator is present.
    pub fn direct_locator(&self) -> Option<(&str, Option<&str>)> {
        let project = self.project_id.as_deref().filter(|id| !id.is_empty())?;
        let workspace = self.workspace_id.as_deref().filter(|id| !id.is_empty());
        Some((project, workspace))
    }

    /// Validate before any service call so a malformed request can never
    /// reach a language server.
    pub fn validate(&self) -> Result<(), LspReadInvalid> {
        if self.session_id.is_empty() && self.direct_locator().is_none() {
            return Err(LspReadInvalid::InvalidLocator);
        }
        if self.path.is_empty() {
            return Err(LspReadInvalid::InvalidPath);
        }
        if self.document_id.is_empty() {
            return Err(LspReadInvalid::InvalidAttachment);
        }
        if self.max_candidates == 0 || self.max_candidates as usize > MAX_LSP_COMPLETION_CANDIDATES
        {
            return Err(LspReadInvalid::IncoherentFields);
        }
        if let Some(trigger) = &self.trigger_character {
            let chars = trigger.chars().count();
            if chars == 0 || chars > MAX_LSP_COMPLETION_TRIGGER_CHARS {
                return Err(LspReadInvalid::IncoherentFields);
            }
        }
        Ok(())
    }

    /// Effective item cap: the validated request clamped to the protocol
    /// bound, so daemon code never re-derives the minimum.
    pub fn capped_max_candidates(&self) -> usize {
        (self.max_candidates as usize).min(MAX_LSP_COMPLETION_CANDIDATES)
    }
}

/// Why a completion read did or did not produce candidates.
///
/// Every non-`Ready` state is explicit. `NotReady` (no warm server) is not an
/// empty success; `Stale` (caller behind the daemon) is not `Unsynced`
/// (daemon behind the language server); `Unsupported` (no completion
/// provider) is neither. Transport and authorization failures are not
/// statuses at all: they travel as `CoreResponse::Error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspCompletionStatus {
    Ready,
    NotReady,
    Stale,
    Unsynced,
    Unsupported,
}

/// One supported plain-text insert/replace, with UTF-16 coordinates the
/// daemon validated against the exact snapshot the server saw.
///
/// The frontend must re-validate these coordinates against its own current
/// controller snapshot before applying: the daemon's snapshot may have moved
/// on by the time the user accepts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCompletionEditDto {
    pub start_line: u32,
    pub start_character: u32,
    pub end_line: u32,
    pub end_character: u32,
    /// Replacement text, bounded by [`MAX_LSP_COMPLETION_EDIT_BYTES`].
    pub new_text: String,
}

/// Why a visible candidate cannot be applied in v1.
///
/// Unsupported candidates stay visible with their reason rather than being
/// silently downgraded to label insertion: a downgrade would insert text the
/// server did not mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspCompletionUnsupportedReason {
    /// `insertTextFormat` is a snippet: placeholders cannot be applied.
    Snippet,
    /// Non-empty `additionalTextEdits`: more than one edit, possibly with
    /// imports the editor must not apply blindly.
    AdditionalEdits,
    /// A server `command` is attached: commands are never executed.
    Command,
    /// The edit range falls outside the snapshot the server saw.
    OutOfRange,
    /// The replacement text exceeds [`MAX_LSP_COMPLETION_EDIT_BYTES`].
    EditTooLarge,
    /// `insertAndReplace` ranges: not normalized in v1.
    InsertAndReplace,
}

/// Whether one candidate may be applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LspCompletionApplicabilityDto {
    Applicable {
        edit: LspCompletionEditDto,
    },
    NonApplicable {
        reason: LspCompletionUnsupportedReason,
    },
}

/// One inert completion candidate.
///
/// Inert by construction: there is no command, no snippet body, and no
/// second edit. Display strings are truncated to their caps; only an
/// [`LspCompletionApplicabilityDto::Applicable`] edit may be applied, and
/// only after the frontend re-validates it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCompletionCandidateDto {
    /// Display label, truncated to [`MAX_LSP_COMPLETION_LABEL_CHARS`].
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// LSP item kind as a stable lowercase name (`"function"`, …).
    #[serde(default)]
    pub kind: Option<String>,
    /// Server filter text for the local filter, truncated like a label.
    #[serde(default)]
    pub filter_text: Option<String>,
    /// Server sort text, truncated like a label.
    #[serde(default)]
    pub sort_text: Option<String>,
    pub applicability: LspCompletionApplicabilityDto,
}

/// Result of one completion read.
///
/// `status` is authoritative and comes first in meaning: a caller must check
/// it before reading `candidates`, and every non-`Ready` result carries an
/// empty candidate list by construction. `document_id` and `revision` echo
/// the daemon's binding so a client discards responses with an unexpected
/// identity or revision instead of applying them to the wrong document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCompletionResultDto {
    pub document_id: String,
    /// Daemon-current revision at query time.
    pub revision: u64,
    /// Revision last delivered to the language server, when known.
    #[serde(default)]
    pub synced_revision: Option<u64>,
    pub status: LspCompletionStatus,
    #[serde(default)]
    pub candidates: Vec<LspCompletionCandidateDto>,
    /// `true` when the server truncated to the candidate or byte budget, so
    /// the client knows the list is not the server's whole answer.
    #[serde(default)]
    pub truncated: bool,
    /// The server's own `is_incomplete` flag: more may exist server-side.
    #[serde(default)]
    pub incomplete: bool,
}

impl LspCompletionResultDto {
    fn non_ready(
        document_id: String,
        revision: u64,
        synced_revision: Option<u64>,
        status: LspCompletionStatus,
    ) -> Self {
        Self {
            document_id,
            revision,
            synced_revision,
            status,
            candidates: Vec::new(),
            truncated: false,
            incomplete: false,
        }
    }

    /// No warm server (or a still-warming one). Starts nothing.
    pub fn not_ready(document_id: String) -> Self {
        Self::non_ready(document_id, 0, None, LspCompletionStatus::NotReady)
    }

    /// The caller's revision is not the daemon's current revision.
    pub fn stale(document_id: String, revision: u64, synced_revision: Option<u64>) -> Self {
        Self::non_ready(
            document_id,
            revision,
            synced_revision,
            LspCompletionStatus::Stale,
        )
    }

    /// The daemon's current revision was never delivered to the server.
    pub fn unsynced(document_id: String, revision: u64, synced_revision: Option<u64>) -> Self {
        Self::non_ready(
            document_id,
            revision,
            synced_revision,
            LspCompletionStatus::Unsynced,
        )
    }

    /// The warm server advertises no completion provider.
    pub fn unsupported(document_id: String, revision: u64, synced_revision: Option<u64>) -> Self {
        Self::non_ready(
            document_id,
            revision,
            synced_revision,
            LspCompletionStatus::Unsupported,
        )
    }

    /// A warm, synchronized answer. An empty candidate list is a real answer:
    /// the server had nothing to suggest.
    pub fn ready(
        document_id: String,
        revision: u64,
        synced_revision: Option<u64>,
        candidates: Vec<LspCompletionCandidateDto>,
        truncated: bool,
        incomplete: bool,
    ) -> Self {
        Self {
            document_id,
            revision,
            synced_revision,
            status: LspCompletionStatus::Ready,
            candidates,
            truncated,
            incomplete,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(operation: LspReadOperation) -> LspReadRequestDto {
        LspReadRequestDto {
            operation,
            session_id: "session-1".to_string(),
            project_id: None,
            workspace_id: None,
            path: "src/lib.rs".to_string(),
            line: Some(3),
            column: Some(7),
            query: None,
            server_id: None,
            new_name: None,
            range: None,
        }
    }

    #[test]
    fn semantic_token_range_round_trips_through_read_request_dto() {
        let mut request = point(LspReadOperation::SemanticTokens);
        request.line = None;
        request.column = None;
        request.range = Some(LspSemanticTokenRangeDto {
            start_line: 4,
            end_line: 12,
        });
        assert_eq!(request.validate(), Ok(()));

        let wire = serde_json::to_value(&request).expect("request serializes");
        let decoded: LspReadRequestDto =
            serde_json::from_value(wire).expect("range request decodes");
        assert_eq!(decoded, request);
        assert_eq!(decoded.range.unwrap().start_line, 4);
    }

    #[test]
    fn a_missing_semantic_token_range_round_trips_as_the_legacy_full_read() {
        let wire = serde_json::json!({
            "operation": "semantic_tokens",
            "session_id": "session-1",
            "path": "src/lib.rs"
        });
        let decoded: LspReadRequestDto =
            serde_json::from_value(wire).expect("legacy request decodes");
        assert_eq!(decoded.operation, LspReadOperation::SemanticTokens);
        assert_eq!(decoded.range, None);

        let serialized = serde_json::to_value(&decoded).expect("legacy request serializes");
        assert!(serialized.get("range").is_none());
        let round_trip: LspReadRequestDto =
            serde_json::from_value(serialized).expect("serialized request decodes");
        assert_eq!(round_trip.range, None);
    }

    #[test]
    fn semantic_token_cap_remains_one_thousand() {
        assert_eq!(MAX_LSP_SEMANTIC_TOKENS, 1000);
    }

    #[test]
    fn semantic_token_payload_discards_overflow_and_sets_truncation_caveat() {
        let cap = MAX_LSP_SEMANTIC_TOKENS;
        let tokens = (0..=cap)
            .map(|line| LspSemanticTokenDto {
                line: line as u32,
                character: 0,
                length: 1,
                token_type: "variable".to_string(),
                modifiers: Vec::new(),
            })
            .collect();
        let LspReadPayloadDto::SemanticTokens { tokens, truncated } =
            LspReadPayloadDto::semantic_tokens(tokens)
        else {
            panic!("semantic token payload expected");
        };

        assert!(truncated, "overflow must set the existing caveat");
        assert_eq!(tokens.len(), cap);
        assert_eq!(
            tokens.last().map(|token| token.line),
            Some((cap - 1) as u32)
        );
        assert!(tokens.iter().all(|token| (token.line as usize) < cap));
    }

    #[test]
    fn a_semantic_token_range_is_only_valid_for_semantic_tokens_and_nonempty() {
        let mut request = point(LspReadOperation::SemanticTokens);
        request.range = Some(LspSemanticTokenRangeDto {
            start_line: 9,
            end_line: 9,
        });
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));

        request = point(LspReadOperation::Hover);
        request.range = Some(LspSemanticTokenRangeDto {
            start_line: 1,
            end_line: 2,
        });
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
    }

    #[test]
    fn diagnostics_without_readiness_field_fail_closed_to_not_ready() {
        let result: LspDiagnosticsResultDto =
            serde_json::from_str(r#"{"project_id":"project-1","files":[],"truncated":false}"#)
                .expect("older daemon result remains deserializable");
        assert_eq!(result.status, LspDiagnosticsStatus::NotReady);
        assert!(result.files.is_empty());
    }

    #[test]
    fn older_location_responses_default_to_non_navigable() {
        let range: LspRangeDto = serde_json::from_str(
            r#"{"path":"lib.rs","start_line":1,"start_column":2,"end_line":1,"end_column":3}"#,
        )
        .expect("older response remains deserializable");
        assert_eq!(range.path, "lib.rs");
        assert_eq!(range.workspace_relative_path, None);
    }

    #[test]
    fn a_project_locator_alone_validates_with_no_session() {
        // ADR-0088: the project locator is the scope, with no session.
        let mut request = point(LspReadOperation::Hover);
        request.session_id = String::new();
        request.project_id = Some("project-1".to_string());
        assert_eq!(request.direct_locator(), Some(("project-1", None)));
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn a_request_with_no_locator_is_rejected() {
        // Three empty locators name no scope, so no server is reached.
        let mut request = point(LspReadOperation::Hover);
        request.session_id = String::new();
        request.project_id = Some(String::new());
        request.workspace_id = Some(String::new());
        assert_eq!(request.validate(), Err(LspReadInvalid::InvalidLocator));
    }

    #[test]
    fn a_coherent_point_request_validates() {
        for operation in [
            LspReadOperation::Hover,
            LspReadOperation::Definition,
            LspReadOperation::TypeDefinition,
            LspReadOperation::References,
            LspReadOperation::DocumentSymbols,
            LspReadOperation::SemanticTokens,
        ] {
            assert_eq!(point(operation).validate(), Ok(()), "{operation:?}");
        }
    }

    #[test]
    fn document_symbols_do_not_require_a_position() {
        let mut request = point(LspReadOperation::DocumentSymbols);
        request.line = None;
        request.column = None;
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn a_query_on_a_point_operation_is_rejected() {
        // A query is meaningful only for workspace symbols. Accepting it here
        // would let a caller believe it searched the workspace when it did not.
        let mut request = point(LspReadOperation::Hover);
        request.query = Some("Foo".to_string());
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
    }

    #[test]
    fn a_position_on_workspace_symbols_is_rejected() {
        let request = LspReadRequestDto {
            operation: LspReadOperation::WorkspaceSymbols,
            session_id: "session-1".to_string(),
            project_id: None,
            workspace_id: None,
            path: String::new(),
            line: Some(1),
            column: Some(1),
            query: Some("Foo".to_string()),
            server_id: None,
            new_name: None,
            range: None,
        };
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
    }

    #[test]
    fn workspace_symbols_require_a_non_empty_query() {
        let request = LspReadRequestDto {
            operation: LspReadOperation::WorkspaceSymbols,
            session_id: "session-1".to_string(),
            project_id: None,
            workspace_id: None,
            path: String::new(),
            line: None,
            column: None,
            query: Some(String::new()),
            server_id: None,
            new_name: None,
            range: None,
        };
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
    }

    #[test]
    fn an_oversized_symbol_query_is_rejected() {
        let request = LspReadRequestDto {
            operation: LspReadOperation::WorkspaceSymbols,
            session_id: "session-1".to_string(),
            project_id: None,
            workspace_id: None,
            path: String::new(),
            line: None,
            column: None,
            query: Some("x".repeat(MAX_LSP_SYMBOL_QUERY_BYTES + 1)),
            server_id: None,
            new_name: None,
            range: None,
        };
        assert_eq!(request.validate(), Err(LspReadInvalid::QueryTooLong));
    }

    #[test]
    fn a_point_request_without_a_path_is_rejected() {
        let mut request = point(LspReadOperation::Hover);
        request.path = String::new();
        assert_eq!(request.validate(), Err(LspReadInvalid::InvalidPath));
    }

    #[test]
    fn a_position_operation_without_a_position_is_rejected() {
        let mut request = point(LspReadOperation::Hover);
        request.line = None;
        request.column = None;
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
    }

    #[test]
    fn not_ready_carries_no_payload() {
        // The point of NotReady: a caller cannot render "clean" by accident.
        let result = LspReadResultDto::not_ready(LspReadOperation::Hover);
        assert_eq!(result.status, LspReadStatus::NotReady);
        assert!(result.payload.is_none());
    }

    // ---- Completion read surface ----

    #[test]
    fn a_completion_with_a_project_and_no_session_validates() {
        let mut request = completion_request();
        request.session_id = String::new();
        request.project_id = Some("project-1".to_string());
        request.workspace_id = Some("workspace-1".to_string());
        assert_eq!(
            request.direct_locator(),
            Some(("project-1", Some("workspace-1")))
        );
        assert_eq!(request.validate(), Ok(()));
    }

    fn completion_request() -> LspCompletionRequestDto {
        LspCompletionRequestDto {
            session_id: "session-1".to_string(),
            project_id: None,
            workspace_id: None,
            path: "src/lib.rs".to_string(),
            document_id: "doc-1".to_string(),
            revision: 4,
            line: 3,
            character: 7,
            trigger_character: None,
            max_candidates: 100,
        }
    }

    #[test]
    fn a_coherent_completion_request_validates() {
        assert_eq!(completion_request().validate(), Ok(()));
        assert_eq!(completion_request().capped_max_candidates(), 100);
    }

    #[test]
    fn a_completion_request_without_a_path_is_rejected() {
        let mut request = completion_request();
        request.path = String::new();
        assert_eq!(request.validate(), Err(LspReadInvalid::InvalidPath));
    }

    #[test]
    fn a_completion_request_without_an_attachment_is_rejected() {
        // The attachment is a locator, but an empty one is a client bug, not
        // a lookup miss: reject before any service call.
        let mut request = completion_request();
        request.document_id = String::new();
        assert_eq!(request.validate(), Err(LspReadInvalid::InvalidAttachment));
    }

    #[test]
    fn a_completion_request_with_zero_or_excessive_cap_is_rejected() {
        let mut request = completion_request();
        request.max_candidates = 0;
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
        request.max_candidates = MAX_LSP_COMPLETION_CANDIDATES as u32 + 1;
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
    }

    #[test]
    fn a_completion_request_with_a_bad_trigger_is_rejected() {
        let mut request = completion_request();
        request.trigger_character = Some(String::new());
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
        request.trigger_character = Some("x".repeat(MAX_LSP_COMPLETION_TRIGGER_CHARS + 1));
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
        request.trigger_character = Some(".".to_string());
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn non_ready_completion_results_carry_no_candidates() {
        for status in [
            LspCompletionStatus::NotReady,
            LspCompletionStatus::Stale,
            LspCompletionStatus::Unsynced,
            LspCompletionStatus::Unsupported,
        ] {
            let result = match status {
                LspCompletionStatus::NotReady => {
                    LspCompletionResultDto::not_ready("doc-1".to_string())
                }
                LspCompletionStatus::Stale => {
                    LspCompletionResultDto::stale("doc-1".to_string(), 9, Some(8))
                }
                LspCompletionStatus::Unsynced => {
                    LspCompletionResultDto::unsynced("doc-1".to_string(), 9, Some(8))
                }
                LspCompletionStatus::Unsupported => {
                    LspCompletionResultDto::unsupported("doc-1".to_string(), 9, Some(8))
                }
                LspCompletionStatus::Ready => unreachable!("not under test"),
            };
            assert_eq!(result.status, status);
            assert!(result.candidates.is_empty(), "{status:?} must not suggest");
            assert!(!result.truncated);
            assert!(!result.incomplete);
        }
    }

    #[test]
    fn stale_and_unsynced_echo_the_daemon_binding() {
        // The echo is what lets a client rebase (stale) or wait (unsynced)
        // instead of guessing.
        let stale = LspCompletionResultDto::stale("doc-1".to_string(), 9, Some(8));
        assert_eq!(stale.revision, 9);
        assert_eq!(stale.synced_revision, Some(8));
        let unsynced = LspCompletionResultDto::unsynced("doc-1".to_string(), 9, None);
        assert_eq!(unsynced.synced_revision, None);
    }

    #[test]
    fn a_ready_empty_completion_is_distinct_from_not_ready() {
        let ready = LspCompletionResultDto::ready(
            "doc-1".to_string(),
            9,
            Some(9),
            Vec::new(),
            false,
            false,
        );
        assert_eq!(ready.status, LspCompletionStatus::Ready);
        assert!(ready.candidates.is_empty());
        let cold = LspCompletionResultDto::not_ready("doc-1".to_string());
        assert_eq!(cold.status, LspCompletionStatus::NotReady);
        assert_ne!(ready.status, cold.status);
    }

    #[test]
    fn completion_status_names_are_stable_snake_case() {
        let json = serde_json::to_string(&LspCompletionStatus::NotReady).unwrap();
        assert_eq!(json, "\"not_ready\"");
        let back: LspCompletionStatus = serde_json::from_str("\"unsynced\"").unwrap();
        assert_eq!(back, LspCompletionStatus::Unsynced);
    }

    #[test]
    fn older_completion_wire_without_optional_fields_defaults_closed() {
        // Forward robustness: a result missing the additive fields must read
        // as "nothing suggested", never as applicable.
        let result: LspCompletionResultDto = serde_json::from_str(
            r#"{"document_id":"doc-1","revision":9,"status":"ready","candidates":[]}"#,
        )
        .expect("older result remains deserializable");
        assert_eq!(result.status, LspCompletionStatus::Ready);
        assert_eq!(result.synced_revision, None);
        assert!(!result.truncated);
        assert!(!result.incomplete);
    }

    #[test]
    fn completion_applicability_tags_are_stable() {
        let applicable = LspCompletionApplicabilityDto::Applicable {
            edit: LspCompletionEditDto {
                start_line: 1,
                start_character: 2,
                end_line: 1,
                end_character: 5,
                new_text: "foo".to_string(),
            },
        };
        let json = serde_json::to_string(&applicable).unwrap();
        assert!(json.contains("\"kind\":\"applicable\""), "{json}");
        let reason = LspCompletionApplicabilityDto::NonApplicable {
            reason: LspCompletionUnsupportedReason::AdditionalEdits,
        };
        let json = serde_json::to_string(&reason).unwrap();
        assert!(json.contains("\"kind\":\"non_applicable\""), "{json}");
        assert!(json.contains("\"additional_edits\""), "{json}");
    }

    #[test]
    fn the_pushed_file_is_the_same_type_as_the_authoritative_one() {
        // If these ever diverge, the stream and the pull could disagree and
        // the resync contract would be void. One type makes that impossible.
        let file = LspFileDiagnosticsDto {
            path: "src/lib.rs".to_string(),
            sequence: 7,
            digest: "abc".to_string(),
            diagnostics: Vec::new(),
            post_restart: false,
            truncated: false,
        };
        let projection = LspDiagnosticsProjectionDto {
            project_id: "project-1".to_string(),
            file: file.clone(),
        };
        assert_eq!(projection.file, file);
    }

    #[test]
    fn a_request_from_an_older_client_without_a_server_id_still_validates() {
        // `server_id` is additive. A client that predates it must keep
        // working against a daemon that understands it, so the field defaults
        // to absent rather than becoming mandatory.
        let request: LspReadRequestDto = serde_json::from_str(
            r#"{"operation":"hover","session_id":"session-1","path":"src/lib.rs","line":3,"column":7}"#,
        )
        .expect("an older client's request remains deserializable");
        assert_eq!(request.server_id, None);
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn an_ambiguous_result_names_its_candidates_and_carries_no_answer() {
        let result = LspReadResultDto::ambiguous(
            LspReadOperation::Hover,
            vec!["gopls".to_string(), "rust-analyzer".to_string()],
        );
        assert_eq!(result.status, LspReadStatus::Ambiguous);
        assert_eq!(
            result.payload,
            Some(LspReadPayloadDto::AmbiguousClients {
                candidates: vec!["gopls".to_string(), "rust-analyzer".to_string()],
            })
        );
        assert!(
            result.status != LspReadStatus::NotReady,
            "several servers and no server are different facts and must not \
             collapse into one status"
        );
    }

    #[test]
    fn an_ambiguous_result_round_trips_over_the_wire() {
        let result = LspReadResultDto::ambiguous(
            LspReadOperation::WorkspaceSymbols,
            vec!["typescript-language-server".to_string()],
        );
        let json = serde_json::to_string(&result).expect("an ambiguity serializes");
        assert!(
            json.contains(r#""status":"ambiguous""#),
            "the wire form names the state, so a client can tell it from a \
             cold server without knowing the daemon's type names: {json}"
        );
        assert_eq!(
            serde_json::from_str::<LspReadResultDto>(&json).expect("and round-trips"),
            result
        );
    }

    #[test]
    fn a_not_ready_result_still_never_carries_a_payload() {
        let result = LspReadResultDto::not_ready(LspReadOperation::Hover);
        assert_eq!(result.status, LspReadStatus::NotReady);
        assert_eq!(result.payload, None);
    }

    // ── W3: the read operations the editor could not reach ───────────

    #[test]
    fn a_format_preview_names_a_file_but_takes_no_position() {
        // Formatting is a whole-document operation. Requiring a cursor would
        // have forced a caller to invent a position the server never uses.
        let mut request = point(LspReadOperation::FormatPreview);
        assert!(!request.operation.is_point());
        assert!(request.operation.is_file_scoped());
        request.line = None;
        request.column = None;
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn document_symbols_are_file_scoped_rather_than_point_anchored() {
        // This used to ride on `is_point()` with a line exemption bolted on,
        // so `is_point()` meant two different things at once.
        let mut request = point(LspReadOperation::DocumentSymbols);
        assert!(!request.operation.is_point());
        assert!(request.operation.is_file_scoped());
        request.line = None;
        request.column = None;
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn every_new_point_read_is_anchored_to_a_position() {
        for operation in [
            LspReadOperation::Implementation,
            LspReadOperation::Declaration,
            LspReadOperation::TypeDefinition,
            LspReadOperation::DocumentHighlight,
            LspReadOperation::SelectionRange,
            LspReadOperation::SignatureHelp,
            LspReadOperation::RenamePreview,
            LspReadOperation::CodeActionPreview,
        ] {
            assert!(operation.is_point(), "{operation:?} must be point-anchored");
            assert!(
                !operation.is_file_scoped(),
                "{operation:?} must not be file-scoped"
            );
            assert!(
                !operation.is_workspace(),
                "{operation:?} must not be workspace-scoped"
            );
        }
    }

    #[test]
    fn a_rename_preview_without_a_new_name_is_rejected() {
        let mut request = point(LspReadOperation::RenamePreview);
        request.new_name = None;
        assert_eq!(request.validate(), Err(LspReadInvalid::MissingNewName));

        request.new_name = Some(String::new());
        assert_eq!(request.validate(), Err(LspReadInvalid::MissingNewName));
    }

    #[test]
    fn an_oversized_rename_target_is_rejected() {
        let mut request = point(LspReadOperation::RenamePreview);
        request.new_name = Some("x".repeat(MAX_LSP_NEW_NAME_BYTES + 1));
        assert_eq!(request.validate(), Err(LspReadInvalid::NewNameTooLong));
    }

    #[test]
    fn a_rename_target_is_refused_on_any_other_operation() {
        // Otherwise a rename name could ride along on an unrelated read,
        // where nothing would ever consume it.
        let mut request = point(LspReadOperation::Hover);
        request.new_name = Some("renamed".to_string());
        assert_eq!(request.validate(), Err(LspReadInvalid::IncoherentFields));
    }

    #[test]
    fn a_valid_rename_preview_request_is_accepted() {
        let mut request = point(LspReadOperation::RenamePreview);
        request.new_name = Some("renamed".to_string());
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn an_unsupported_result_names_the_operations_own_capability() {
        let result = LspReadResultDto::unsupported(LspReadOperation::RenamePreview);
        assert_eq!(result.status, LspReadStatus::Unsupported);
        assert_eq!(
            result.payload,
            Some(LspReadPayloadDto::UnsupportedCapability {
                capability: "renameProvider".to_string(),
            })
        );
    }

    #[test]
    fn unsupported_is_not_a_readiness_state() {
        // Retrying cannot conjure a capability, so a client that treated this
        // as `NotReady` would poll forever against a server that answered.
        let result = LspReadResultDto::unsupported(LspReadOperation::SignatureHelp);
        assert_ne!(result.status, LspReadStatus::NotReady);
        assert_ne!(result.status, LspReadStatus::Ready);
    }

    #[test]
    fn an_unsupported_result_round_trips_and_carries_no_answer() {
        let result = LspReadResultDto::unsupported(LspReadOperation::FormatPreview);
        let json = serde_json::to_string(&result).expect("an unsupported result serializes");
        assert!(json.contains(r#""status":"unsupported""#), "{json}");
        assert_eq!(
            serde_json::from_str::<LspReadResultDto>(&json).expect("and round-trips"),
            result
        );
    }

    #[test]
    fn every_operation_names_a_distinct_lsp_capability_key() {
        let all = [
            LspReadOperation::Hover,
            LspReadOperation::Definition,
            LspReadOperation::TypeDefinition,
            LspReadOperation::Declaration,
            LspReadOperation::Implementation,
            LspReadOperation::References,
            LspReadOperation::DocumentHighlight,
            LspReadOperation::DocumentSymbols,
            LspReadOperation::WorkspaceSymbols,
            LspReadOperation::SemanticTokens,
            LspReadOperation::SignatureHelp,
            LspReadOperation::FormatPreview,
            LspReadOperation::RenamePreview,
        ];
        for operation in all {
            assert!(
                operation.capability().ends_with("Provider"),
                "{operation:?} names a capability that is not a ServerCapabilities key: {}",
                operation.capability()
            );
        }
        let mut seen = std::collections::HashSet::new();
        for operation in all {
            assert!(
                seen.insert(operation.capability()),
                "{operation:?} reuses another operation's capability key"
            );
        }
    }

    #[test]
    fn a_preview_payload_round_trips_without_claiming_to_be_applied() {
        let result = LspReadResultDto::ready(
            LspReadOperation::RenamePreview,
            LspReadPayloadDto::RenamePreview(LspRenamePreviewDto {
                old_name: Some("old".to_string()),
                new_name: "new".to_string(),
                files: vec![LspRenameFileDto {
                    path: "src/lib.rs".to_string(),
                    edit_count: 2,
                }],
                edit_count: 2,
                warnings: vec!["resource operations present".to_string()],
                truncated: false,
                base_stale: false,
                candidate: None,
            }),
        );
        let json = serde_json::to_string(&result).expect("a rename preview serializes");
        assert_eq!(
            serde_json::from_str::<LspReadResultDto>(&json).expect("and round-trips"),
            result
        );
    }

    /// The bridge's protocol half.
    ///
    /// A candidate is the material the apply path consumes, so the fields it
    /// carries are the fields the apply path binds: an identity, a non-zero
    /// revision, a digest, a kind the apply path accepts, and the patches
    /// with the base each was computed against. A candidate missing any of
    /// them is refused here, before a request is ever built.
    #[test]
    fn a_candidate_carries_the_material_the_apply_path_binds() {
        let candidate = LspPreviewCandidateDto {
            preview_id: "editor-preview-7".to_string(),
            preview_revision: 7,
            preview_digest: "a".repeat(64),
            kind: "rename".to_string(),
            title: "Rename old to new".to_string(),
            provenance: "editor:rename:old->new".to_string(),
            patches: vec![LspPreviewPatchDto {
                path: "src/lib.rs".to_string(),
                patch: "@@ -1 +1 @@\n-a\n+b\n".to_string(),
                original_hash: "b".repeat(64),
            }],
        };
        assert_eq!(candidate.validate(), Ok(()));
    }

    #[test]
    fn a_candidate_is_refused_when_it_cannot_be_applied() {
        let base = LspPreviewCandidateDto {
            preview_id: "editor-preview-1".to_string(),
            preview_revision: 1,
            preview_digest: "a".repeat(64),
            kind: "formatting".to_string(),
            title: "Format src/lib.rs".to_string(),
            provenance: "editor:format:src/lib.rs".to_string(),
            patches: vec![LspPreviewPatchDto {
                path: "src/lib.rs".to_string(),
                patch: "@@ -1 +1 @@\n-a\n+b\n".to_string(),
                original_hash: "b".repeat(64),
            }],
        };

        let mut candidate = base.clone();
        candidate.preview_id = "  ".to_string();
        assert_eq!(
            candidate.validate(),
            Err(LspPreviewCandidateInvalid::MissingIdentity),
            "a candidate with no identity could not be applied"
        );

        let mut candidate = base.clone();
        candidate.preview_revision = 0;
        assert_eq!(
            candidate.validate(),
            Err(LspPreviewCandidateInvalid::InvalidRevision),
            "the apply path rejects a zero revision"
        );

        let mut candidate = base.clone();
        candidate.preview_digest = "short".to_string();
        assert_eq!(
            candidate.validate(),
            Err(LspPreviewCandidateInvalid::InvalidDigest),
            "the digest is what binds the request to this candidate"
        );

        let mut candidate = base.clone();
        candidate.kind = "delete_everything".to_string();
        assert_eq!(
            candidate.validate(),
            Err(LspPreviewCandidateInvalid::UnsupportedKind(
                "delete_everything".to_string()
            )),
            "a kind the apply path does not implement must not travel"
        );

        let mut candidate = base.clone();
        candidate.patches.clear();
        assert_eq!(
            candidate.validate(),
            Err(LspPreviewCandidateInvalid::NoPatches),
            "a candidate with no patches changes nothing"
        );

        let mut candidate = base.clone();
        candidate.patches[0].original_hash = "not-a-digest".to_string();
        assert!(
            matches!(
                candidate.validate(),
                Err(LspPreviewCandidateInvalid::MalformedPatch(_))
            ),
            "a patch without a base hash could not be revalidated"
        );

        let mut candidate = base.clone();
        candidate.patches[0].patch = "x".repeat(MAX_LSP_PREVIEW_CANDIDATE_PATCH_BYTES + 1);
        assert!(
            matches!(
                candidate.validate(),
                Err(LspPreviewCandidateInvalid::MalformedPatch(_))
            ),
            "a patch the apply path would refuse must not travel"
        );
    }

    #[test]
    fn a_preview_without_a_candidate_is_still_a_preview() {
        // The candidate is additive: a preview that cannot become one — a
        // truncated rename, a preview with no edits — carries no candidate,
        // and an older client that never heard of the field still reads it.
        let json = r#"{
            "operation": "format_preview",
            "status": "ready",
            "payload": {
                "kind": "format_preview",
                "path": "src/lib.rs",
                "edit_count": 0,
                "before_hash": "b",
                "after_hash": "b",
                "diff": "",
                "truncated": true,
                "base_stale": false
            }
        }"#;
        let result: LspReadResultDto =
            serde_json::from_str(json).expect("an older daemon preview is understood");
        let Some(LspReadPayloadDto::FormatPreview(preview)) = result.payload else {
            panic!("expected the format preview payload");
        };
        assert_eq!(preview.candidate, None);
    }

    #[test]
    fn a_signature_help_and_highlights_payload_round_trip() {
        let signatures = LspReadResultDto::ready(
            LspReadOperation::SignatureHelp,
            LspReadPayloadDto::SignatureHelp {
                signatures: vec![LspSignatureDto {
                    label: "fn parse(input: &str) -> Result<T, E>".to_string(),
                    documentation: None,
                    parameters: vec![LspSignatureParameterDto {
                        label: "input: &str".to_string(),
                        documentation: None,
                    }],
                }],
                active_signature: Some(0),
                active_parameter: Some(0),
            },
        );
        let json = serde_json::to_string(&signatures).expect("signature help serializes");
        assert_eq!(
            serde_json::from_str::<LspReadResultDto>(&json).expect("and round-trips"),
            signatures
        );

        let highlights = LspReadResultDto::ready(
            LspReadOperation::DocumentHighlight,
            LspReadPayloadDto::Highlights {
                highlights: vec![LspHighlightDto {
                    range: LspRangeDto {
                        path: "src/lib.rs".to_string(),
                        workspace_relative_path: Some("src/lib.rs".to_string()),
                        start_line: 3,
                        start_column: 7,
                        end_line: 3,
                        end_column: 11,
                    },
                    kind: Some(3),
                }],
                truncated: false,
            },
        );
        let json = serde_json::to_string(&highlights).expect("highlights serialize");
        assert_eq!(
            serde_json::from_str::<LspReadResultDto>(&json).expect("and round-trips"),
            highlights
        );
    }

    #[test]
    fn a_format_preview_payload_round_trips_and_states_its_staleness() {
        let result = LspReadResultDto::ready(
            LspReadOperation::FormatPreview,
            LspReadPayloadDto::FormatPreview(LspFormatPreviewDto {
                path: "src/lib.rs".to_string(),
                edit_count: 1,
                before_hash: "aaa".to_string(),
                after_hash: "bbb".to_string(),
                diff: "-a\n+b\n".to_string(),
                truncated: false,
                base_stale: true,
                candidate: None,
            }),
        );
        let json = serde_json::to_string(&result).expect("a format preview serializes");
        assert_eq!(
            serde_json::from_str::<LspReadResultDto>(&json).expect("and round-trips"),
            result
        );
    }

    #[test]
    fn a_request_from_an_older_client_without_a_new_name_still_validates() {
        // `new_name` is additive alongside `server_id`: an older client omits
        // both, and every read it can express must still validate.
        let json = r#"{
            "operation": "hover",
            "session_id": "session-1",
            "path": "src/lib.rs",
            "line": 3,
            "column": 7
        }"#;
        let request: LspReadRequestDto =
            serde_json::from_str(json).expect("an older client is understood");
        assert_eq!(request.server_id, None);
        assert_eq!(request.new_name, None);
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn the_code_action_operation_is_a_point_operation() {
        // A code action is about a position: the request carries the cursor's
        // line and column, and the operation refuses to be asked without one.
        assert!(LspReadOperation::CodeActionPreview.is_point());
        assert!(!LspReadOperation::CodeActionPreview.is_file_scoped());
        assert!(!LspReadOperation::CodeActionPreview.is_workspace());
        assert_eq!(
            LspReadOperation::CodeActionPreview.capability(),
            "codeActionProvider"
        );
        assert_eq!(
            point(LspReadOperation::CodeActionPreview).validate(),
            Ok(())
        );
        let mut without_a_position = point(LspReadOperation::CodeActionPreview);
        without_a_position.line = None;
        assert_eq!(
            without_a_position.validate(),
            Err(LspReadInvalid::IncoherentFields)
        );
    }

    #[test]
    fn selection_range_is_a_point_read_with_its_own_capability() {
        assert!(LspReadOperation::SelectionRange.is_point());
        assert!(!LspReadOperation::SelectionRange.is_file_scoped());
        assert_eq!(
            LspReadOperation::SelectionRange.capability(),
            "selectionRangeProvider"
        );
        assert_eq!(point(LspReadOperation::SelectionRange).validate(), Ok(()));
    }

    #[test]
    fn the_code_actions_payload_round_trips() {
        let result = LspReadResultDto::ready(
            LspReadOperation::CodeActionPreview,
            LspReadPayloadDto::CodeActions {
                actions: vec![LspCodeActionDto {
                    title: "Add missing import".to_string(),
                    kind: Some("quickfix".to_string()),
                    preferred: true,
                    disabled_reason: None,
                    has_edit: true,
                    has_command: false,
                    candidate: None,
                    unavailable: None,
                }],
                truncated: false,
            },
        );
        let json = serde_json::to_string(&result).expect("a code-action read serializes");
        assert_eq!(
            serde_json::from_str::<LspReadResultDto>(&json).expect("and round-trips"),
            result
        );
    }

    #[test]
    fn a_command_only_action_carries_no_candidate_and_says_why() {
        // The action is listed — the reader must see what the server offered
        // — and it carries the reason it cannot be applied, so the panel and
        // the `Enter` handler say the same thing.
        let action = LspCodeActionDto {
            title: "Run the test suite".to_string(),
            kind: None,
            preferred: false,
            disabled_reason: None,
            has_edit: false,
            has_command: true,
            candidate: None,
            unavailable: Some(LspCodeActionUnavailable::Command),
        };
        assert!(action.candidate.is_none());
        let json = serde_json::to_string(&action).expect("a code action serializes");
        let round_tripped: LspCodeActionDto = serde_json::from_str(&json).expect("and round-trips");
        assert_eq!(round_tripped, action);
        assert_eq!(
            round_tripped.unavailable,
            Some(LspCodeActionUnavailable::Command)
        );
    }

    #[test]
    fn one_candidate_always_fits_in_one_read_result() {
        // The result-wide bound has to be at least the per-candidate bound,
        // or a candidate that passes its own bound could never be minted in
        // a result — the result would refuse what the candidate allows.
        //
        // The constants are read through `black_box` so the comparison is a
        // *runtime* check: a bare comparison of two constants is folded away
        // by the compiler, and a test that the compiler already guarantees is
        // not a test.
        let total = std::hint::black_box(MAX_LSP_READ_CANDIDATE_BYTES);
        let per_candidate = std::hint::black_box(MAX_LSP_PREVIEW_CANDIDATE_BYTES);
        assert!(
            total >= per_candidate,
            "the result-wide bound ({total}) must be at least the per-candidate \
             bound ({per_candidate}), or a candidate that passes its own bound \
             could never be minted in a result"
        );
        assert!(std::hint::black_box(MAX_LSP_CODE_ACTIONS) > 0);
    }
}
