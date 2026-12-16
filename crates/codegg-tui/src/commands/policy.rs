//! Runtime-policy (approval/sandbox)Runtime-policy (approval/sandbox) TUI commands.
//!
//! The TUI is never the source of security truth: every read goes through
//! the daemon-owned `ApprovalPreferenceGet` / `ExecutionPolicyGet`
//! contract and every mutation through `RuntimePolicySet`. The cached
//! view below is built exclusively from daemon DTOs; a failed update
//! leaves the previous effective policy cached and reports the error.
//!
//! FullHost confirmation is bound to the preference revision the user
//! confirmed (CAS `expected_revision`), never a permanent bypass token:
//! cancelling the dialog changes nothing, and a concurrent mode change
//! from another frontend fails the update with `preference_conflict`
//! instead of last-write-wins.
//!
//! Concurrency follows the `start_*/apply_*` pair pattern: every `start_*`
//! bumps the request generation and the matching `apply_*` drops stale
//! completions.

use codegg_core::approval::{ApprovalMode, NetworkIntent, SandboxProfile};

use crate::app::App;
use crate::app::Dialog;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::commands::close_command_mode;
use crate::components::dialogs::policy_selector::{PolicySelectorDialog, PolicySelectorKind};
use crate::task_lifecycle::TuiTaskKind;
use codegg::policy_surface::{
    format_policy_detail, format_restore_summary, warning_for, EffectivePolicyView,
};
use codegg::protocol::core::{
    CoreRequest, CoreResponse, ExecutionPolicySnapshotDto, RuntimePreferenceDto,
};

/// Why a snapshot was requested. Controls completion verbosity: startup
/// announces the restored preference once, selector flows show detail,
/// post-update refreshes stay quiet (the update toast already spoke).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicySnapshotReason {
    StartupRestore,
    SelectorRefresh,
    AfterUpdate,
}

/// A confirmed-but-not-yet-applied policy change awaiting explicit
/// confirmation dialog(s). Bound to the revision the user saw so the
/// daemon CAS rejects concurrent changes from other frontends.
#[derive(Debug, Clone)]
pub struct PendingPolicyConfirm {
    pub approval_mode: Option<String>,
    pub sandbox_profile: Option<String>,
    pub expected_revision: Option<u64>,
    pub confirmations_done: u8,
    pub confirmations_required: u8,
    pub warning_title: String,
    pub warning_body: String,
}

/// Frontend-local cache of the daemon-resolved effective policy. Display
/// only; authority stays daemon-side.
#[derive(Debug, Default)]
pub struct PolicyUiState {
    pub request: crate::app::state::AsyncUiRequestState,
    pub cached: Option<EffectivePolicyView>,
    /// Last-used model preference as daemon state (connection, model).
    /// Displayed alongside the policy; the TUI manifest hint never
    /// overrides it.
    pub cached_model: Option<(Option<String>, Option<String>)>,
    /// Startup restore announced once; later refreshes stay quiet unless
    /// the operator asked (`/policy`) or an update just landed.
    pub restore_announced: bool,
}

impl PolicyUiState {
    /// One-line status-bar rendering of the cached effective state.
    ///
    /// The compact spelling, not the diagnostics one: a footer column says the
    /// two facts a user acts on, and `/policy`'s detail view still names every
    /// field. Both the row and the `/policy` toast read this formatter, so there
    /// is one producer and no second spelling to drift.
    pub fn status_line(&self) -> Option<String> {
        self.cached.as_ref().map(compact_policy_line)
    }
}

/// The compact one-line policy: `<mode> · <profile>`, plus the markers that
/// mean the effective state is not the requested one.
///
/// The profile's wire spelling is snake_case; the row reads hyphenated, so the
/// enum's own name is the source and only its separator changes.
pub fn compact_policy_line(view: &EffectivePolicyView) -> String {
    let mut line = String::new();
    line.push_str(view.effective_mode.as_str());
    if view.requested_mode != view.effective_mode {
        line.push_str(" (narrowed)");
    }
    line.push_str(" · ");
    line.push_str(&view.effective_profile.as_str().replace('_', "-"));
    if view.requested_profile != view.effective_profile {
        line.push_str(" (narrowed)");
    }
    // The restrictive network intent is the one a reader must not have to ask
    // for: the default is unrestricted, so its absence is the common case and
    // its presence is the fact worth the columns.
    if view.effective_network_intent == NetworkIntent::OfflineRequired {
        line.push_str(" · offline");
    }
    if view.effective_profile == SandboxProfile::FullHost {
        line.push_str(" (no containment)");
    }
    if view.effective_mode == ApprovalMode::Automatic && !view.reviewer_available {
        line.push_str(" (reviewer unavailable)");
    }
    line
}

/// Build the frontend-neutral view from daemon DTOs. Unknown wire names
/// degrade conservatively to the built-in defaults for display; the
/// daemon remains authoritative and the next refresh corrects the cache.
pub(crate) fn view_from_dtos(
    preference: &RuntimePreferenceDto,
    snapshot: &ExecutionPolicySnapshotDto,
) -> EffectivePolicyView {
    let requested_mode = ApprovalMode::parse(preference.approval_mode.as_str()).unwrap_or_default();
    let requested_profile =
        SandboxProfile::parse(preference.sandbox_profile.as_str()).unwrap_or_default();
    let requested_network_intent = network_intent_from_dto(preference.network_intent);
    let effective_mode = ApprovalMode::parse(snapshot.approval_mode.as_str()).unwrap_or_default();
    let effective_profile =
        SandboxProfile::parse(snapshot.sandbox_profile.as_str()).unwrap_or_default();
    let effective_network_intent = network_intent_from_dto(snapshot.network_intent);
    let enforcement_summary = snapshot
        .sandbox_enforcement
        .as_ref()
        .map(|enforcement| enforcement.summary.clone())
        .unwrap_or_default();
    EffectivePolicyView {
        requested_mode,
        effective_mode,
        requested_profile,
        effective_profile,
        requested_network_intent,
        effective_network_intent,
        enforcement_summary,
        reviewer_available: snapshot.reviewer_available,
        reviewer_detail: snapshot.reviewer_detail.clone(),
        revision: Some(preference.revision),
    }
}

fn network_intent_from_dto(intent: codegg::protocol::core::NetworkIntentDto) -> NetworkIntent {
    match intent {
        codegg::protocol::core::NetworkIntentDto::LegacyUnrestricted => {
            NetworkIntent::LegacyUnrestricted
        }
        codegg::protocol::core::NetworkIntentDto::OfflineRequired => NetworkIntent::OfflineRequired,
    }
}

/// Kick off an `ApprovalPreferenceGet` + `ExecutionPolicyGet` round-trip.
/// The completion lands as `TuiCommand::PolicySnapshotLoaded`; stale
/// completions are dropped on apply.
pub(crate) fn start_snapshot_refresh(app: &mut App, reason: PolicySnapshotReason) {
    let Some(core_client) = app.core_client.clone() else {
        if matches!(reason, PolicySnapshotReason::StartupRestore) {
            app.messages_state
                .toasts
                .warning("Runtime policy restore unavailable: no core connection");
        }
        return;
    };
    let request_id = app.policy_ui.request.begin();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect. The approval preference and the
    // effective policy are two catalog commands, so they are executed as
    // two `command.execute` requests. The scope names the session the
    // reading is made in; neither row reads a session out of it.
    let scope = crate::command_route::scope_for(app);
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "policy_snapshot",
        async move {
            let preference = match crate::command_route::send_command(
                &core_client,
                scope.clone(),
                "approval",
                "",
                "",
            )
            .await
            {
                Ok(CoreResponse::ApprovalPreference { preference }) => Some(preference),
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::PolicySnapshotLoaded {
                        request_id,
                        reason,
                        preference: None,
                        snapshot: None,
                        error: Some(format!(
                            "Policy preference read failed ({}): {}",
                            code, message
                        )),
                    });
                }
                // A refusal that never reached the effect arrives as the
                // command execution's own result; the code and the reason
                // are recovered from it so the text a user reads does not
                // change.
                Ok(CoreResponse::CommandExecute { result }) => {
                    let (code, message) = crate::command_route::refusal_parts(&result);
                    return Some(TuiCommand::PolicySnapshotLoaded {
                        request_id,
                        reason,
                        preference: None,
                        snapshot: None,
                        error: Some(format!(
                            "Policy preference read failed ({}): {}",
                            code, message
                        )),
                    });
                }
                Ok(_) => {
                    return Some(TuiCommand::PolicySnapshotLoaded {
                        request_id,
                        reason,
                        preference: None,
                        snapshot: None,
                        error: Some(
                            "Policy preference read got an unexpected response".to_string(),
                        ),
                    });
                }
                Err(e) => {
                    return Some(TuiCommand::PolicySnapshotLoaded {
                        request_id,
                        reason,
                        preference: None,
                        snapshot: None,
                        error: Some(format!("Policy preference request failed: {}", e)),
                    });
                }
            };
            match crate::command_route::send_command(&core_client, scope, "policy", "", "").await {
                Ok(CoreResponse::ExecutionPolicy { snapshot }) => {
                    Some(TuiCommand::PolicySnapshotLoaded {
                        request_id,
                        reason,
                        preference,
                        snapshot: Some(snapshot),
                        error: None,
                    })
                }
                Ok(CoreResponse::Error { code, message }) => {
                    Some(TuiCommand::PolicySnapshotLoaded {
                        request_id,
                        reason,
                        preference: None,
                        snapshot: None,
                        error: Some(format!(
                            "Effective policy read failed ({}): {}",
                            code, message
                        )),
                    })
                }
                Ok(CoreResponse::CommandExecute { result }) => {
                    let (code, message) = crate::command_route::refusal_parts(&result);
                    Some(TuiCommand::PolicySnapshotLoaded {
                        request_id,
                        reason,
                        preference: None,
                        snapshot: None,
                        error: Some(format!(
                            "Effective policy read failed ({}): {}",
                            code, message
                        )),
                    })
                }
                Ok(_) => Some(TuiCommand::PolicySnapshotLoaded {
                    request_id,
                    reason,
                    preference: None,
                    snapshot: None,
                    error: Some("Effective policy read got an unexpected response".to_string()),
                }),
                Err(e) => Some(TuiCommand::PolicySnapshotLoaded {
                    request_id,
                    reason,
                    preference: None,
                    snapshot: None,
                    error: Some(format!("Effective policy request failed: {}", e)),
                }),
            }
        },
    );
}

/// Apply a `PolicySnapshotLoaded` completion. Drops stale completions.
pub(crate) fn apply_snapshot_loaded(
    app: &mut App,
    request_id: u64,
    reason: PolicySnapshotReason,
    preference: Option<RuntimePreferenceDto>,
    snapshot: Option<ExecutionPolicySnapshotDto>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if app.policy_ui.request.fail(request_id, err.clone()) {
            app.messages_state
                .toasts
                .error(&format!("Runtime policy: {}", err));
        }
        return;
    }
    let (Some(preference), Some(snapshot)) = (preference, snapshot) else {
        if app.policy_ui.request.fail(
            request_id,
            "policy snapshot missing daemon payload".to_string(),
        ) {
            app.messages_state
                .toasts
                .error("Runtime policy: daemon returned no policy payload");
        }
        return;
    };
    if !app.policy_ui.request.finish(request_id) {
        return;
    }
    let mut view = view_from_dtos(&preference, &snapshot);
    view.revision = Some(app.adopt_runtime_preference_revision(preference.revision));
    app.policy_ui.cached_model = Some((
        preference.last_provider_connection_id.clone(),
        preference.last_model_id.clone(),
    ));
    app.policy_ui.cached = Some(view.clone());
    match reason {
        PolicySnapshotReason::StartupRestore => {
            if app.policy_ui.restore_announced {
                return;
            }
            app.policy_ui.restore_announced = true;
            let mut fallbacks = Vec::new();
            if view.requested_mode != view.effective_mode
                || view.requested_profile != view.effective_profile
            {
                fallbacks.push(
                    "stored preference was narrowed by a project or administrator ceiling"
                        .to_string(),
                );
            }
            let summary = format_restore_summary(&view, &fallbacks);
            let summary = match &app.policy_ui.cached_model {
                Some((Some(connection), Some(model))) => format!(
                    "{} Last model preference (daemon state): {}/{}",
                    summary, connection, model
                ),
                Some(_) => format!("{} No last-used model preference stored.", summary),
                None => summary,
            };
            tracing::info!(
                target: "codegg::tui::policy",
                summary = %summary,
                "restored runtime policy at startup"
            );
        }
        PolicySnapshotReason::SelectorRefresh => {
            app.open_info_dialog(
                crate::components::dialogs::info::InfoType::Control,
                format_policy_detail(&view),
            );
        }
        PolicySnapshotReason::AfterUpdate => {}
    }
}

/// Open the `/approval` / `/sandbox` fast-select.
///
/// Bare `/approval` previously only printed the cached status line, which
/// left `yolo` reachable solely by remembering `/approval yolo`. The
/// selector makes the strong option visible *and* requires a deliberate
/// keystroke, which is the property the argument form also had.
///
/// The cursor is seeded from the daemon-resolved effective value so Enter is
/// a re-affirmation rather than a silent change, and committing a row hands
/// off to [`request_policy_change`] — the warning matrix, the FullHost/Yolo
/// double confirmation, and the revision CAS all still run.
pub fn open_policy_selector(app: &mut App, kind: PolicySelectorKind) {
    // Deliberately not gated on `core_client`. Refusing to open the box when
    // the core connection is down is what made `/approval` feel broken in the
    // first place; the selector is a pure view over cached state, and an
    // unreachable daemon surfaces as a clear toast from `start_policy_update`
    // at commit time instead of a dead keystroke here.
    let current = app.policy_ui.cached.as_ref().map(|view| match kind {
        PolicySelectorKind::Approval => view.effective_mode.as_str(),
        PolicySelectorKind::Sandbox => view.effective_profile.as_str(),
    });
    app.dialog_state.policy_selector = Some(PolicySelectorDialog::new(
        kind,
        current,
        std::sync::Arc::clone(&app.ui_state.theme),
    ));
    app.open_dialog(Dialog::PolicySelector);
}

/// Apply a selector commit. Returns the parsed target so the caller can hand
/// it straight to [`request_policy_change`]; `None` when neither axis parsed
/// (a malformed wire value must not silently become "no change, no
/// feedback").
pub(crate) fn resolve_policy_selection(
    app: &mut App,
    approval_mode: Option<String>,
    sandbox_profile: Option<String>,
) -> Option<(Option<ApprovalMode>, Option<SandboxProfile>)> {
    app.dialog_state.policy_selector = None;
    app.close_dialog();
    let mode = approval_mode.as_deref().and_then(ApprovalMode::parse);
    let profile = sandbox_profile.as_deref().and_then(SandboxProfile::parse);
    if mode.is_none() && profile.is_none() {
        app.messages_state
            .toasts
            .warning("Runtime policy unchanged: unrecognised selection");
        return None;
    }
    Some((mode, profile))
}

/// Entry point for `/approval [mode]` and `/sandbox [profile]` with an
/// explicit target. With `None` (bare command) the cached state is shown
/// and a refresh is kicked off. With a target the warning matrix decides
/// whether the update applies immediately or needs explicit confirmation.
pub(crate) fn request_policy_change(
    app: &mut App,
    approval_mode: Option<ApprovalMode>,
    sandbox_profile: Option<SandboxProfile>,
) {
    if approval_mode.is_none() && sandbox_profile.is_none() {
        // The cached state is already visible in the status bar; refresh it.
        start_snapshot_refresh(app, PolicySnapshotReason::SelectorRefresh);
        return;
    }
    let target_mode = approval_mode.unwrap_or_else(|| {
        app.policy_ui
            .cached
            .as_ref()
            .map(|view| view.effective_mode)
            .unwrap_or_default()
    });
    let target_profile = sandbox_profile.unwrap_or_else(|| {
        app.policy_ui
            .cached
            .as_ref()
            .map(|view| view.effective_profile)
            .unwrap_or_default()
    });
    let warning = warning_for(target_mode, target_profile);
    let expected_revision = app.policy_ui.cached.as_ref().and_then(|view| view.revision);
    if warning.confirmations_required == 0 {
        start_policy_update(
            app,
            approval_mode.map(|mode| mode.as_str().to_string()),
            sandbox_profile.map(|profile| profile.as_str().to_string()),
            expected_revision,
        );
        return;
    }
    app.dialog_state.pending_policy_confirm = Some(PendingPolicyConfirm {
        approval_mode: approval_mode.map(|mode| mode.as_str().to_string()),
        sandbox_profile: sandbox_profile.map(|profile| profile.as_str().to_string()),
        expected_revision,
        confirmations_done: 0,
        confirmations_required: warning.confirmations_required,
        warning_title: warning.title.clone(),
        warning_body: warning.body.join("\n"),
    });
    open_policy_confirm_dialog(
        app,
        &warning.title,
        &warning.body.join("\n"),
        1,
        warning.confirmations_required,
    );
}

fn open_policy_confirm_dialog(app: &mut App, title: &str, body: &str, step: u8, of: u8) {
    let title = if of > 1 {
        format!("{title} (confirmation {step} of {of})")
    } else {
        title.to_string()
    };
    app.push_dialog(
        crate::app::Dialog::Confirm,
        Box::new(crate::components::dialogs::confirm::ConfirmDialog::new(
            title,
            body.to_string(),
        )),
    );
}

/// Apply a `ConfirmResult` for a pending policy change. Returns `true`
/// when the message was consumed by the policy flow.
pub(crate) fn apply_policy_confirm_result(app: &mut App, confirmed: bool) -> bool {
    let Some(pending) = app.dialog_state.pending_policy_confirm.take() else {
        return false;
    };
    if !confirmed {
        // Cancelling a mode-change dialog changes nothing.
        return true;
    }
    let done = pending.confirmations_done + 1;
    if done < pending.confirmations_required {
        app.dialog_state.pending_policy_confirm = Some(PendingPolicyConfirm {
            confirmations_done: done,
            ..pending.clone()
        });
        // The strongest combination (Yolo + FullHost) requires a second
        // explicit confirmation after the first.
        open_policy_confirm_dialog(
            app,
            "Confirm again: Yolo with full host access",
            &pending.warning_body,
            done + 1,
            pending.confirmations_required,
        );
        return true;
    }
    start_policy_update(
        app,
        pending.approval_mode,
        pending.sandbox_profile,
        pending.expected_revision,
    );
    true
}

/// Issue a `RuntimePolicySet` for the confirmed values, then refresh the
/// effective snapshot in the same task. The completion lands as
/// `TuiCommand::PolicyUpdateFinished`.
pub(crate) fn start_policy_update(
    app: &mut App,
    approval_mode: Option<String>,
    sandbox_profile: Option<String>,
    expected_revision: Option<u64>,
) {
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("Runtime policy update unavailable: no core connection");
        return;
    };
    let request_id = app.policy_ui.request.begin();
    let tx = app.tui_cmd_tx.clone();
    // The refresh is the catalog's `policy` command.
    let scope = crate::command_route::scope_for(app);
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "policy_update",
        async move {
            let preference = match core_client
                .request(codegg::core::new_request(
                    format!("policy-set-{}", uuid::Uuid::new_v4()),
                    CoreRequest::RuntimePolicySet {
                        approval_mode,
                        sandbox_profile,
                        expected_revision,
                    },
                ))
                .await
            {
                Ok(CoreResponse::ApprovalPreference { preference }) => preference,
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: None,
                        snapshot: None,
                        error: Some(policy_update_error_hint(&code, &message)),
                    });
                }
                Ok(_) => {
                    return Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: None,
                        snapshot: None,
                        error: Some("Policy update got an unexpected response".to_string()),
                    });
                }
                Err(e) => {
                    return Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: None,
                        snapshot: None,
                        error: Some(format!("Policy update request failed: {}", e)),
                    });
                }
            };
            // The set response carries the new revision; refresh the
            // effective snapshot (enforcement + reviewer availability)
            // so the cache never shows a request as enforcement truth.
            //
            // The refresh is the catalog's `policy` command.
            match crate::command_route::send_command(&core_client, scope, "policy", "", "").await {
                Ok(CoreResponse::ExecutionPolicy { snapshot }) => {
                    Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: Some(preference),
                        snapshot: Some(snapshot),
                        error: None,
                    })
                }
                // The preference landed; only the refresh failed. Report
                // the preference and let the next snapshot fill in the
                // enforcement detail.
                Ok(_) | Err(_) => Some(TuiCommand::PolicyUpdateFinished {
                    request_id,
                    preference: Some(preference),
                    snapshot: None,
                    error: None,
                }),
            }
        },
    );
}

pub(crate) fn request_network_intent_change(app: &mut App, intent: NetworkIntent) {
    let expected_revision = app.policy_ui.cached.as_ref().and_then(|view| view.revision);
    let Some(core_client) = app.core_client.clone() else {
        app.messages_state
            .toasts
            .error("Network policy update unavailable: no core connection");
        return;
    };
    // The daemon owns the effect. The intent travels as the
    // command's argument and the revision the caller holds as its second
    // token, so the compare-and-swap the policy read published survives
    // the migration.
    let argument = match expected_revision {
        Some(revision) => format!("{} {}", intent.as_str(), revision),
        None => intent.as_str().to_owned(),
    };
    let scope = crate::command_route::scope_for(app);
    let request_id = app.policy_ui.request.begin();
    let tx = app.tui_cmd_tx.clone();
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "network_intent_update",
        async move {
            let preference = match crate::command_route::send_command(
                &core_client,
                scope.clone(),
                "network",
                "",
                &argument,
            )
            .await
            {
                Ok(CoreResponse::ApprovalPreference { preference }) => preference,
                Ok(CoreResponse::Error { code, message }) => {
                    return Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: None,
                        snapshot: None,
                        error: Some(policy_update_error_hint(&code, &message)),
                    });
                }
                // A refusal that never reached the effect arrives as the
                // command execution's own result.
                Ok(CoreResponse::CommandExecute { result }) => {
                    let (code, message) = crate::command_route::refusal_parts(&result);
                    return Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: None,
                        snapshot: None,
                        error: Some(policy_update_error_hint(&code, &message)),
                    });
                }
                Ok(_) => {
                    return Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: None,
                        snapshot: None,
                        error: Some("Network policy update got an unexpected response".into()),
                    });
                }
                Err(error) => {
                    return Some(TuiCommand::PolicyUpdateFinished {
                        request_id,
                        preference: None,
                        snapshot: None,
                        error: Some(format!("Network policy update failed: {error}")),
                    });
                }
            };
            let snapshot =
                match crate::command_route::send_command(&core_client, scope, "policy", "", "")
                    .await
                {
                    Ok(CoreResponse::ExecutionPolicy { snapshot }) => Some(snapshot),
                    _ => None,
                };
            Some(TuiCommand::PolicyUpdateFinished {
                request_id,
                preference: Some(preference),
                snapshot,
                error: None,
            })
        },
    );
}

/// Apply a `PolicyUpdateFinished` completion. Failed updates leave the
/// previous effective policy cached and report the error; the cache is
/// only replaced by daemon-confirmed state.
pub(crate) fn apply_policy_updated(
    app: &mut App,
    request_id: u64,
    preference: Option<RuntimePreferenceDto>,
    snapshot: Option<ExecutionPolicySnapshotDto>,
    error: Option<String>,
) {
    if let Some(err) = error {
        if app.policy_ui.request.fail(request_id, err.clone()) {
            app.messages_state
                .toasts
                .error(&format!("Runtime policy: {}", err));
        }
        return;
    }
    let Some(preference) = preference else {
        if app.policy_ui.request.fail(
            request_id,
            "policy update missing daemon payload".to_string(),
        ) {
            app.messages_state
                .toasts
                .error("Runtime policy: daemon returned no policy payload");
        }
        return;
    };
    if !app.policy_ui.request.finish(request_id) {
        return;
    }
    // Prefer the refreshed effective snapshot; fall back to rendering the
    // confirmed preference with unknown enforcement (marked as such).
    let adopted_revision = app.adopt_runtime_preference_revision(preference.revision);
    let mut view = match snapshot {
        Some(ref snapshot) => view_from_dtos(&preference, snapshot),
        None => EffectivePolicyView {
            requested_mode: ApprovalMode::parse(preference.approval_mode.as_str())
                .unwrap_or_default(),
            effective_mode: ApprovalMode::parse(preference.approval_mode.as_str())
                .unwrap_or_default(),
            requested_profile: SandboxProfile::parse(preference.sandbox_profile.as_str())
                .unwrap_or_default(),
            effective_profile: SandboxProfile::parse(preference.sandbox_profile.as_str())
                .unwrap_or_default(),
            requested_network_intent: network_intent_from_dto(preference.network_intent),
            effective_network_intent: network_intent_from_dto(preference.network_intent),
            enforcement_summary: String::new(),
            reviewer_available: false,
            reviewer_detail: "effective snapshot refresh pending".to_string(),
            revision: Some(adopted_revision),
        },
    };
    view.revision = Some(adopted_revision);
    app.policy_ui.cached_model = Some((
        preference.last_provider_connection_id.clone(),
        preference.last_model_id.clone(),
    ));
    app.policy_ui.cached = Some(view.clone());
    // A live change to Automatic/Yolo re-evaluates pending daemon waits; a
    // dialog for one of those waits is no longer answerable. Automatic will
    // re-publish if the reviewer defers to the human.
    app.dismiss_pending_permissions_for_live_policy(view.effective_mode);
    let line = compact_policy_line(&view);
    if view.is_degraded() {
        app.messages_state.toasts.warning(&format!(
            "Runtime policy updated: {}. Effective state differs from the request — see /policy.",
            line
        ));
    }
    app.open_info_dialog(
        crate::components::dialogs::info::InfoType::Control,
        format_policy_detail(&view),
    );
}

fn policy_update_error_hint(code: &str, message: &str) -> String {
    if code == "preference_conflict" {
        format!(
            "Policy update rejected ({code}): {message}. Another frontend changed the policy; run /policy to reload and retry."
        )
    } else {
        format!("Policy update failed ({}): {}", code, message)
    }
}

pub(crate) fn dispatch_policy(app: &mut App) {
    close_command_mode(app);
    if app.core_client.is_none() {
        app.messages_state
            .toasts
            .warning("Runtime policy unavailable: no core connection");
        return;
    }
    crate::commands::policy::start_snapshot_refresh(
        app,
        crate::commands::policy::PolicySnapshotReason::SelectorRefresh,
    );
}

pub(crate) fn dispatch_approval(app: &mut App, argument: &str) {
    close_command_mode(app);
    let arg = argument;
    if arg.is_empty() {
        crate::commands::policy::open_policy_selector(
            app,
            crate::components::dialogs::policy_selector::PolicySelectorKind::Approval,
        );
        return;
    }
    match codegg::policy_surface::parse_approval_mode(arg) {
        Ok(mode) => crate::commands::policy::request_policy_change(app, Some(mode), None),
        Err(e) => {
            app.messages_state.toasts.warning(&format!(
                "{} (usage: /approval [interactive|automatic|yolo])",
                e
            ));
        }
    }
}

pub(crate) fn dispatch_sandbox(app: &mut App, argument: &str) {
    close_command_mode(app);
    let arg = argument;
    if arg.is_empty() {
        crate::commands::policy::open_policy_selector(
            app,
            crate::components::dialogs::policy_selector::PolicySelectorKind::Sandbox,
        );
        return;
    }
    match codegg::policy_surface::parse_sandbox_profile(arg) {
        Ok(profile) => crate::commands::policy::request_policy_change(app, None, Some(profile)),
        Err(e) => {
            app.messages_state.toasts.warning(&format!(
                "{} (usage: /sandbox [read-only|workspace-write|full-host])",
                e
            ));
        }
    }
}

pub(crate) fn dispatch_network(app: &mut App, argument: &str) {
    close_command_mode(app);
    let arg = argument;
    if arg.is_empty() {
        crate::commands::policy::start_snapshot_refresh(
            app,
            crate::commands::policy::PolicySnapshotReason::SelectorRefresh,
        );
        return;
    }
    match arg {
        "offline" | "offline-required" => {
            crate::commands::policy::request_network_intent_change(
                app,
                codegg_core::approval::NetworkIntent::OfflineRequired,
            );
        }
        "unrestricted confirm" => {
            crate::commands::policy::request_network_intent_change(
                app,
                codegg_core::approval::NetworkIntent::LegacyUnrestricted,
            );
        }
        "unrestricted" => {
            let active = app.policy_ui.cached.as_ref().is_some_and(|view| {
                view.effective_network_intent
                    == codegg_core::approval::NetworkIntent::OfflineRequired
            });
            if active {
                app.messages_state
                    .toasts
                    .warning("Restoring network access requires `/network unrestricted confirm`.");
            } else {
                crate::commands::policy::request_network_intent_change(
                    app,
                    codegg_core::approval::NetworkIntent::LegacyUnrestricted,
                );
            }
        }
        _ => app
            .messages_state
            .toasts
            .warning("Unknown network policy (usage: /network [offline|unrestricted confirm])"),
    }
}
