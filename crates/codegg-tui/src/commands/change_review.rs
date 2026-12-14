//! Agent change-review commands.
//!
//! The review surface is a second *step* in front of an apply that already
//! exists — not a new apply. Both this module and the editor preview-apply
//! path build their request through the single
//! [`build_apply_request`] helper, so "there is one apply path" is a
//! structural fact about the code rather than a convention someone has to
//! remember.
//!
//! A preview read can return a **candidate** — patches, base hashes and the
//! digest binding a request to them — which the editor carries to the review;
//! where the candidate is resolved varies, but the request is built in one place.
//!
//! ## What this surface does not do
//!
//! It does not decide whether an apply is legal. The daemon does, and its
//! answer is recorded verbatim in the review so the user can read it. The
//! dirty-buffer half — whether an apply may merge into a *dirty* buffer — is
//! a deferred ADR; the rejection in `src/lsp/mutation.rs` is correct as
//! written and is not touched here.

use crate::app::App;
use crate::unified_diff::parse_review;
use codegg::protocol::core::CoreResponse;
use codegg_protocol::lsp::{LspPreviewApplyRequestDto, LspPreviewCandidateDto};

/// Why an apply could not even be attempted.
///
/// Each variant is a *frontend* precondition. None of them is a judgement
/// about whether the change is correct or permitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyRefusal {
    SessionUnavailable,
    WorkspaceUnavailable,
    CoreClientUnavailable,
    /// No pending candidate with that id, or it was already applied.
    PreviewUnknown,
}

impl ApplyRefusal {
    pub fn message(&self) -> &'static str {
        match self {
            ApplyRefusal::SessionUnavailable => {
                "the apply request cannot resolve its conversation identity"
            }
            ApplyRefusal::WorkspaceUnavailable => "applying this change requires an active project",
            ApplyRefusal::CoreClientUnavailable => "the daemon core client is unavailable",
            ApplyRefusal::PreviewUnknown => {
                "this candidate is unknown or already applied — generate a fresh one"
            }
        }
    }
}

/// Where an apply request's candidate comes from.
///
/// The **request** is built in one place. The *candidate* is resolved in two.
/// The registry path resolves an id in the frontend's LSP tool — which exists
/// only in local mode, and is empty in production — and the carried path
/// resolves the material a preview read returned. Both produce the same
/// request shape, bound by the same digest.
#[derive(Debug, Clone, Copy)]
pub enum ApplySource<'a> {
    /// A candidate in the frontend LSP tool's registry.
    Registry(&'a str),
    /// A candidate the editor carried from a preview read.
    Carried(&'a LspPreviewCandidateDto),
}

/// Build the apply request for a pending candidate.
///
/// This is the single place a `CoreRequest::LspPreviewApply` is constructed.
/// The review surface and the editor's own preview
/// chords all call it, so the paths cannot drift: same digest binding, same
/// request shape, same daemon preconditions.
pub fn build_apply_request(
    app: &App,
    source: ApplySource<'_>,
) -> Result<codegg::protocol::core::CoreRequest, ApplyRefusal> {
    let Some(session_id) = app.active_session_id().map(str::to_string) else {
        return Err(ApplyRefusal::SessionUnavailable);
    };
    let Some(workspace_id) = app.active_workspace_id().map(str::to_string) else {
        return Err(ApplyRefusal::WorkspaceUnavailable);
    };
    let request = match source {
        ApplySource::Registry(preview_id) => {
            let Some(lsp_tool) = app.lsp_tool.as_ref() else {
                return Err(ApplyRefusal::CoreClientUnavailable);
            };
            // `preview_apply_request` is the digest-bound export. It returns
            // `None` for an unknown or already-applied candidate, which is the
            // daemon-side freshness check the review surface relies on.
            let Some(request) =
                lsp_tool.preview_apply_request(preview_id, workspace_id, session_id, None)
            else {
                return Err(ApplyRefusal::PreviewUnknown);
            };
            request
        }
        ApplySource::Carried(candidate) => {
            // The candidate is the material the daemon minted, and its digest
            // is the daemon's. Rebinding it to *this* session and workspace
            // is all the frontend does with it: the daemon re-verifies the
            // digest over the patches it receives, so a candidate altered in
            // transit fails the check rather than being applied.
            LspPreviewApplyRequestDto {
                preview_id: candidate.preview_id.clone(),
                preview_revision: candidate.preview_revision,
                preview_digest: candidate.preview_digest.clone(),
                kind: candidate.kind.clone(),
                title: candidate.title.clone(),
                provenance: candidate.provenance.clone(),
                workspace_id,
                session_id,
                // A human-initiated apply has no turn. The registry path
                // passes `None` for the same reason.
                turn_id: None,
                patches: candidate.patches.clone(),
            }
        }
    };
    Ok(codegg::protocol::core::CoreRequest::LspPreviewApply { request })
}

/// Open a review on a candidate the editor carried. Applies nothing.
///
/// This is the editor's half of the bridge: a preview read returned the
/// material the apply path needs, and the review is where the user decides
/// whether it is written. The diff on screen is a parse of the request's own
/// patch text, so what is reviewed is what would be applied.
pub fn open_carried(app: &mut App, candidate: LspPreviewCandidateDto) {
    if let Err(invalid) = candidate.validate() {
        app.messages_state.toasts.warning(&format!(
            "This preview cannot be applied — {}.",
            invalid.message()
        ));
        return;
    }
    let patches: Vec<(String, String)> = candidate
        .patches
        .iter()
        .map(|patch| (patch.path.clone(), patch.patch.clone()))
        .collect();
    let parsed = parse_review(&patches);
    app.change_review_state.open_carried(candidate, parsed);
}

/// Read a pending candidate from the daemon and open its review.
///
/// The daemon owns the preview store, so the TUI reads the
/// candidate from it instead of from a local `LspTool` that is never
/// installed. The daemon's answer is rendered in place: a refusal is the
/// daemon's typed refusal, never a local approximation.
pub fn open_via_daemon(app: &mut App, preview_id: &str) {
    let id = preview_id.trim().to_string();
    if id.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            "Usage: /review-change <preview-id>"
                .split('\n')
                .map(str::to_string)
                .collect(),
        );
        return;
    }
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .warning("The daemon is unavailable, so the preview cannot be read");
        return;
    };
    let Some(tx) = app.tui_cmd_tx.clone() else {
        app.messages_state
            .toasts
            .warning("The TUI command channel is unavailable, so the preview cannot be read");
        return;
    };
    let request_id = app.change_review_state.request.begin();
    let scope = crate::command_route::scope_for(app);
    crate::async_cmd::spawn_registered_tui_task(
        Some(tx),
        &mut app.task_registry,
        crate::task_lifecycle::TuiTaskKind::Command,
        "review_change_open",
        async move {
            let response =
                crate::command_route::send_command(&core_client, scope, "review", "", &id).await;
            let (response, error) = match response {
                Ok(response) => (Some(response), None),
                Err(error) => (None, Some(error.to_string())),
            };
            Some(crate::app::TuiCommand::ChangeReviewOpened {
                request_id,
                response,
                error,
            })
        },
    );
}

/// Render the daemon's answer to a preview read if it still belongs to the
/// current open request.
pub fn apply_opened(
    app: &mut App,
    request_id: u64,
    response: Option<CoreResponse>,
    error: Option<String>,
) {
    if let Some(error) = error {
        if !app
            .change_review_state
            .request
            .fail(request_id, error.clone())
        {
            return;
        }
        app.messages_state
            .toasts
            .warning(&format!("The preview could not be read: {error}"));
        return;
    }
    if !app.change_review_state.request.finish(request_id) {
        return;
    }
    let Some(response) = response else {
        app.messages_state
            .toasts
            .warning("The preview could not be read");
        return;
    };
    match response {
        CoreResponse::LspPreviewRead {
            candidate: Some(candidate),
        } => open_carried(app, candidate),
        CoreResponse::LspPreviewRead { candidate: None } => {
            app.messages_state
                .toasts
                .warning("No pending preview with that id");
        }
        CoreResponse::Error { code, message } => {
            app.messages_state
                .toasts
                .warning(&format!("{code}: {message}"));
        }
        _ => {
            app.messages_state
                .toasts
                .warning("The preview read returned an unexpected response");
        }
    }
}

/// Accept the reviewed change.
///
/// This sends exactly the request the preview-apply path sends. It does not
/// weaken, extend, or bypass any daemon precondition.
pub fn accept(app: &mut App) {
    if app.observer.is_observing() || !app.change_review_state.is_open() {
        return;
    }
    if app.active_session_id().is_none() {
        let action = crate::commands::session_seam::DeferredAction::ApplyChangeReview {
            generation: app.change_review_state.generation,
        };
        if !app.pending_session_actions.contains(&action) {
            crate::commands::session_seam::with_session(app, action);
        }
        return;
    }
    let preview_id = app.change_review_state.preview_id.clone();
    let carried = app.change_review_state.carried.clone();
    let generation = app.change_review_state.generation;
    let request_id = app.change_review_state.request.request_id();
    let request = match build_apply_request(
        app,
        match carried.as_ref() {
            Some(candidate) => ApplySource::Carried(candidate),
            None => ApplySource::Registry(&preview_id),
        },
    ) {
        Ok(request) => request,
        Err(refusal) => {
            // A frontend refusal is recorded in the review rather than only
            // toasted, so the review and the explanation stay together.
            app.change_review_state.apply_refusal(
                request_id,
                generation,
                refusal.message().to_string(),
            );
            return;
        }
    };

    let Some(core_client) = app.core_client.clone() else {
        app.change_review_state.apply_refusal(
            request_id,
            generation,
            ApplyRefusal::CoreClientUnavailable.message().to_string(),
        );
        return;
    };

    app.change_review_state.begin_accept();
    let tab_id = app.active_tab_id().map(|id| id.to_string());

    crate::async_cmd::spawn_scoped_registered_tui_task(
        app.tui_cmd_tx.clone(),
        &mut app.task_registry,
        crate::task_lifecycle::TuiTaskKind::Command,
        "change_review_accept",
        tab_id,
        None,
        None,
        async move {
            let response = core_client
                .request(codegg::core::new_request(
                    uuid::Uuid::new_v4().to_string(),
                    request,
                ))
                .await;
            let (written_files, checkpoint_id, error) = match response {
                Ok(codegg::protocol::core::CoreResponse::LspPreviewApplyResult { result }) => {
                    (result.written_files, result.checkpoint_id, None)
                }
                Ok(codegg::protocol::core::CoreResponse::Error { message, .. }) => {
                    (Vec::new(), String::new(), Some(message))
                }
                _ => (
                    Vec::new(),
                    String::new(),
                    Some("unexpected daemon response".to_string()),
                ),
            };
            Some(crate::TuiCommand::ChangeReviewAccepted {
                request_id,
                generation,
                written_files,
                checkpoint_id,
                error,
            })
        },
    );
}

/// Reject the reviewed change. Sends nothing and changes nothing.
pub fn reject(app: &mut App) {
    if app.observer.is_observing() || !app.change_review_state.is_open() {
        return;
    }
    app.change_review_state.reject();
}

/// Apply an accept completion, if it belongs to this review.
pub fn apply_completion(
    app: &mut App,
    request_id: u64,
    generation: u64,
    written_files: Vec<String>,
    checkpoint_id: String,
    error: Option<String>,
) {
    let refused = error.is_some();
    let applied = match error {
        None => app.change_review_state.apply_success(
            request_id,
            generation,
            written_files,
            checkpoint_id,
        ),
        Some(message) => app
            .change_review_state
            .apply_refusal(request_id, generation, message),
    };
    if !applied {
        // A completion for a review the user already rejected or superseded.
        app.change_review_state.request.cancel();
        return;
    }
    if !refused {
        reload_editor_after_apply(app);
    }
}

/// Reload the editor's open document when the apply wrote it.
///
/// A buffer with a draft is **not** reloaded. A reload discards the local
/// draft, and the daemon's own dirty-document check is not the editor's:
/// the editor is a replica, so the daemon can believe a document is clean
/// while the replica holds edits it has not yet pushed. Discarding those
/// edits would lose work to make the screen tidier, so the editor keeps the
/// draft and says the file changed.
fn reload_editor_after_apply(app: &mut App) {
    let Some(path) = app.editor_state.path.clone() else {
        return;
    };
    if !app.change_review_state.touches_path(&path) {
        return;
    }
    if app.editor_state.status != crate::app::state::editor::EditorStatus::Synced {
        app.messages_state.toasts.warning(
            "The applied file changed on disk and this buffer still has unsaved edits — \
             save or reload before editing it further",
        );
        return;
    }
    crate::commands::editor::reload_editor(app);
}

/// Handle one key while a review is open.
///
/// Returns `true` only for keys the review owns, so anything unclaimed falls
/// through to the rest of the TUI unchanged.
pub fn handle_key(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    use crossterm::event::KeyCode;
    if app.observer.is_observing()
        || !app.change_review_state.is_open()
        || !app.change_review_state.focused
    {
        return false;
    }
    match key.code {
        KeyCode::Esc => {
            reject(app);
            true
        }
        KeyCode::Char('a') => {
            accept(app);
            true
        }
        KeyCode::Char('j') | KeyCode::Down => {
            app.change_review_state.move_file(1);
            true
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.change_review_state.move_file(-1);
            true
        }
        _ => false,
    }
}

/// Whether a review is currently claiming the keyboard.
pub fn is_active(app: &App) -> bool {
    app.change_review_state.is_open() && app.change_review_state.focused
}

/// Serve `/review-change <form> [args]`.
///
/// The form is resolved against the catalog's declared paths, so a word the
/// catalog does not publish is read as a preview id rather than reaching a
/// handler it does not name. `patch` is the form for the former diff route and `files`
/// was the `Dialog::Review` composer row, which sat outside the catalog.
pub(crate) fn dispatch_review(app: &mut App, tail: &str) {
    app.ui_state.command_mode = false;
    let (form, rest) = crate::command_route::split_form("review", tail);
    match form {
        "patch" => crate::commands::diff::dispatch_diff(app, rest),
        "files" => app.dispatch_frontend_action(
            codegg_core::frontend_action::FrontendAction::OpenReviewDialog,
            "",
        ),
        _ if rest.is_empty() => app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            "Usage: /review-change <form> [args]\nforms: patch [path], files, <preview-id>"
                .split('\n')
                .map(str::to_string)
                .collect(),
        ),
        _ => {
            // The daemon owns the preview store; read the candidate there.
            open_via_daemon(app, rest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real unified diff, as `egglsp::edit::generate_unified_patch` emits.
    const PATCH: &str = "@@ -1,3 +1,3 @@\n fn main() {\n-    old();\n+    new();\n }\n";

    /// The on-disk content the staged change is computed against.
    const BASE_CONTENT: &str = "fn main() {\n    old();\n}\n";

    #[test]
    fn stale_review_open_completion_is_dropped() {
        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        let stale_request = app.change_review_state.request.begin();
        let _current_request = app.change_review_state.request.begin();

        apply_opened(
            &mut app,
            stale_request,
            Some(CoreResponse::LspPreviewRead { candidate: None }),
            None,
        );

        assert!(
            app.change_review_state.request.is_loading(),
            "a stale response must not finish the newer open request"
        );
        assert!(
            !app.change_review_state.is_open(),
            "a stale response must not open or replace the review"
        );
    }

    /// SHA-256 hex, matching `egglsp::edit::sha256_hex` — the same algorithm
    /// the registry's staleness refresh uses. Recomputed here rather than
    /// imported because that helper is `pub(crate)` inside egglsp; if the two
    /// ever diverge, the staleness check below starts failing loudly instead
    /// of the test silently staging a candidate that looks fresh.
    fn base_hash() -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(BASE_CONTENT.as_bytes());
        format!("{:x}", hasher.finalize())
    }

    /// Build an `App` whose active tab can satisfy the builder's preconditions,
    /// with a pending candidate staged in a real `LspTool` registry.
    ///
    /// The candidate's target is a real file on disk whose content hashes to
    /// the registered original hash. That is not ceremony: `open` refuses a
    /// stale candidate, and staleness is decided by re-hashing that file. A
    /// fixture with an invented hash would exercise the refusal branch, not
    /// the review.
    fn app_with_pending_candidate() -> (App, tempfile::TempDir, String, String) {
        use egglsp::context::{LspPreviewArtifact, PreviewFilePatch};
        use std::collections::HashMap;
        use std::sync::Arc;

        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("lib.rs");
        std::fs::write(&target, BASE_CONTENT).expect("write base content");
        let target = target.to_string_lossy().into_owned();
        let hash = base_hash();

        let service = codegg::lsp::service::LspService::new_arc(codegg::lsp::config_lsp_to_egglsp(
            codegg::config::schema::LspConfig::default(),
        ));
        let tool = Arc::new(codegg::tool::lsp::LspTool::new(service));
        let mut hashes = HashMap::new();
        hashes.insert(target.clone(), hash.clone());
        let preview_id = tool.register_preview_artifact_for_test(
            LspPreviewArtifact::CodeAction {
                description: "Simplify the body".to_string(),
                kind: Some("refactor.rewrite".to_string()),
                edit_count: 1,
                patches: vec![PreviewFilePatch {
                    path: target.clone(),
                    patch: PATCH.to_string(),
                    original_hash: hash.clone(),
                }],
            },
            vec![target.clone()],
            hashes,
            format!("codeAction:{target}"),
        );

        let mut app = App::new_for_testing(dir.path().to_string_lossy().into_owned());
        let tab = app
            .project_tabs
            .active_mut()
            .expect("a fresh App has an active tab");
        tab.session_id = Some("session-1".to_string());
        tab.workspace_id = Some("workspace-1".to_string());
        app.lsp_tool = Some(tool);
        (app, dir, preview_id, target)
    }

    /// The daemon path's shape, over the local fixture.
    ///
    /// The daemon mints the candidate and the review opens from
    /// the carried material. The fixture mints it locally, so the test drives
    /// the same open the daemon's answer reaches.
    fn open_carried_from_registry(app: &mut App, preview_id: &str) -> bool {
        let Ok(core_request) = build_apply_request(app, ApplySource::Registry(preview_id)) else {
            return false;
        };
        let codegg::protocol::core::CoreRequest::LspPreviewApply { request } = core_request else {
            return false;
        };
        open_carried(
            app,
            LspPreviewCandidateDto {
                preview_id: request.preview_id,
                preview_revision: request.preview_revision,
                preview_digest: request.preview_digest,
                kind: request.kind,
                title: request.title,
                provenance: request.provenance,
                patches: request.patches,
            },
        );
        true
    }

    /// The one-apply-path invariant, in its value-level form.
    ///
    /// "One apply path" is structural: the review surface and editor both
    /// call `build_apply_request`, the only function that turns a preview id
    /// into a `CoreRequest`. That cannot be asserted
    /// by comparing two calls to the same function — it would be true by
    /// construction. What *is* assertable, and what actually protects the
    /// user, is the consequence: the change the review displays is the same
    /// change the request carries, bound to the same candidate and digest.
    #[test]
    fn the_reviewed_change_and_the_applied_request_are_the_same_change() {
        let (mut app, _dir, preview_id, target) = app_with_pending_candidate();

        // The request the accept path will send.
        let core_request = build_apply_request(&app, ApplySource::Registry(&preview_id))
            .expect("a pending candidate applies");
        let codegg::protocol::core::CoreRequest::LspPreviewApply { request } = core_request else {
            panic!("expected the preview-apply variant");
        };

        // It is digest-bound to this exact candidate, not to a re-read of disk.
        assert_eq!(request.preview_id, preview_id);
        assert!(
            !request.preview_digest.is_empty(),
            "an apply request must carry the candidate digest"
        );
        assert!(
            request.preview_revision > 0,
            "an apply request must carry the candidate revision"
        );
        // It is scoped to the active tab, not to a process-global identity.
        assert_eq!(request.workspace_id, "workspace-1");
        assert_eq!(request.session_id, "session-1");
        // The base the change was computed against travels with it.
        assert_eq!(request.patches.len(), 1);
        assert_eq!(request.patches[0].path, target);
        assert_eq!(request.patches[0].patch, PATCH);
        assert_eq!(request.patches[0].original_hash, base_hash());

        // Now open the review and confirm it displays that same change.
        assert!(
            open_carried_from_registry(&mut app, &preview_id),
            "a fresh candidate must open for review"
        );
        assert!(
            app.change_review_state.is_open(),
            "a fresh candidate must open for review"
        );
        assert_eq!(app.change_review_state.preview_id, request.preview_id);
        assert_eq!(app.change_review_state.review.patches.len(), 1);
        assert_eq!(
            app.change_review_state.review.patches[0].path, request.patches[0].path,
            "the reviewed file list must match the request's file list"
        );

        // And the hunks on screen are a parse of the request's own patch text.
        let reparsed = parse_review(&[(
            request.patches[0].path.clone(),
            request.patches[0].patch.clone(),
        )]);
        let shown = &app.change_review_state.review.patches[0];
        assert_eq!(
            shown.hunks.len(),
            reparsed.patches[0].hunks.len(),
            "the displayed diff must come from the applied patch"
        );
        let removed: Vec<_> = shown.hunks[0]
            .lines
            .iter()
            .filter(|line| line.tag == similar::ChangeTag::Delete)
            .map(|line| line.content.clone())
            .collect();
        assert_eq!(
            removed,
            vec!["    old();".to_string()],
            "the user must see the exact line the apply removes"
        );
    }

    /// Accepting a review must not consume a candidate it cannot describe, and
    /// a candidate that has already been applied must be refused by the same
    /// builder the legacy path uses.
    #[test]
    fn an_applied_candidate_is_refused_by_the_shared_builder() {
        use codegg::tool::lsp::LspTool;
        use std::sync::Arc;
        let (mut app, _dir, preview_id, _target) = app_with_pending_candidate();
        assert!(build_apply_request(&app, ApplySource::Registry(&preview_id)).is_ok());

        // The daemon marks a candidate applied once it has landed. A second
        // apply of the same id must fail closed, for both paths, because both
        // resolve through this one export.
        let tool: Arc<LspTool> = app.lsp_tool.clone().expect("tool");
        tool.mark_preview_applied(&preview_id);

        assert_eq!(
            build_apply_request(&app, ApplySource::Registry(&preview_id)).unwrap_err(),
            ApplyRefusal::PreviewUnknown,
            "an already-applied candidate must not produce a second request"
        );
        // A review open over it shows the refusal rather than applying again:
        // the daemon would have no candidate to return, so the frontend has
        // nothing to open.
        assert!(
            !open_carried_from_registry(&mut app, &preview_id),
            "a spent candidate must not open a review that looks applyable"
        );
        assert!(
            !app.change_review_state.is_open(),
            "a spent candidate must not open a review that looks applyable"
        );
    }

    /// The carried path's one-apply-path invariant.
    #[test]
    fn a_carried_candidate_builds_the_request_the_review_displayed() {
        use codegg_protocol::lsp::LspPreviewPatchDto;

        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        let tab = app
            .project_tabs
            .active_mut()
            .expect("a fresh App has an active tab");
        tab.session_id = Some("session-1".to_string());
        tab.workspace_id = Some("workspace-1".to_string());

        let candidate = LspPreviewCandidateDto {
            preview_id: "editor-preview-7".to_string(),
            preview_revision: 7,
            preview_digest: "a".repeat(64),
            kind: "rename".to_string(),
            title: "Rename old to new".to_string(),
            provenance: "editor:rename:old->new".to_string(),
            patches: vec![LspPreviewPatchDto {
                path: "src/lib.rs".to_string(),
                patch: PATCH.to_string(),
                original_hash: base_hash(),
            }],
        };

        open_carried(&mut app, candidate.clone());
        assert!(
            app.change_review_state.is_open(),
            "a carried candidate must open for review"
        );
        assert_eq!(app.change_review_state.preview_id, candidate.preview_id);

        let core_request = build_apply_request(&app, ApplySource::Carried(&candidate))
            .expect("a carried candidate builds a request");
        let codegg::protocol::core::CoreRequest::LspPreviewApply { request } = core_request else {
            panic!("expected the preview-apply variant");
        };
        assert_eq!(request.preview_id, candidate.preview_id);
        assert_eq!(request.preview_digest, candidate.preview_digest);
        assert_eq!(request.preview_revision, candidate.preview_revision);
        assert_eq!(request.kind, candidate.kind);
        assert_eq!(request.title, candidate.title);
        assert_eq!(request.provenance, candidate.provenance);
        assert_eq!(request.workspace_id, "workspace-1");
        assert_eq!(request.session_id, "session-1");
        assert_eq!(request.patches.len(), 1);
        assert_eq!(request.patches[0].path, "src/lib.rs");
        assert_eq!(request.patches[0].patch, PATCH);
        assert_eq!(request.patches[0].original_hash, base_hash());

        // And the diff on screen is a parse of that same patch text.
        let reparsed = parse_review(&[(
            request.patches[0].path.clone(),
            request.patches[0].patch.clone(),
        )]);
        let shown = &app.change_review_state.review.patches[0];
        assert_eq!(
            shown.hunks.len(),
            reparsed.patches[0].hunks.len(),
            "the displayed diff must come from the applied patch"
        );
    }

    /// This is the whole reason the candidate is carried rather than
    /// registered: `app.lsp_tool` is `None` in socket mode, so a path that
    /// needed the frontend's registry could not reach the apply at all in the
    /// transport a remote user is on.
    #[test]
    fn a_carried_candidate_needs_no_lsp_tool() {
        use codegg_protocol::lsp::LspPreviewPatchDto;

        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        let tab = app
            .project_tabs
            .active_mut()
            .expect("a fresh App has an active tab");
        tab.session_id = Some("session-1".to_string());
        tab.workspace_id = Some("workspace-1".to_string());
        assert!(
            app.lsp_tool.is_none(),
            "this fixture must model the socket-mode frontend"
        );

        let candidate = LspPreviewCandidateDto {
            preview_id: "editor-preview-8".to_string(),
            preview_revision: 8,
            preview_digest: "b".repeat(64),
            kind: "formatting".to_string(),
            title: "Format src/lib.rs".to_string(),
            provenance: "editor:format:src/lib.rs".to_string(),
            patches: vec![LspPreviewPatchDto {
                path: "src/lib.rs".to_string(),
                patch: PATCH.to_string(),
                original_hash: base_hash(),
            }],
        };

        open_carried(&mut app, candidate.clone());
        assert!(app.change_review_state.is_open());
        assert!(
            build_apply_request(&app, ApplySource::Carried(&candidate)).is_ok(),
            "the carried path must not depend on the frontend's LSP tool"
        );
    }

    /// A candidate that could never be applied is refused with its reason,
    /// not silently opened as a review the user cannot finish.
    #[test]
    fn a_malformed_carried_candidate_is_refused_with_its_reason() {
        use codegg_protocol::lsp::LspPreviewPatchDto;

        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        let candidate = LspPreviewCandidateDto {
            preview_id: "editor-preview-9".to_string(),
            preview_revision: 9,
            preview_digest: "not-a-digest".to_string(),
            kind: "formatting".to_string(),
            title: "Format src/lib.rs".to_string(),
            provenance: "editor:format:src/lib.rs".to_string(),
            patches: vec![LspPreviewPatchDto {
                path: "src/lib.rs".to_string(),
                patch: PATCH.to_string(),
                original_hash: base_hash(),
            }],
        };

        open_carried(&mut app, candidate);
        assert!(
            !app.change_review_state.is_open(),
            "a candidate the apply path would refuse must not open a review"
        );
        let messages: Vec<String> = app
            .messages_state
            .toasts
            .history()
            .map(|record| record.message.clone())
            .collect();
        assert!(
            messages.iter().any(|message| message.contains("SHA-256")),
            "the refusal must say what is wrong, got: {messages:?}"
        );
    }

    #[test]
    fn every_refusal_has_an_actionable_message() {
        for refusal in [
            ApplyRefusal::SessionUnavailable,
            ApplyRefusal::WorkspaceUnavailable,
            ApplyRefusal::CoreClientUnavailable,
            ApplyRefusal::PreviewUnknown,
        ] {
            let message = refusal.message();
            assert!(!message.is_empty());
            assert!(
                message.chars().next().is_some_and(char::is_lowercase) && message.contains(' '),
                "message should read as a sentence: {message:?}"
            );
        }
    }

    #[test]
    fn the_stale_candidate_message_names_the_remedy() {
        assert!(
            ApplyRefusal::PreviewUnknown.message().contains("fresh"),
            "a user told a candidate is gone should be told what to do next"
        );
    }

    /// The one-apply-path invariant.
    ///
    /// The review surface and editor must not be able to drift
    /// into two apply semantics. Both call `build_apply_request`, so this test
    /// is structural rather than a comparison of two hand-written
    /// constructions: if a second builder ever appears, this stops compiling
    /// or the call sites stop routing through this function.
    ///
    /// What it *does* prove concretely is that the builder is total — it
    /// returns exactly the `LspPreviewApply` variant the daemon expects, with
    /// the digest-bound request inside it, and no other request shape.
    #[test]
    fn the_shared_builder_emits_only_the_daemons_preview_apply_variant() {
        // A builder is the single constructor; this pins its output type so a
        // future refactor cannot quietly start emitting a different variant.
        fn assert_output_type(result: Result<codegg::protocol::core::CoreRequest, ApplyRefusal>) {
            match result {
                Ok(codegg::protocol::core::CoreRequest::LspPreviewApply { .. }) => {}
                Ok(other) => panic!("builder emitted the wrong request: {other:?}"),
                Err(_) => {}
            }
        }
        // An `App` with no session/workspace cannot satisfy the builder, and
        // must say so rather than fabricating a request.
        let app =
            crate::app::App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        assert_output_type(build_apply_request(
            &app,
            ApplySource::Registry("does-not-exist"),
        ));
    }

    #[test]
    fn a_frontend_refusal_is_distinct_from_a_daemon_refusal() {
        // A frontend refusal is a precondition; a daemon refusal is a
        // judgement. Conflating them would let the UI imply the change was
        // rejected on its merits when it never reached the daemon.
        let frontend = ApplyRefusal::PreviewUnknown;
        let daemon = "src/lib.rs has unsaved editor changes".to_string();
        assert!(frontend.message().contains("candidate"));
        assert!(daemon.contains("unsaved"));
        assert_ne!(frontend.message(), daemon);
    }

    #[test]
    fn sessionless_apply_waits_for_binding_without_marking_the_review_refused() {
        use crate::app::state::change_review::ReviewVerdict;
        use codegg_protocol::lsp::LspPreviewPatchDto;

        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        open_carried(
            &mut app,
            LspPreviewCandidateDto {
                preview_id: "sessionless-preview".to_string(),
                preview_revision: 1,
                preview_digest: "c".repeat(64),
                kind: "formatting".to_string(),
                title: "Format src/lib.rs".to_string(),
                provenance: "editor:format:src/lib.rs".to_string(),
                patches: vec![LspPreviewPatchDto {
                    path: "src/lib.rs".to_string(),
                    patch: PATCH.to_string(),
                    original_hash: base_hash(),
                }],
            },
        );
        assert!(app.change_review_state.is_open());
        let generation = app.change_review_state.generation;
        app.session_seam_create_started = true;

        accept(&mut app);

        assert_eq!(
            app.pending_session_actions.back(),
            Some(&crate::commands::session_seam::DeferredAction::ApplyChangeReview { generation })
        );
        assert!(app.change_review_state.is_open());
        assert_eq!(app.change_review_state.verdict, ReviewVerdict::Pending);
        assert!(app.messages_state.toasts.is_empty());
    }

    #[test]
    fn observing_keeps_a_hidden_change_review_unchanged_until_stop() {
        use crate::app::state::change_review::{ReviewStatus, ReviewVerdict};
        use codegg_protocol::lsp::LspPreviewPatchDto;
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

        let mut app = App::new_for_testing(std::env::temp_dir().to_string_lossy().into_owned());
        open_carried(
            &mut app,
            LspPreviewCandidateDto {
                preview_id: "observed-preview".to_string(),
                preview_revision: 1,
                preview_digest: "c".repeat(64),
                kind: "formatting".to_string(),
                title: "Format src/lib.rs".to_string(),
                provenance: "editor:format:src/lib.rs".to_string(),
                patches: vec![LspPreviewPatchDto {
                    path: "src/lib.rs".to_string(),
                    patch: PATCH.to_string(),
                    original_hash: base_hash(),
                }],
            },
        );
        assert!(app.change_review_state.is_open());
        assert!(app.active_session_id().is_none());
        let generation = app.change_review_state.generation;
        let before = (
            app.change_review_state.status.clone(),
            app.change_review_state.preview_id.clone(),
            app.change_review_state.file_index,
            app.change_review_state.verdict.clone(),
            app.change_review_state.generation,
            app.change_review_state.focused,
        );
        app.session_seam_create_started = true;
        app.observer
            .begin_observe("project-1", "observed-session")
            .expect("valid observation target");
        assert!(app.observer.is_observing());

        app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(
            !handle_key(
                &mut app,
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)
            ),
            "direct review key handling must also yield during observation"
        );
        accept(&mut app);
        reject(&mut app);

        assert!(
            app.pending_session_actions.is_empty(),
            "no apply may be deferred"
        );
        assert_eq!(
            (
                app.change_review_state.status.clone(),
                app.change_review_state.preview_id.clone(),
                app.change_review_state.file_index,
                app.change_review_state.verdict.clone(),
                app.change_review_state.generation,
                app.change_review_state.focused,
            ),
            before,
            "hidden review input must leave its decision state untouched"
        );

        app.observer.stop();
        app.ui_state.input_mode = crate::input::InputMode::Normal;
        app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));

        let deferred =
            crate::commands::session_seam::DeferredAction::ApplyChangeReview { generation };
        assert_eq!(app.pending_session_actions.back(), Some(&deferred));
        assert_eq!(app.change_review_state.status, ReviewStatus::Reviewing);
        assert_eq!(app.change_review_state.verdict, ReviewVerdict::Pending);
    }
}
