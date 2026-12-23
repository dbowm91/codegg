//! Authorized read-only session observation.
//!
//! Concurrency: `start_*` bumps the reducer generation via
//! `ObserverState::begin_observe` / `begin_resume` and `apply_*` drops stale
//! completions. Observer disconnect tears down only the observer-owned
//! subscription; the target session is never steered, cancelled, or
//! mutated through this path.

use crate::app::state::observe::observer_blocked_message;
use crate::app::App;
use crate::app::TuiCommand;
use crate::async_cmd::spawn_registered_tui_task;
use crate::commands::close_command_mode;
use crate::task_lifecycle::TuiTaskKind;
use codegg::protocol::core::{CoreRequest, CoreResponse};

fn report_observation_denied(app: &mut App) {
    app.messages_state
        .toasts
        .warning("Session not found or not authorized for observation");
}

/// Kick off an observation of `session_id` in `project_id`.
///
/// Replaces any existing observation: the previous observer-owned
/// subscription is unsubscribed best-effort before the new subscribe
/// begins, so at most one observed session is active.
pub(crate) fn start_observe(app: &mut App, project_id: String, session_id: String) {
    if project_id.is_empty() || session_id.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /observe <session-id>".to_string()],
        );
        return;
    }
    // Tear down only prior observer-owned state before starting a replacement.
    let old_sub = app.observer.stop();
    let old_subscriptions = clear_observer_projection(app, old_sub);
    unsubscribe_observer_ids(app, old_subscriptions);
    let Some(request_id) = app.observer.begin_observe(&project_id, &session_id) else {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Invalid session locator — observation not started".to_string()],
        );
        return;
    };
    if app.core_client.is_none() {
        let epoch = app.observer.reconnect_epoch;
        apply_observe_subscribed(
            app,
            ObserveSubscribedCompletion {
                request_id,
                project_id,
                session_id,
                subscription_id: None,
                cursor: None,
                projection: None,
                error: Some("Core unavailable — check daemon status with /doctor".to_string()),
                unauthorized: false,
                unsupported: true,
                reconnect_epoch: epoch,
            },
        );
        return;
    }
    let reconnect_epoch = app.observer.reconnect_epoch;
    let core_client = app.core_client.clone();
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect. The subscription is the
    // catalog's `observe` command, and the session it follows is the one
    // the caller named — so it travels as the command's argument.
    let scope = crate::command_route::scope_for(app);
    let scope = codegg::protocol::core::CommandCatalogScopeDto {
        project_id: project_id.clone(),
        ..scope
    };
    let argument = session_id.clone();

    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "observe_subscribe",
        async move {
            let Some(core_client) = core_client else {
                return Some(TuiCommand::ObserveSubscribed {
                    request_id,
                    project_id,
                    session_id,
                    subscription_id: None,
                    cursor: None,
                    projection: None,
                    error: Some("Core unavailable".to_string()),
                    unauthorized: false,
                    unsupported: true,
                    reconnect_epoch,
                });
            };

            // 1. Capability negotiation. Older daemons that do not
            //    advertise projection return `supported: false` or an
            //    error; both degrade to the generic unavailable state
            //    without breaking project tabs.
            let cap_request = codegg::core::new_request(
                format!("observe-capabilities-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionCapabilities,
            );
            let supported = match core_client.request(cap_request).await {
                Ok(CoreResponse::ProjectionCapabilitiesResponse { supported, .. }) => supported,
                Ok(CoreResponse::Error { .. }) => false,
                Ok(_) => false,
                Err(_) => false,
            };
            if !supported {
                return Some(TuiCommand::ObserveSubscribed {
                    request_id,
                    project_id,
                    session_id,
                    subscription_id: None,
                    cursor: None,
                    projection: None,
                    error: None,
                    unauthorized: false,
                    unsupported: true,
                    reconnect_epoch,
                });
            }

            // 2. Authorized session subscribe. Authorization is enforced
            //    daemon-side (`session.observe`); denials arrive as
            //    `project_not_found` and are indistinguishable from absent.
            match crate::command_route::send_command(&core_client, scope, "observe", "", &argument)
                .await
            {
                Ok(CoreResponse::ProjectionSubscribed {
                    subscription_id,
                    cursor,
                    descriptor,
                    snapshot,
                    ..
                }) => Some(TuiCommand::ObserveSubscribed {
                    request_id,
                    project_id,
                    session_id,
                    subscription_id: Some(subscription_id),
                    cursor: Some(cursor),
                    projection: Some((descriptor, snapshot)),
                    error: None,
                    unauthorized: false,
                    unsupported: false,
                    reconnect_epoch,
                }),
                Ok(CoreResponse::Error { code, message }) => {
                    let unauthorized = code == "project_not_found";
                    Some(TuiCommand::ObserveSubscribed {
                        request_id,
                        project_id,
                        session_id,
                        subscription_id: None,
                        cursor: None,
                        projection: None,
                        error: Some(format!("{code}: {message}")),
                        unauthorized,
                        unsupported: false,
                        reconnect_epoch,
                    })
                }
                Ok(other) => Some(TuiCommand::ObserveSubscribed {
                    request_id,
                    project_id,
                    session_id,
                    subscription_id: None,
                    cursor: None,
                    projection: None,
                    error: Some(format!("Unexpected core response: {other:?}")),
                    unauthorized: false,
                    unsupported: false,
                    reconnect_epoch,
                }),
                Err(e) => Some(TuiCommand::ObserveSubscribed {
                    request_id,
                    project_id,
                    session_id,
                    subscription_id: None,
                    cursor: None,
                    projection: None,
                    error: Some(format!("Observe subscribe failed: {e}")),
                    unauthorized: false,
                    unsupported: false,
                    reconnect_epoch,
                }),
            }
        },
    );
}

/// One completed observe subscribe request.
///
/// The completion carries the request id, target locator, and reconnect epoch
/// the subscribe was issued under, so the applier can drop a stale answer
/// without re-deriving any fence. Frontend-local and never serialized.
pub struct ObserveSubscribedCompletion {
    /// The observer request id the subscribe was issued under.
    pub request_id: u64,
    /// The project the observe request targeted.
    pub project_id: String,
    /// The session the observe request targeted.
    pub session_id: String,
    /// The observer-owned subscription id, when the daemon subscribed.
    pub subscription_id: Option<codegg_protocol::projection::replay::ProjectionSubscriptionId>,
    /// The cursor the subscription starts from.
    pub cursor: Option<codegg_protocol::projection::replay::ProjectionCursor>,
    /// The authoritative stream descriptor and snapshot bundle.
    pub projection: Option<(
        codegg_protocol::projection::replay::ProjectionStreamDescriptor,
        codegg_protocol::projection::replay::ProjectionSnapshotBundle,
    )>,
    /// The failure message, when the subscribe did not succeed.
    pub error: Option<String>,
    /// Whether the daemon refused the target as absent or unauthorized.
    pub unauthorized: bool,
    /// Whether the daemon advertised no projection support.
    pub unsupported: bool,
    /// The reconnect epoch the subscribe was issued under.
    pub reconnect_epoch: u64,
}

/// Apply an `ObserveSubscribed` completion. Drops stale completions and
/// installs only a snapshot bound to the requested project/session stream.
pub(crate) fn apply_observe_subscribed(app: &mut App, completion: ObserveSubscribedCompletion) {
    let ObserveSubscribedCompletion {
        request_id,
        project_id,
        session_id,
        subscription_id,
        cursor,
        projection,
        error,
        unauthorized,
        unsupported,
        reconnect_epoch,
    } = completion;
    if !app
        .observer
        .request_matches(request_id, &project_id, &session_id, reconnect_epoch)
    {
        if let Some(subscription_id) = subscription_id {
            if app.projection_client.primary_subscription_id() != Some(&subscription_id) {
                stop_subscription_best_effort(app, subscription_id);
            }
        }
        return;
    }
    let previous = app.observer.subscription_id().cloned();
    if unsupported {
        stop_observing_for_unsupported_projection(app);
    }
    if unauthorized && !unsupported {
        if app
            .observer
            .apply_denied(request_id, &session_id, reconnect_epoch)
        {
            let observer_subscriptions = clear_observer_projection(app, previous);
            unsubscribe_observer_ids(app, observer_subscriptions);
            report_observation_denied(app);
        }
        return;
    }
    let (subscription_id, cursor, projection) = if unsupported {
        (None, None, None)
    } else {
        (subscription_id, cursor, projection)
    };
    let (Some(subscription_id), Some(cursor), Some((descriptor, snapshot))) =
        (subscription_id, cursor, projection)
    else {
        let err = error.unwrap_or_else(|| {
            if unsupported {
                "Projection support unavailable; observation stopped".to_string()
            } else {
                "Observe subscription was incomplete".to_string()
            }
        });
        if !unsupported {
            let _ = app.observer.apply_error(
                request_id,
                &session_id,
                err.clone(),
                false,
                reconnect_epoch,
            );
        }
        app.messages_state
            .toasts
            .warning(&format!("Observe failed: {err}"));
        return;
    };
    if app.projection_client.primary_subscription_id() == Some(&subscription_id)
        || !install_observed_snapshot(
            app,
            &project_id,
            &session_id,
            &subscription_id,
            &cursor,
            descriptor,
            snapshot,
        )
    {
        let _ = app.observer.apply_error(
            request_id,
            &session_id,
            "Observer projection binding did not match the authorized request".to_string(),
            false,
            reconnect_epoch,
        );
        if app.projection_client.primary_subscription_id() != Some(&subscription_id) {
            app.projection_client
                .remove_observer_subscription(&subscription_id);
            stop_subscription_best_effort(app, subscription_id);
        }
        return;
    }
    if !app.observer.apply_subscribed(
        request_id,
        &project_id,
        &session_id,
        subscription_id.clone(),
        cursor.clone(),
        reconnect_epoch,
    ) || !app
        .projection_client
        .bind_observer_subscription(subscription_id.clone())
    {
        app.projection_client
            .remove_observer_subscription(&subscription_id);
        stop_subscription_best_effort(app, subscription_id);
        return;
    }
    drain_observer_pending(app, &subscription_id, &cursor.stream_id);
}

fn projection_descriptor_matches(
    project_id: &str,
    session_id: &str,
    cursor: &codegg_protocol::projection::replay::ProjectionCursor,
    descriptor: &codegg_protocol::projection::replay::ProjectionStreamDescriptor,
) -> bool {
    descriptor.kind == codegg_protocol::projection::replay::ProjectionStreamKind::Session
        && descriptor.project_id == project_id
        && descriptor.session_id.as_deref() == Some(session_id)
        && descriptor
            .workspace_id
            .as_deref()
            .is_some_and(|id| !id.is_empty())
        && cursor.stream_id == descriptor.stream_id
        && cursor.projection_version == descriptor.projection_version
        && cursor.event_seq <= descriptor.high_water_seq
}

fn snapshot_matches_observer(
    project_id: &str,
    session_id: &str,
    descriptor: &codegg_protocol::projection::replay::ProjectionStreamDescriptor,
    snapshot: &codegg_protocol::projection::snapshot::SessionProjectionSnapshot,
    exact_event_seq: Option<u64>,
) -> bool {
    let Some(workspace_id) = descriptor.workspace_id.as_deref() else {
        return false;
    };
    snapshot.project_id == project_id
        && snapshot.primary_session_id == session_id
        && snapshot.primary_session.session_id == session_id
        && snapshot.primary_session.project_id == project_id
        && snapshot.workspace_id == workspace_id
        && snapshot.primary_session.workspace_id == workspace_id
        && snapshot.protocol_version == descriptor.projection_version
        && snapshot.event_seq <= descriptor.high_water_seq
        && exact_event_seq.is_none_or(|seq| snapshot.event_seq == seq)
}

fn snapshot_bundle_matches_observer(
    project_id: &str,
    session_id: &str,
    descriptor: &codegg_protocol::projection::replay::ProjectionStreamDescriptor,
    bundle: &codegg_protocol::projection::replay::ProjectionSnapshotBundle,
    exact_event_seq: Option<u64>,
) -> bool {
    match bundle {
        codegg_protocol::projection::replay::ProjectionSnapshotBundle::One { snapshot } => {
            snapshot_matches_observer(
                project_id,
                session_id,
                descriptor,
                snapshot,
                exact_event_seq,
            )
        }
        _ => false,
    }
}

/// The local base is usable only when the observer binding, controller
/// subscription, descriptor, cursor, and snapshot all name the same stream.
fn observer_base_snapshot(
    app: &App,
    project_id: &str,
    session_id: &str,
    subscription_id: &codegg_protocol::projection::replay::ProjectionSubscriptionId,
    cursor: &codegg_protocol::projection::replay::ProjectionCursor,
) -> Option<codegg_protocol::projection::snapshot::SessionProjectionSnapshot> {
    use codegg_protocol::projection::replay::ProjectionSubscriptionState;

    if app.projection_client.observer_subscription_id() != Some(subscription_id) {
        return None;
    }
    let controller = app.projection_client.controller();
    let status = controller.subscription(subscription_id)?;
    let descriptor = controller.descriptor_for_subscription(subscription_id)?;
    let snapshot = controller.snapshot_for(&cursor.stream_id)?;
    if status.id != *subscription_id
        || status.scope != codegg_protocol::projection::replay::ProjectionStreamKind::Session
        || status.state != ProjectionSubscriptionState::Live
        || status.last_delivered_seq != cursor.event_seq
        || !projection_descriptor_matches(project_id, session_id, cursor, descriptor)
        || !snapshot_matches_observer(
            project_id,
            session_id,
            descriptor,
            snapshot,
            Some(cursor.event_seq),
        )
    {
        return None;
    }
    Some(snapshot.clone())
}

fn install_observed_snapshot(
    app: &mut App,
    project_id: &str,
    session_id: &str,
    subscription_id: &codegg_protocol::projection::replay::ProjectionSubscriptionId,
    cursor: &codegg_protocol::projection::replay::ProjectionCursor,
    descriptor: codegg_protocol::projection::replay::ProjectionStreamDescriptor,
    bundle: codegg_protocol::projection::replay::ProjectionSnapshotBundle,
) -> bool {
    if subscription_id.as_str().is_empty()
        || app.projection_client.primary_subscription_id() == Some(subscription_id)
        || !projection_descriptor_matches(project_id, session_id, cursor, &descriptor)
        || !snapshot_bundle_matches_observer(
            project_id,
            session_id,
            &descriptor,
            &bundle,
            Some(cursor.event_seq),
        )
    {
        return false;
    }
    let Some(workspace_id) = descriptor.workspace_id.as_deref() else {
        return false;
    };
    let stream_id = descriptor.stream_id.clone();
    let initial = codegg::protocol::projection::snapshot::SessionProjectionSnapshot::empty(
        session_id,
        project_id,
        workspace_id,
    );
    let outcome = app.projection_client.controller_mut().install_replay(
        subscription_id.clone(),
        descriptor.clone(),
        Vec::new(),
        Some(bundle),
        initial,
    );
    if matches!(
        outcome,
        codegg_protocol::projection::controller::ControllerSubscribeOutcome::Failed { .. }
    ) {
        return false;
    }
    let controller = app.projection_client.controller();
    controller.descriptor_for_subscription(subscription_id) == Some(&descriptor)
        && controller.snapshot_for(&stream_id).is_some_and(|snapshot| {
            snapshot_matches_observer(
                project_id,
                session_id,
                &descriptor,
                snapshot,
                Some(cursor.event_seq),
            )
        })
}

fn install_observed_replay(
    app: &mut App,
    project_id: &str,
    session_id: &str,
    subscription_id: &codegg_protocol::projection::replay::ProjectionSubscriptionId,
    cursor: &codegg_protocol::projection::replay::ProjectionCursor,
    batch: codegg_protocol::projection::replay::ProjectionReplayBatch,
) -> bool {
    if subscription_id.as_str().is_empty()
        || app.projection_client.primary_subscription_id() == Some(subscription_id)
        || batch.replay_end_seq != cursor.event_seq
        || !projection_descriptor_matches(project_id, session_id, cursor, &batch.descriptor)
    {
        return false;
    }
    let initial = match batch.snapshot.as_ref() {
        Some(bundle)
            if snapshot_bundle_matches_observer(
                project_id,
                session_id,
                &batch.descriptor,
                bundle,
                None,
            ) =>
        {
            codegg::protocol::projection::snapshot::SessionProjectionSnapshot::empty(
                session_id,
                project_id,
                batch.descriptor.workspace_id.as_deref().unwrap_or_default(),
            )
        }
        Some(_) => return false,
        None => {
            let Some(old_cursor) = app.observer.cursor().cloned() else {
                return false;
            };
            let Some(base) =
                observer_base_snapshot(app, project_id, session_id, subscription_id, &old_cursor)
            else {
                return false;
            };
            base
        }
    };
    let descriptor = batch.descriptor.clone();
    let stream_id = descriptor.stream_id.clone();
    let outcome = app.projection_client.controller_mut().install_replay(
        subscription_id.clone(),
        descriptor.clone(),
        batch.events,
        batch.snapshot,
        initial,
    );
    if matches!(
        outcome,
        codegg_protocol::projection::controller::ControllerSubscribeOutcome::Failed { .. }
    ) {
        return false;
    }
    let controller = app.projection_client.controller();
    controller.descriptor_for_subscription(subscription_id) == Some(&descriptor)
        && controller.snapshot_for(&stream_id).is_some_and(|snapshot| {
            snapshot_matches_observer(
                project_id,
                session_id,
                &descriptor,
                snapshot,
                Some(cursor.event_seq),
            )
        })
}

fn clear_observer_projection(
    app: &mut App,
    known: Option<codegg_protocol::projection::replay::ProjectionSubscriptionId>,
) -> Vec<codegg_protocol::projection::replay::ProjectionSubscriptionId> {
    let bound = app.projection_client.clear_observer_subscription();
    let mut ids = Vec::new();
    for id in [known, bound].into_iter().flatten() {
        if app.projection_client.primary_subscription_id() == Some(&id) || ids.contains(&id) {
            continue;
        }
        app.projection_client.remove_observer_subscription(&id);
        ids.push(id);
    }
    ids
}

fn unsubscribe_observer_ids(
    app: &mut App,
    ids: Vec<codegg_protocol::projection::replay::ProjectionSubscriptionId>,
) {
    for id in ids {
        stop_subscription_best_effort(app, id);
    }
}

fn observe_resumed_error(
    request_id: u64,
    project_id: String,
    session_id: String,
    reconnect_epoch: u64,
    capabilities: Option<codegg_protocol::projection::caps::ProjectionCapabilities>,
    error: Option<String>,
    unauthorized: bool,
    unsupported: bool,
) -> TuiCommand {
    TuiCommand::ObserveResumed {
        request_id,
        project_id,
        session_id,
        subscription_id: None,
        cursor: None,
        projection: None,
        replay: None,
        last_delivered_seq: 0,
        error,
        unauthorized,
        unsupported,
        capabilities,
        reconnect_epoch,
    }
}

/// Resume after reconnect/lag/resync. A cursor-only resume is attempted only
/// when its local base snapshot is still bound; otherwise a fresh authorized
/// subscription supplies an authoritative snapshot.
pub(crate) fn resume_observe(app: &mut App) {
    let Some(project_id) = app.observer.observed_project_id().map(str::to_owned) else {
        return;
    };
    let Some((request_id, session_id, cursor)) = app.observer.begin_resume() else {
        return;
    };
    let current_subscription = app.observer.subscription_id().cloned();
    let can_replay = current_subscription
        .as_ref()
        .zip(cursor.as_ref())
        .is_some_and(|(subscription_id, cursor)| {
            observer_base_snapshot(app, &project_id, &session_id, subscription_id, cursor).is_some()
        });
    let reconnect_epoch = app.observer.reconnect_epoch;
    let Some(core_client) = app.core_client.clone() else {
        let _ = app.observer.apply_error(
            request_id,
            &session_id,
            "Core unavailable".to_string(),
            false,
            reconnect_epoch,
        );
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    let replay_cursor = if can_replay { cursor } else { None };
    let replay_subscription = if can_replay {
        current_subscription
    } else {
        None
    };
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "observe_resume",
        async move {
            let cap_request = codegg::core::new_request(
                format!("observe-capabilities-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionCapabilities,
            );
            let capabilities = match core_client.request(cap_request).await {
                Ok(CoreResponse::ProjectionCapabilitiesResponse {
                    supported: true,
                    projection_version,
                    ..
                }) => {
                    let mut capabilities =
                        codegg_protocol::projection::caps::ProjectionCapabilities::default();
                    capabilities.min_version = projection_version;
                    capabilities.max_version = projection_version;
                    if codegg_protocol::projection::caps::ProjectionCapabilities::negotiate(
                        &codegg_protocol::projection::caps::ProjectionCapabilities::current(),
                        &capabilities,
                    )
                    .is_some()
                    {
                        Some(capabilities)
                    } else {
                        return Some(observe_resumed_error(
                            request_id,
                            project_id,
                            session_id,
                            reconnect_epoch,
                            None,
                            None,
                            false,
                            true,
                        ));
                    }
                }
                Ok(CoreResponse::ProjectionCapabilitiesResponse {
                    supported: false, ..
                }) => {
                    return Some(observe_resumed_error(
                        request_id,
                        project_id,
                        session_id,
                        reconnect_epoch,
                        None,
                        None,
                        false,
                        true,
                    ));
                }
                Ok(CoreResponse::Error { code, message }) => {
                    let unauthorized = code == "project_not_found";
                    return Some(observe_resumed_error(
                        request_id,
                        project_id,
                        session_id,
                        reconnect_epoch,
                        None,
                        Some(format!("{code}: {message}")),
                        unauthorized,
                        false,
                    ));
                }
                Ok(other) => {
                    return Some(observe_resumed_error(
                        request_id,
                        project_id,
                        session_id,
                        reconnect_epoch,
                        None,
                        Some(format!("Unexpected capability response: {other:?}")),
                        false,
                        false,
                    ));
                }
                Err(error) => {
                    return Some(observe_resumed_error(
                        request_id,
                        project_id,
                        session_id,
                        reconnect_epoch,
                        None,
                        Some(format!("Projection capability negotiation failed: {error}")),
                        false,
                        false,
                    ));
                }
            };
            let capabilities = capabilities.expect("supported capability response");
            if let (Some(cursor), Some(current_subscription)) = (replay_cursor, replay_subscription)
            {
                let request = codegg::core::new_request(
                    format!("observe-resume-{}", uuid::Uuid::new_v4()),
                    CoreRequest::ProjectionResume {
                        cursor,
                        include_snapshot_if_resync: true,
                    },
                );
                match core_client.request(request).await {
                    Ok(CoreResponse::ProjectionReplay {
                        subscription_id,
                        batch,
                    }) => {
                        let subscription_id = subscription_id.unwrap_or(current_subscription);
                        let cursor = codegg_protocol::projection::replay::ProjectionCursor {
                            stream_id: batch.descriptor.stream_id.clone(),
                            event_seq: batch.replay_end_seq,
                            projection_version: batch.descriptor.projection_version,
                        };
                        return Some(TuiCommand::ObserveResumed {
                            request_id,
                            project_id,
                            session_id,
                            subscription_id: Some(subscription_id),
                            cursor: Some(cursor.clone()),
                            projection: None,
                            replay: Some(batch),
                            last_delivered_seq: cursor.event_seq,
                            error: None,
                            unauthorized: false,
                            unsupported: false,
                            capabilities: Some(capabilities),
                            reconnect_epoch,
                        });
                    }
                    Ok(CoreResponse::ProjectionResyncRequired { .. }) => {}
                    Ok(CoreResponse::Error { code, message }) => {
                        let unauthorized = code == "project_not_found";
                        return Some(observe_resumed_error(
                            request_id,
                            project_id,
                            session_id,
                            reconnect_epoch,
                            Some(capabilities),
                            Some(format!("{code}: {message}")),
                            unauthorized,
                            false,
                        ));
                    }
                    Ok(other) => {
                        return Some(observe_resumed_error(
                            request_id,
                            project_id,
                            session_id,
                            reconnect_epoch,
                            Some(capabilities),
                            Some(format!("Unexpected resume response: {other:?}")),
                            false,
                            false,
                        ));
                    }
                    Err(error) => {
                        return Some(observe_resumed_error(
                            request_id,
                            project_id,
                            session_id,
                            reconnect_epoch,
                            Some(capabilities),
                            Some(format!("Observe resume failed: {error}")),
                            false,
                            false,
                        ));
                    }
                }
            }
            let subscribe_request = codegg::core::new_request(
                format!("observe-resubscribe-{}", uuid::Uuid::new_v4()),
                CoreRequest::ProjectionSubscribe {
                    request: codegg_protocol::projection::replay::ProjectionSubscriptionRequest {
                        scope: codegg_protocol::projection::replay::ProjectionStreamKind::Session,
                        scope_id: session_id.clone(),
                        cursor: None,
                        projection_version: capabilities.max_version,
                    },
                },
            );
            match core_client.request(subscribe_request).await {
                Ok(CoreResponse::ProjectionSubscribed {
                    subscription_id,
                    cursor,
                    descriptor,
                    snapshot,
                    ..
                }) => Some(TuiCommand::ObserveResumed {
                    request_id,
                    project_id,
                    session_id,
                    subscription_id: Some(subscription_id),
                    last_delivered_seq: cursor.event_seq,
                    cursor: Some(cursor),
                    projection: Some((descriptor, snapshot)),
                    replay: None,
                    error: None,
                    unauthorized: false,
                    unsupported: false,
                    capabilities: Some(capabilities),
                    reconnect_epoch,
                }),
                Ok(CoreResponse::Error { code, message }) => {
                    let unauthorized = code == "project_not_found";
                    Some(observe_resumed_error(
                        request_id,
                        project_id,
                        session_id,
                        reconnect_epoch,
                        Some(capabilities),
                        Some(format!("{code}: {message}")),
                        unauthorized,
                        false,
                    ))
                }
                Ok(other) => Some(observe_resumed_error(
                    request_id,
                    project_id,
                    session_id,
                    reconnect_epoch,
                    Some(capabilities),
                    Some(format!("Unexpected core response: {other:?}")),
                    false,
                    false,
                )),
                Err(error) => Some(observe_resumed_error(
                    request_id,
                    project_id,
                    session_id,
                    reconnect_epoch,
                    Some(capabilities),
                    Some(format!("Observe resubscribe failed: {error}")),
                    false,
                    false,
                )),
            }
        },
    );
}

/// Apply an `ObserveResumed` completion only after validating the complete
/// subscription, descriptor, cursor, project/session and snapshot binding.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_observe_resumed(
    app: &mut App,
    request_id: u64,
    project_id: String,
    session_id: String,
    subscription_id: Option<codegg_protocol::projection::replay::ProjectionSubscriptionId>,
    cursor: Option<codegg_protocol::projection::replay::ProjectionCursor>,
    projection: Option<(
        codegg_protocol::projection::replay::ProjectionStreamDescriptor,
        codegg_protocol::projection::replay::ProjectionSnapshotBundle,
    )>,
    replay: Option<codegg_protocol::projection::replay::ProjectionReplayBatch>,
    last_delivered_seq: u64,
    error: Option<String>,
    unauthorized: bool,
    unsupported: bool,
    capabilities: Option<codegg_protocol::projection::caps::ProjectionCapabilities>,
    reconnect_epoch: u64,
) {
    if !app
        .observer
        .request_matches(request_id, &project_id, &session_id, reconnect_epoch)
    {
        if let Some(subscription_id) = subscription_id {
            if app.observer.subscription_id() != Some(&subscription_id)
                && app.projection_client.primary_subscription_id() != Some(&subscription_id)
            {
                stop_subscription_best_effort(app, subscription_id);
            }
        }
        return;
    }
    let capabilities_reported = capabilities.is_some();
    if let Some(capabilities) = capabilities.as_ref() {
        app.projection_client.renegotiate(Some(capabilities));
    }
    let previous = app.observer.subscription_id().cloned();
    if unauthorized {
        if app
            .observer
            .apply_denied(request_id, &session_id, reconnect_epoch)
        {
            let observer_subscriptions = clear_observer_projection(app, previous);
            unsubscribe_observer_ids(app, observer_subscriptions);
            report_observation_denied(app);
        }
        return;
    }
    let unsupported =
        unsupported || (capabilities_reported && !app.projection_client.is_projection_primary());
    if unsupported {
        stop_observing_for_unsupported_projection(app);
    }
    let error =
        if unsupported {
            Some(error.unwrap_or_else(|| {
                "Projection support unavailable; observation stopped".to_string()
            }))
        } else {
            error
        };
    if let Some(err) = error {
        if !unsupported {
            let _ = app.observer.apply_error(
                request_id,
                &session_id,
                err.clone(),
                false,
                reconnect_epoch,
            );
        }
        app.messages_state
            .toasts
            .warning(&format!("Observe resync failed: {err}"));
        return;
    }
    let (Some(subscription_id), Some(cursor)) = (subscription_id, cursor) else {
        let _ = app.observer.apply_error(
            request_id,
            &session_id,
            "Observe resume returned no subscription cursor".to_string(),
            false,
            reconnect_epoch,
        );
        return;
    };
    if !app.projection_client.is_projection_primary()
        || app.projection_client.primary_subscription_id() == Some(&subscription_id)
        || cursor.event_seq != last_delivered_seq
    {
        let _ = app.observer.apply_error(
            request_id,
            &session_id,
            "Observer resume binding did not match the negotiated projection".to_string(),
            false,
            reconnect_epoch,
        );
        if previous.as_ref() != Some(&subscription_id)
            && app.projection_client.primary_subscription_id() != Some(&subscription_id)
        {
            stop_subscription_best_effort(app, subscription_id);
        }
        return;
    }
    let installed = match (projection, replay) {
        (Some((descriptor, snapshot)), None) => install_observed_snapshot(
            app,
            &project_id,
            &session_id,
            &subscription_id,
            &cursor,
            descriptor,
            snapshot,
        ),
        (None, Some(batch)) => {
            // Replay must continue the same subscription and cannot silently
            // rebind the observer to another server-issued identity.
            previous.as_ref() == Some(&subscription_id)
                && install_observed_replay(
                    app,
                    &project_id,
                    &session_id,
                    &subscription_id,
                    &cursor,
                    batch,
                )
        }
        _ => false,
    };
    if !installed {
        let _ = app.observer.apply_error(
            request_id,
            &session_id,
            "Observer snapshot or replay did not match the authorized stream".to_string(),
            false,
            reconnect_epoch,
        );
        if previous.as_ref() != Some(&subscription_id)
            && app.projection_client.primary_subscription_id() != Some(&subscription_id)
        {
            app.projection_client
                .remove_observer_subscription(&subscription_id);
            stop_subscription_best_effort(app, subscription_id);
        }
        return;
    }
    if !app
        .projection_client
        .bind_observer_subscription(subscription_id.clone())
        || !app.observer.apply_resumed(
            request_id,
            &project_id,
            &session_id,
            subscription_id.clone(),
            cursor.clone(),
            last_delivered_seq,
            reconnect_epoch,
        )
    {
        if app.projection_client.primary_subscription_id() != Some(&subscription_id) {
            app.projection_client
                .remove_observer_subscription(&subscription_id);
            stop_subscription_best_effort(app, subscription_id);
        }
        return;
    }
    if previous.as_ref().is_some_and(|old| old != &subscription_id) {
        stop_subscription_best_effort(app, previous.expect("checked old subscription"));
    }
    drain_observer_pending(app, &subscription_id, &cursor.stream_id);
}

fn drain_observer_pending(
    app: &mut App,
    subscription_id: &codegg_protocol::projection::replay::ProjectionSubscriptionId,
    stream_id: &codegg_protocol::projection::replay::ProjectionStreamId,
) {
    let (pending, overflowed) = app
        .projection_client
        .take_pending_envelopes(subscription_id, stream_id);
    for envelope in pending {
        let event_seq = envelope.event_seq;
        let outcome = app.projection_client.apply_observer_envelope_on_stream(
            subscription_id,
            stream_id,
            envelope,
        );
        after_observer_projection_event(app, subscription_id, stream_id, event_seq, outcome);
        if !app.observer.is_live() {
            break;
        }
    }
    if overflowed && app.observer.note_resync() {
        resume_observe(app);
    }
}

/// Apply accepted observer events to the observer cursor and schedule a
/// resume on sequence gaps. Primary-derived state is deliberately untouched.
pub(crate) fn after_observer_projection_event(
    app: &mut App,
    subscription_id: &codegg_protocol::projection::replay::ProjectionSubscriptionId,
    stream_id: &codegg_protocol::projection::replay::ProjectionStreamId,
    event_seq: u64,
    outcome: codegg_protocol::projection::controller::ControllerApplyOutcome,
) {
    use codegg_protocol::projection::controller::ControllerApplyOutcome;
    if matches!(outcome, ControllerApplyOutcome::ResyncRequested { .. }) {
        if app.observer.note_resync() {
            resume_observe(app);
        }
        return;
    }
    if matches!(
        &outcome,
        ControllerApplyOutcome::Applied { .. }
            | ControllerApplyOutcome::Duplicate { .. }
            | ControllerApplyOutcome::Reconciled { .. }
    ) {
        let cursor_seq = outcome.last_seq().unwrap_or(event_seq);
        app.observer
            .note_event(subscription_id, stream_id, cursor_seq);
        if let Some(ack) = app
            .projection_client
            .controller_mut()
            .try_ack(subscription_id)
        {
            if let (Some(client), Ok(handle)) = (
                app.core_client.clone(),
                tokio::runtime::Handle::try_current(),
            ) {
                handle.spawn(async move {
                    let request = codegg::core::new_request(
                        uuid::Uuid::new_v4().to_string(),
                        CoreRequest::ProjectionAck { ack },
                    );
                    if let Err(error) = client.request(request).await {
                        tracing::warn!(%error, "failed to acknowledge observer projection cursor");
                    }
                });
            }
        }
    }
}

/// Stop observing and evict only observer-owned cached projection state.
pub(crate) fn stop_observing(app: &mut App) {
    let owned = app.observer.stop();
    let ids = clear_observer_projection(app, owned);
    unsubscribe_observer_ids(app, ids);
}

/// An unsupported projection cannot sustain an observer view. Tear it down so
/// observer-only command restrictions do not survive the lost capability.
pub(crate) fn stop_observing_for_unsupported_projection(app: &mut App) {
    if !app.observer.is_observing() {
        return;
    }
    stop_observing(app);
    tracing::warn!("projection support unavailable; observation stopped");
}

fn stop_subscription_best_effort(
    app: &mut App,
    subscription_id: codegg_protocol::projection::replay::ProjectionSubscriptionId,
) {
    let Some(core_client) = app.core_client.clone() else {
        return;
    };
    let tx = app.tui_cmd_tx.clone();
    // The daemon owns the effect.
    let scope = crate::command_route::scope_for(app);
    spawn_registered_tui_task(
        tx,
        &mut app.task_registry,
        TuiTaskKind::Command,
        "observe_unsubscribe",
        async move {
            // The subscription id the daemon issued travels as the
            // command's argument.
            if let Err(e) = crate::command_route::send_command(
                &core_client,
                scope,
                "stop_observing",
                "",
                subscription_id.as_str(),
            )
            .await
            {
                tracing::warn!(
                    error = %e,
                    subscription_id = ?subscription_id,
                    "ProjectionUnsubscribe failed; server-side subscription may leak"
                );
            }
            Some(TuiCommand::ObserveUnsubscribed {
                subscription_id: Some(subscription_id),
            })
        },
    );
}

/// Central observer-mode guard for slash commands. Returns `true` when the
/// command was blocked (toast already shown). Callers MUST check this
/// before any mutating dispatch while observing.
pub(crate) fn check_observer_block(app: &mut App, raw_input: &str) -> bool {
    // Extract the slash command name (`/observe foo` -> `observe`).
    let name = raw_input
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_start_matches('/');
    if name.is_empty() {
        return false;
    }
    // The observe lifecycle itself is always allowed.
    if matches!(
        name.to_lowercase().as_str(),
        "observe" | "watch" | "stop-observing" | "unwatch"
    ) {
        return false;
    }
    if app.observer.blocks_command(raw_input) {
        app.messages_state
            .toasts
            .warning(&observer_blocked_message(name));
        return true;
    }
    false
}

pub(crate) fn dispatch_observe(app: &mut App, argument: &str) {
    close_command_mode(app);
    let session_arg = argument;
    if session_arg.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /observe <session-id>".to_string()],
        );
        return;
    }
    // Session locator is the first token; anything after is
    // ignored (no second stream, no control args).
    let session_id = session_arg
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    if session_id.is_empty() {
        app.show_short_or_info(
            crate::components::dialogs::info::InfoType::Usage,
            vec!["Usage: /observe <session-id>".to_string()],
        );
        return;
    }
    let project_id =
        match crate::commands::workspace_dashboard::begin_composer_target_resolution(app) {
            crate::commands::workspace_dashboard::ComposerTargetStart::Ready {
                context, ..
            } => context.project_id,
            crate::commands::workspace_dashboard::ComposerTargetStart::Pending(request_id) => {
                if !crate::commands::workspace_dashboard::defer_composer_target_intent(
                    app,
                    request_id,
                    crate::app::state::workspace_view::PendingComposerTargetIntent::Observe {
                        session_id,
                    },
                ) {
                    crate::commands::workspace_dashboard::cancel_composer_target_request(
                        app, request_id,
                    );
                    app.messages_state
                        .toasts
                        .error("Could not retain the pending observe action");
                }
                return;
            }
            crate::commands::workspace_dashboard::ComposerTargetStart::Refused(refusal) => {
                app.messages_state.toasts.error(&refusal.to_string());
                return;
            }
        };
    let Some(project_id) = project_id.filter(|project_id| !project_id.is_empty()) else {
        app.messages_state.toasts.error("No project is selected.");
        return;
    };
    crate::commands::observe::start_observe(app, project_id, session_id);
}

pub(crate) fn dispatch_stop_observing(app: &mut App) {
    close_command_mode(app);
    crate::commands::observe::stop_observing(app);
}

#[cfg(test)]
mod observer_projection_tests {
    use super::*;
    use crate::app::TuiCommand;
    use codegg::protocol::core::{CoreEvent, CoreRequest, CoreResponse, EventEnvelope};
    use codegg_protocol::projection::{
        dto::{TurnProjection, TurnStatus},
        event::{ProjectionEnvelope, ProjectionEvent},
        replay::{
            ProjectionCursor, ProjectionReplayBatch, ProjectionSnapshotBundle,
            ProjectionStreamDescriptor, ProjectionStreamId, ProjectionStreamKind,
            ProjectionSubscriptionId,
        },
        snapshot::SessionProjectionSnapshot,
    };
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;

    #[derive(Default)]
    struct RecordingClient {
        requests: Mutex<Vec<CoreRequest>>,
    }

    #[async_trait::async_trait]
    impl codegg::core::CoreClient for RecordingClient {
        async fn request(
            &self,
            request: codegg::protocol::core::RequestEnvelope<CoreRequest>,
        ) -> Result<CoreResponse, codegg::error::AppError> {
            let payload = request.payload;
            self.requests
                .lock()
                .expect("request recorder is not poisoned")
                .push(payload.clone());
            match payload {
                CoreRequest::ProjectionCapabilities => {
                    Ok(CoreResponse::ProjectionCapabilitiesResponse {
                        supported: true,
                        projection_version: 1,
                        max_events_per_batch: 16,
                        max_event_bytes: 1024,
                        max_subscriptions_per_client: 16,
                        max_subscriptions_per_daemon: 64,
                        retention_session_max_events: 128,
                        retention_project_max_events: 128,
                    })
                }
                CoreRequest::ProjectionSubscribe { .. } | CoreRequest::ProjectionResume { .. } => {
                    Ok(CoreResponse::Error {
                        code: "test_refusal".into(),
                        message: "test response ends the request path".into(),
                    })
                }
                _ => Ok(CoreResponse::Ack),
            }
        }

        fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
            let (_tx, rx) = mpsc::channel(1);
            rx
        }
    }

    fn app_with_client() -> (App, mpsc::Receiver<TuiCommand>, Arc<RecordingClient>) {
        let mut app = App::new_for_testing("/tmp".into());
        let (tx, rx) = mpsc::channel(16);
        app.tui_cmd_tx = Some(tx);
        let client = Arc::new(RecordingClient::default());
        app.core_client = Some(client.clone());
        (app, rx, client)
    }

    fn stream(id: &str) -> ProjectionStreamId {
        ProjectionStreamId::new(id).expect("valid stream id")
    }

    fn sub(id: &str) -> ProjectionSubscriptionId {
        ProjectionSubscriptionId::new(id)
    }

    fn descriptor(
        project_id: &str,
        session_id: &str,
        stream_id: &ProjectionStreamId,
        high_water_seq: u64,
    ) -> ProjectionStreamDescriptor {
        ProjectionStreamDescriptor {
            stream_id: stream_id.clone(),
            kind: ProjectionStreamKind::Session,
            project_id: project_id.into(),
            workspace_id: Some("workspace".into()),
            session_id: Some(session_id.into()),
            projection_version: 1,
            retention_floor_seq: 0,
            high_water_seq,
            latest_checkpoint_seq: None,
        }
    }

    fn snapshot(project_id: &str, session_id: &str, event_seq: u64) -> SessionProjectionSnapshot {
        let mut snapshot = SessionProjectionSnapshot::empty(session_id, project_id, "workspace");
        snapshot.event_seq = event_seq;
        snapshot
    }

    fn bundle(snapshot: SessionProjectionSnapshot) -> ProjectionSnapshotBundle {
        ProjectionSnapshotBundle::One {
            snapshot: Box::new(snapshot),
        }
    }

    fn install_live_observer(
        app: &mut App,
        project_id: &str,
        session_id: &str,
        subscription_id: &ProjectionSubscriptionId,
        stream_id: &ProjectionStreamId,
        install_local_base: bool,
    ) {
        let request_id = app
            .observer
            .begin_observe(project_id, session_id)
            .expect("valid observer locators");
        let cursor = ProjectionCursor {
            stream_id: stream_id.clone(),
            event_seq: 0,
            projection_version: 1,
        };
        let epoch = app.observer.reconnect_epoch;
        assert!(app.observer.apply_subscribed(
            request_id,
            project_id,
            session_id,
            subscription_id.clone(),
            cursor,
            epoch,
        ));
        if install_local_base {
            let installed = app.projection_client.controller_mut().install_subscription(
                subscription_id.clone(),
                descriptor(project_id, session_id, stream_id, 0),
                snapshot(project_id, session_id, 0),
            );
            assert!(matches!(
                installed,
                codegg_protocol::projection::controller::ControllerSubscribeOutcome::Subscribed { .. }
            ));
            assert!(app
                .projection_client
                .bind_observer_subscription(subscription_id.clone()));
        }
    }

    async fn observe_completion(rx: &mut mpsc::Receiver<TuiCommand>) -> TuiCommand {
        tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .expect("observer task completes")
            .expect("observer completion channel remains open")
    }

    fn turn() -> TurnProjection {
        TurnProjection {
            turn_id: "turn-1".into(),
            status: TurnStatus::Active,
            started_at: 0,
            updated_at: 0,
            stop_reason: None,
            error: None,
            messages: Vec::new().into(),
            tools: Vec::new().into(),
            pending_permissions: Vec::new().into(),
            pending_questions: Vec::new().into(),
            agent_tree: Vec::new().into(),
            subagent_count: 0,
            input_tokens: None,
            output_tokens: None,
            cached_tokens: None,
            reasoning_tokens: None,
            context_limit: None,
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn reconnect_without_a_bound_local_base_falls_back_to_fresh_subscribe() {
        let (mut app, mut rx, client) = app_with_client();
        let old_subscription = sub("observer-old");
        let stream_id = stream("stream-observer-old");
        install_live_observer(
            &mut app,
            "project",
            "session",
            &old_subscription,
            &stream_id,
            true,
        );
        app.observer.on_reconnect();
        app.projection_client.on_reconnect();

        resume_observe(&mut app);
        let completion = observe_completion(&mut rx).await;
        assert!(matches!(
            completion,
            TuiCommand::ObserveResumed { error: Some(_), .. }
        ));
        let requests = client
            .requests
            .lock()
            .expect("request recorder is not poisoned");
        assert_eq!(requests.len(), 2, "capabilities then fresh subscribe");
        assert!(matches!(requests[0], CoreRequest::ProjectionCapabilities));
        assert!(matches!(
            &requests[1],
            CoreRequest::ProjectionSubscribe { request }
                if request.scope == ProjectionStreamKind::Session
                    && request.scope_id == "session"
                    && request.cursor.is_none()
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn valid_bound_base_uses_cursor_resume() {
        let (mut app, mut rx, client) = app_with_client();
        let subscription_id = sub("observer-live");
        let stream_id = stream("stream-observer-live");
        install_live_observer(
            &mut app,
            "project",
            "session",
            &subscription_id,
            &stream_id,
            true,
        );

        resume_observe(&mut app);
        let completion = observe_completion(&mut rx).await;
        assert!(matches!(
            completion,
            TuiCommand::ObserveResumed { error: Some(_), .. }
        ));
        let requests = client
            .requests
            .lock()
            .expect("request recorder is not poisoned");
        assert_eq!(requests.len(), 2, "capabilities then cursor resume");
        assert!(matches!(
            &requests[1],
            CoreRequest::ProjectionResume { cursor, .. }
                if cursor.stream_id == stream_id && cursor.event_seq == 0
        ));
    }

    #[test]
    fn replay_completion_installs_snapshot_before_folding_events() {
        let mut app = App::new_for_testing("/tmp".into());
        let project_id = "project";
        let session_id = "session";
        let subscription_id = sub("observer-replay");
        let stream_id = stream("stream-observer-replay");
        install_live_observer(
            &mut app,
            project_id,
            session_id,
            &subscription_id,
            &stream_id,
            false,
        );
        let (request_id, _, _) = app.observer.begin_resume().expect("resume is in flight");
        let epoch = app.observer.reconnect_epoch;
        let descriptor = descriptor(project_id, session_id, &stream_id, 1);
        let event = ProjectionEnvelope::session_event(
            1,
            1,
            session_id,
            Some("turn-1".into()),
            ProjectionEvent::TurnStarted { turn: turn() },
        );
        let batch = ProjectionReplayBatch {
            descriptor,
            events: vec![event],
            snapshot: Some(bundle(snapshot(project_id, session_id, 0))),
            replay_start_seq: 1,
            replay_end_seq: 1,
            current_high_water: 1,
            truncation_flag: false,
            next_cursor: None,
        };
        apply_observe_resumed(
            &mut app,
            request_id,
            project_id.into(),
            session_id.into(),
            Some(subscription_id.clone()),
            Some(ProjectionCursor {
                stream_id: stream_id.clone(),
                event_seq: 1,
                projection_version: 1,
            }),
            None,
            Some(batch),
            1,
            None,
            false,
            false,
            None,
            epoch,
        );

        assert!(app.observer.is_live());
        let installed = app
            .projection_client
            .controller()
            .snapshot_for(&stream_id)
            .expect("authoritative replay snapshot is installed");
        assert_eq!(installed.event_seq, 1);
        assert_eq!(
            installed
                .active_turn
                .as_ref()
                .map(|turn| turn.turn_id.as_str()),
            Some("turn-1")
        );
    }

    #[test]
    fn resumed_snapshot_rejects_project_and_session_binding_mismatches() {
        for (descriptor_project, descriptor_session) in
            [("other-project", "session"), ("project", "other-session")]
        {
            let mut app = App::new_for_testing("/tmp".into());
            let old_subscription = sub("observer-old");
            let stream_id = stream("stream-invalid-resume");
            install_live_observer(
                &mut app,
                "project",
                "session",
                &old_subscription,
                &stream_id,
                false,
            );
            let (request_id, _, _) = app.observer.begin_resume().expect("resume is in flight");
            let epoch = app.observer.reconnect_epoch;
            let candidate = sub("observer-invalid");
            let cursor = ProjectionCursor {
                stream_id: stream_id.clone(),
                event_seq: 0,
                projection_version: 1,
            };
            apply_observe_resumed(
                &mut app,
                request_id,
                "project".into(),
                "session".into(),
                Some(candidate.clone()),
                Some(cursor),
                Some((
                    descriptor(descriptor_project, descriptor_session, &stream_id, 0),
                    bundle(snapshot(descriptor_project, descriptor_session, 0)),
                )),
                None,
                0,
                None,
                false,
                false,
                None,
                epoch,
            );

            assert_eq!(
                app.observer.target().map(|target| target.status),
                Some(crate::app::state::observe::ObserveStatus::Error)
            );
            assert_eq!(app.observer.subscription_id(), Some(&old_subscription));
            assert!(app.projection_client.observer_subscription_id().is_none());
            assert!(app
                .projection_client
                .controller()
                .subscription(&candidate)
                .is_none());
            assert!(app
                .projection_client
                .controller()
                .snapshot_for(&stream_id)
                .is_none());
        }
    }

    #[test]
    fn authorization_revocation_clears_observer_state_without_evicting_primary() {
        let mut app = App::new_for_testing("/tmp".into());
        let primary_id = sub("primary");
        let primary_stream = stream("stream-primary");
        let primary_request = app.projection_client.begin_primary_subscription(
            "primary-project".into(),
            "primary-session".into(),
            Some("primary-tab".into()),
        );
        let primary_descriptor =
            descriptor("primary-project", "primary-session", &primary_stream, 0);
        app.projection_client.controller_mut().install_subscription(
            primary_id.clone(),
            primary_descriptor,
            snapshot("primary-project", "primary-session", 0),
        );
        app.projection_client.finish_primary_subscription(
            primary_request,
            Some(primary_id.clone()),
            Some(primary_stream.clone()),
            None,
        );

        let observer_id = sub("observer-revoked");
        let observer_stream = stream("stream-observer-revoked");
        install_live_observer(
            &mut app,
            "observer-project",
            "observer-session",
            &observer_id,
            &observer_stream,
            true,
        );
        let (request_id, _, _) = app.observer.begin_resume().expect("resume is in flight");
        let epoch = app.observer.reconnect_epoch;
        apply_observe_resumed(
            &mut app,
            request_id,
            "observer-project".into(),
            "observer-session".into(),
            None,
            None,
            None,
            None,
            0,
            None,
            true,
            false,
            None,
            epoch,
        );

        assert_eq!(
            app.observer.target().map(|target| target.status),
            Some(crate::app::state::observe::ObserveStatus::Denied)
        );
        assert!(app.observer.subscription_id().is_none());
        assert!(app.projection_client.observer_subscription_id().is_none());
        assert!(app
            .projection_client
            .controller()
            .subscription(&observer_id)
            .is_none());
        assert!(app
            .projection_client
            .controller()
            .subscription(&primary_id)
            .is_some());
        assert_eq!(
            app.projection_client
                .active_snapshot()
                .map(|(_, snapshot)| snapshot.primary_session_id.as_str()),
            Some("primary-session")
        );
    }

    #[test]
    fn unsupported_resume_stops_observer_but_preserves_primary_subscription() {
        let mut app = App::new_for_testing("/tmp".into());
        let primary_id = sub("primary");
        let primary_stream = stream("stream-primary");
        let primary_request = app.projection_client.begin_primary_subscription(
            "primary-project".into(),
            "primary-session".into(),
            Some("primary-tab".into()),
        );
        app.projection_client.controller_mut().install_subscription(
            primary_id.clone(),
            descriptor("primary-project", "primary-session", &primary_stream, 0),
            snapshot("primary-project", "primary-session", 0),
        );
        app.projection_client.finish_primary_subscription(
            primary_request,
            Some(primary_id.clone()),
            Some(primary_stream),
            None,
        );

        let observer_id = sub("observer-unsupported");
        let observer_stream = stream("stream-observer-unsupported");
        install_live_observer(
            &mut app,
            "observer-project",
            "observer-session",
            &observer_id,
            &observer_stream,
            true,
        );
        let (request_id, _, _) = app.observer.begin_resume().expect("resume is in flight");
        let epoch = app.observer.reconnect_epoch;
        apply_observe_resumed(
            &mut app,
            request_id,
            "observer-project".into(),
            "observer-session".into(),
            None,
            None,
            None,
            None,
            0,
            None,
            false,
            true,
            None,
            epoch,
        );

        assert!(!app.observer.is_observing());
        assert!(app.projection_client.observer_subscription_id().is_none());
        assert!(app
            .projection_client
            .controller()
            .subscription(&observer_id)
            .is_none());
        assert!(app
            .projection_client
            .controller()
            .subscription(&primary_id)
            .is_some());
        assert_eq!(
            app.projection_client
                .active_snapshot()
                .map(|(_, snapshot)| snapshot.primary_session_id.as_str()),
            Some("primary-session")
        );
        assert!(!app.observer.blocks_prompt_submit());
        assert!(!app.observer.blocks_command("/turn"));
    }

    #[test]
    fn unsupported_renegotiation_stops_observer_without_stale_snapshot() {
        let mut app = App::new_for_testing("/tmp".into());
        let observer_id = sub("observer-version-mismatch");
        let observer_stream = stream("stream-observer-version-mismatch");
        install_live_observer(
            &mut app,
            "project",
            "session",
            &observer_id,
            &observer_stream,
            true,
        );
        let (request_id, _, _) = app.observer.begin_resume().expect("resume is in flight");
        let epoch = app.observer.reconnect_epoch;
        let incompatible = codegg_protocol::projection::caps::ProjectionCapabilities {
            min_version: 5,
            max_version: 5,
            ..Default::default()
        };

        apply_observe_resumed(
            &mut app,
            request_id,
            "project".into(),
            "session".into(),
            None,
            None,
            None,
            None,
            0,
            None,
            false,
            false,
            Some(incompatible),
            epoch,
        );

        assert!(app.projection_client.is_unsupported());
        assert!(!app.observer.is_observing());
        assert!(app.projection_client.observer_subscription_id().is_none());
        assert!(app
            .projection_client
            .controller()
            .subscription(&observer_id)
            .is_none());
        assert!(app
            .projection_client
            .controller()
            .snapshot_for(&observer_stream)
            .is_none());
        assert!(!app.observer.blocks_prompt_submit());
    }

    #[test]
    fn unsupported_resume_after_reconnect_clears_old_observer_binding() {
        let mut app = App::new_for_testing("/tmp".into());
        let observer_id = sub("observer-reconnected");
        let observer_stream = stream("stream-observer-reconnected");
        install_live_observer(
            &mut app,
            "project",
            "session",
            &observer_id,
            &observer_stream,
            true,
        );
        app.observer.on_reconnect();
        app.projection_client.on_reconnect();
        assert!(app.projection_client.controller().snapshots().is_empty());
        assert_eq!(app.projection_client.observer_subscription_id(), None);

        let (request_id, _, _) = app.observer.begin_resume().expect("resume is in flight");
        let epoch = app.observer.reconnect_epoch;
        apply_observe_resumed(
            &mut app,
            request_id,
            "project".into(),
            "session".into(),
            None,
            None,
            None,
            None,
            0,
            None,
            false,
            true,
            None,
            epoch,
        );

        assert!(!app.observer.is_live());
        assert!(!app.observer.is_observing());
        assert!(app.projection_client.observer_subscription_id().is_none());
        assert!(app.projection_client.controller().snapshots().is_empty());
        assert!(!app.observer.blocks_prompt_submit());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn projection_sequence_gap_triggers_resync_and_fresh_subscribe() {
        let (mut app, mut rx, client) = app_with_client();
        let subscription_id = sub("observer-gap");
        let stream_id = stream("stream-observer-gap");
        install_live_observer(
            &mut app,
            "project",
            "session",
            &subscription_id,
            &stream_id,
            true,
        );
        let gap = ProjectionEnvelope::session_event(
            2,
            2,
            "session",
            None,
            ProjectionEvent::ResyncRequired {
                from_event_seq: 1,
                current_seq: 0,
            },
        );
        let outcome = app.projection_client.apply_observer_envelope_on_stream(
            &subscription_id,
            &stream_id,
            gap,
        );
        assert!(matches!(
            outcome,
            codegg_protocol::projection::controller::ControllerApplyOutcome::ResyncRequested { .. }
        ));
        after_observer_projection_event(&mut app, &subscription_id, &stream_id, 2, outcome);
        assert!(matches!(
            app.observer.target().map(|target| target.status),
            Some(crate::app::state::observe::ObserveStatus::Loading)
        ));

        let completion = observe_completion(&mut rx).await;
        assert!(matches!(
            completion,
            TuiCommand::ObserveResumed { error: Some(_), .. }
        ));
        let requests = client
            .requests
            .lock()
            .expect("request recorder is not poisoned");
        assert_eq!(
            requests.len(),
            2,
            "gap resync renegotiates then resubscribes"
        );
        assert!(matches!(
            &requests[1],
            CoreRequest::ProjectionSubscribe { request } if request.cursor.is_none()
        ));
    }

    #[test]
    fn subscribed_completion_retains_fence_and_drops_stale_generations() {
        use crate::app::state::observe::ObserveStatus;

        let mut app = App::new_for_testing("/tmp/m004-observe".into());
        let epoch = app.observer.reconnect_epoch;
        let stale = app
            .observer
            .begin_observe("project", "session")
            .expect("valid locator");
        let current = app
            .observer
            .begin_observe("project", "session")
            .expect("valid locator");
        apply_observe_subscribed(
            &mut app,
            ObserveSubscribedCompletion {
                request_id: stale,
                project_id: "project".into(),
                session_id: "session".into(),
                subscription_id: None,
                cursor: None,
                projection: None,
                error: Some("stale".into()),
                unauthorized: false,
                unsupported: false,
                reconnect_epoch: epoch,
            },
        );
        let target = app.observer.target().expect("observed target");
        assert_eq!(
            target.current_request_id, current,
            "a stale request id must not replace the newer observe request"
        );
        assert_eq!(target.status, ObserveStatus::Loading);
        assert!(target.last_error.is_none());

        apply_observe_subscribed(
            &mut app,
            ObserveSubscribedCompletion {
                request_id: current,
                project_id: "project".into(),
                session_id: "session".into(),
                subscription_id: None,
                cursor: None,
                projection: None,
                error: None,
                unauthorized: true,
                unsupported: false,
                reconnect_epoch: epoch,
            },
        );
        assert_eq!(
            app.observer.target().expect("denied target").status,
            ObserveStatus::Denied
        );

        let new_epoch = app.observer.on_reconnect();
        assert_ne!(new_epoch, epoch);
        let next = app
            .observer
            .begin_observe("project", "session")
            .expect("valid locator");
        apply_observe_subscribed(
            &mut app,
            ObserveSubscribedCompletion {
                request_id: next,
                project_id: "project".into(),
                session_id: "session".into(),
                subscription_id: None,
                cursor: None,
                projection: None,
                error: None,
                unauthorized: true,
                unsupported: false,
                reconnect_epoch: epoch,
            },
        );
        let target = app.observer.target().expect("observed target");
        assert_eq!(
            target.current_request_id, next,
            "a pre-reconnect epoch must not settle the newer request"
        );
        assert_eq!(target.status, ObserveStatus::Loading);
    }
}
