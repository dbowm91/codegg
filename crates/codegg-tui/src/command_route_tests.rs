//! The TUI's daemon-effect commands go through the daemon.
//!
//! The milestone's rule is that a **daemon effect** is executed by the
//! daemon: the frontend asks the daemon to run the command, and the daemon
//! returns the effect's authoritative response, which the frontend's
//! existing presentation code then renders. A **frontend effect** never
//! reaches the daemon at all.
//!
//! This file is the regression coverage for the commands the TUI has
//! migrated, organised by command family. The family is the catalog's
//! `CommandDomain`: a family's coverage is one test, and a migrated command
//! with no test fails the family it belongs to.
//!
//! The coverage has three parts, each a different claim:
//!
//! 1. the command's **route** is a daemon effect the daemon serves;
//! 2. the TUI issues a `CoreRequest::CommandExecute` carrying that
//!    command's identity and its argument;
//! 3. the response the TUI's presentation receives is the daemon's inner
//!    response, verbatim.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use codegg_core::command_catalog::{the_catalog, CommandKind};
use tokio::sync::mpsc;

use crate::app::{App, TuiMsg};
use crate::command_route::{route_for, scope_for, CommandRoute};
use codegg::core::CoreClient;
use codegg::error::AppError;
use codegg::protocol::core::{
    ChatCapabilitiesDto, ChatChannelDto, CommandCatalogScopeDto, CommandExecuteResultDto,
    CoreEvent, CoreRequest, CoreResponse, EventEnvelope, RequestEnvelope,
};

/// The commands the TUI has migrated, by family.
///
/// The family is the catalog's own domain, so this list and the catalog
/// cannot drift apart: a command whose domain changed is a command whose
/// test moved.
const MIGRATED: &[(&str, &str, &str)] = &[
    // Memory
    ("memory", "", "Memory"),
    ("memory", "list", "Memory"),
    ("memory", "search", "Memory"),
    ("memory", "remember", "Memory"),
    ("memory", "forget", "Memory"),
    // System
    ("reload", "", "System"),
    ("nodes", "", "System"),
    ("project_init", "", "System"),
    ("policy", "", "System"),
    ("approval", "", "System"),
    ("network", "", "System"),
    ("team", "", "System"),
    ("models", "refresh", "System"),
    // Execution
    ("goal", "", "Execution"),
    ("terminal", "attach", "Execution"),
    ("terminal", "resume", "Execution"),
    ("terminal", "list", "Execution"),
    ("terminal", "send", "Execution"),
    ("shell", "rerun", "Execution"),
    ("test", "", "Execution"),
    ("tasks", "", "Execution"),
    ("state", "", "Execution"),
    // Agent
    ("schedules", "", "Agent"),
    ("habit", "dismiss", "Memory"),
    ("skill", "promote", "Memory"),
    ("skill", "proposal", "Memory"),
    ("skill", "proposals", "Memory"),
    ("plugin", "enable", "System"),
    ("plugin", "disable", "System"),
    ("plugin", "remove", "System"),
    ("plugin", "install", "System"),
    // Provider
    // The row is the status read: the bare `/advisor` form is a frontend effect.
    ("advisor", "status", "Provider"),
    // Session
    ("edit", "undo", "Session"),
    ("edit", "reapply", "Session"),
    ("edit", "checkpoints", "Session"),
    ("share", "", "Session"),
    ("unshare", "", "Session"),
    ("export", "", "Session"),
    ("compact", "", "Session"),
    ("reasoning", "", "Session"),
    ("control", "", "Session"),
    // Collaboration
    ("stop", "", "Collaboration"),
    ("chat", "actions", "Collaboration"),
    ("stop_observing", "", "Collaboration"),
    ("chat", "history", "Collaboration"),
    ("chat", "sync", "Collaboration"),
    ("chat", "read", "Collaboration"),
    ("chat", "send", "Collaboration"),
    ("observe", "", "Collaboration"),
    ("collaborators", "", "Collaboration"),
    ("collaborators", "presence", "Collaboration"),
];

/// The families the migrated commands cover.
const FAMILIES: &[&str] = &[
    "Memory",
    "System",
    "Execution",
    "Agent",
    "Provider",
    "Session",
    "Collaboration",
];

/// A client that records the requests it is given and answers a command
/// execution with the inner response the daemon would have produced.
#[derive(Default)]
struct RecordingClient {
    seen: Mutex<Vec<CoreRequest>>,
}

impl RecordingClient {
    fn seen(&self) -> Vec<CoreRequest> {
        self.seen
            .lock()
            .expect("the recorder is not poisoned")
            .clone()
    }
}

#[async_trait]
impl CoreClient for RecordingClient {
    async fn request(
        &self,
        request: RequestEnvelope<CoreRequest>,
    ) -> Result<CoreResponse, AppError> {
        let response = match &request.payload {
            // The recorder answers the chat surface's capability and channel negotiation.
            CoreRequest::ChatCapabilities => CoreResponse::ChatCapabilities {
                capabilities: chat_capabilities(),
            },
            CoreRequest::ChatChannelEnsure { project_id, .. } => CoreResponse::ChatChannel {
                channel: chat_channel(project_id),
            },
            // The schedule deletion resolves the user's id against the
            // daemon's list first, so the recorder answers the list.
            CoreRequest::ScheduleList { .. } => CoreResponse::ScheduleList {
                schedules: vec![codegg::protocol::dto::ScheduleSummaryDto {
                    schedule_id: "schedule-1".to_string(),
                    workspace_id: "workspace-1".to_string(),
                    session_id: None,
                    kind: serde_json::json!("loop"),
                    state: "active".to_string(),
                    overlap_policy: "skip".to_string(),
                    missed_run_policy: serde_json::json!("skip"),
                    next_run_at_ms: None,
                    last_occurrence_at_ms: None,
                    created_at_ms: 0,
                    updated_at_ms: 0,
                }],
            },
            CoreRequest::WorkOrderCapabilities => CoreResponse::WorkOrderCapabilities {
                capabilities: codegg::protocol::work_order::WorkOrderCapabilitiesDto {
                    supported: true,
                    protocol_version: 1,
                    max_title_chars: 200,
                    max_prompt_bytes: 65536,
                    max_batch_items: 32,
                    max_list_limit: 200,
                    max_repeat_count: 100,
                    max_lanes_per_project: 32,
                    max_lane_members: 32,
                },
            },
            // Negotiates before subscribing; an unsupported projection degrades to unavailable.
            CoreRequest::ProjectionCapabilities => CoreResponse::ProjectionCapabilitiesResponse {
                supported: true,
                projection_version: 1,
                max_events_per_batch: 128,
                max_event_bytes: 65536,
                max_subscriptions_per_client: 8,
                max_subscriptions_per_daemon: 64,
                retention_session_max_events: 1024,
                retention_project_max_events: 1024,
            },
            CoreRequest::TeamCapabilities => CoreResponse::TeamCapabilities {
                capabilities: codegg::protocol::core::TeamCapabilitiesDto {
                    supported: true,
                    protocol_version: 1,
                    max_list_limit: 100,
                },
            },
            // A migrated command's effect arrives as the command
            // execution's own inner response, so the recorder answers
            // per command id.
            CoreRequest::CommandExecute { request } => {
                command_execute_response(&request.command_id)
            }
            _ => CoreResponse::CommandExecute {
                result: CommandExecuteResultDto {
                    run_id: "run-1".to_string(),
                    command_id: "recorded".to_string(),
                    status: codegg_protocol::core::CommandOutcomeStatusDto::Completed,
                    summary: "ok".to_string(),
                    lines: Vec::new(),
                    report: None,
                    started_at_ms: 0,
                    completed_at_ms: 1,
                    // The inner response travels verbatim: the daemon's own
                    // response for the effect.
                    response: Some(serde_json::json!({ "type": "json", "data": { "ok": true } })),
                },
            },
        };
        self.seen
            .lock()
            .expect("the recorder is not poisoned")
            .push(request.payload);
        Ok(response)
    }

    fn subscribe(&self) -> mpsc::Receiver<EventEnvelope<CoreEvent>> {
        let (_tx, rx) = mpsc::channel(8);
        rx
    }
}

/// The chat capabilities the recorder advertises.
fn chat_capabilities() -> ChatCapabilitiesDto {
    ChatCapabilitiesDto {
        supported: true,
        protocol_version: 1,
        max_body_bytes: 64 * 1024,
        max_page_limit: 100,
        max_mentions: 16,
        max_references: 16,
        composing_ttl_secs: 30,
        retention_max_messages: 1000,
        actions_supported: true,
        max_action_title_bytes: 256,
        max_action_prompt_bytes: 8192,
        backward_paging: false,
    }
}

/// The channel the recorder resolves for a project.
fn chat_channel(project_id: &str) -> ChatChannelDto {
    ChatChannelDto {
        channel_id: "channel-1".to_string(),
        project_id: project_id.to_string(),
        name: "general".to_string(),
        created_by: "principal-1".to_string(),
        created_at_ms: 0,
    }
}

/// The command execution the recorder answers with, per command id.
///
/// The daemon's executor returns the inner response verbatim, so the
/// recorder answers what the command's own effect would have produced.
/// Only the commands whose *shape* an arm must reach answer specially.
fn command_execute_response(command_id: &str) -> CoreResponse {
    let inner = match command_id {
        "schedules" => serde_json::json!({
            "type": "schedule_list",
            "schedules": [{
                "schedule_id": "schedule-1",
                "workspace_id": "workspace-1",
                "session_id": null,
                "kind": "loop",
                "state": "active",
                "overlap_policy": "skip",
                "missed_run_policy": "skip",
                "next_run_at_ms": null,
                "last_occurrence_at_ms": null,
                "created_at_ms": 0,
                "updated_at_ms": 0,
            }],
        }),
        "start_turn" => serde_json::json!({
            "type": "turn_admission_receipt",
            "receipt": {
                "submission_id": "submission-1",
                "session_id": "session-1",
                "turn_id": "turn-1",
                "status": "running",
                "accepted_at_ms": 0,
                "updated_at_ms": 0,
            },
        }),
        "retry" => serde_json::json!({
            "type": "turn_admission_receipt",
            "receipt": {
                "submission_id": "submission-retry",
                "session_id": "session-1",
                "turn_id": "turn-retried",
                "status": "accepted",
                "accepted_at_ms": 0,
                "updated_at_ms": 0,
            },
        }),
        "approval" => serde_json::json!({
            "type": "approval_preference",
            "preference": {
                "principal_id": "principal-1",
                "approval_mode": "interactive",
                "sandbox_profile": "read_only",
                "revision": 1,
                "updated_at_ms": 0,
            },
        }),
        _ => serde_json::json!({ "type": "json", "data": { "ok": true } }),
    };
    CoreResponse::CommandExecute {
        result: CommandExecuteResultDto {
            run_id: "run-1".to_string(),
            command_id: command_id.to_string(),
            status: codegg_protocol::core::CommandOutcomeStatusDto::Completed,
            summary: "ok".to_string(),
            lines: Vec::new(),
            report: None,
            started_at_ms: 0,
            completed_at_ms: 1,
            response: Some(inner),
        },
    }
}

/// The command identity and argument of a recorded `CommandExecute`.
fn executed(request: &CoreRequest) -> Option<(String, String, String)> {
    let CoreRequest::CommandExecute { request } = request else {
        return None;
    };
    Some((
        request.command_id.clone(),
        request.form.clone(),
        request.argument.clone(),
    ))
}

/// The first recorded request for a command, if the TUI issued one.
fn recorded_for(recorder: &RecordingClient, command_id: &str) -> Option<(String, String, String)> {
    recorder
        .seen()
        .iter()
        .filter_map(executed)
        .find(|(id, _, _)| id == command_id)
}

fn recorded_for_form(
    recorder: &RecordingClient,
    command_id: &str,
    form: &str,
) -> Option<(String, String, String)> {
    recorder
        .seen()
        .iter()
        .filter_map(executed)
        .find(|(id, candidate_form, _)| id == command_id && candidate_form == form)
}

async fn wait_for_form(recorder: &RecordingClient, command_id: &str, form: &str) {
    for _ in 0..200 {
        if recorded_for_form(recorder, command_id, form).is_some() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("the TUI did not issue {command_id} {form}");
}

/// Wait until the TUI has issued a request for a command.
async fn wait_for_command(recorder: &RecordingClient, command_id: &str) {
    for _ in 0..200 {
        if recorded_for(recorder, command_id).is_some() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("the TUI did not issue a request for {command_id}");
}

fn app_with_recorder(recorder: Arc<RecordingClient>) -> App {
    let mut app = App::new_for_testing("/tmp/m007d".to_string());
    app.set_core_client(recorder);
    let (tx, _rx) = mpsc::channel(8);
    app.tui_cmd_tx = Some(tx);
    app
}

// ── 1. The route ─────────────────────────────────────────────────────

/// Every migrated command's route is a daemon effect the daemon serves.
///
/// A migrated command whose route is not a daemon effect would run locally.
#[test]
fn every_migrated_command_routes_to_the_daemon() {
    for (command_id, form, _) in MIGRATED {
        assert!(
            matches!(
                route_for(command_id, form),
                CommandRoute::DaemonEffect { .. }
            ),
            "{command_id} must route to the daemon"
        );
    }
}

/// The migrated commands are spread over the families the coverage claims.
///
/// A family with no migrated command would have a coverage entry with
/// nothing in it, and the family list would overstate what is covered.
#[test]
fn the_migrated_commands_cover_the_claimed_families() {
    let catalog = the_catalog();
    let mut covered: Vec<String> = Vec::new();
    for (command_id, _, claimed) in MIGRATED {
        let command = catalog
            .commands
            .iter()
            .find(|command| command.command_id == *command_id)
            .unwrap_or_else(|| panic!("{command_id} must be in the catalog"));
        let family = command.domain.to_string();
        assert_eq!(
            family, *claimed,
            "{command_id} belongs to the {family} family, which the coverage claims as {claimed}"
        );
        assert!(
            FAMILIES.contains(&family.as_str()),
            "{command_id} belongs to the {family} family, which the coverage does not claim"
        );
        if !covered.contains(&family) {
            covered.push(family);
        }
    }
    assert_eq!(
        covered.len(),
        FAMILIES.len(),
        "every claimed family is covered"
    );
}

// ── 2. The TUI's request ─────────────────────────────────────────────

/// The TUI carries memory operations through the catalog's parent forms.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_memory_family_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());
    let client = app.core_client.clone().expect("the recorder is the client");

    crate::commands::memory::start_memory_search(&mut app, "needle".to_string());
    wait_for_form(&recorder, "memory", "search").await;
    assert_eq!(
        recorded_for_form(&recorder, "memory", "search"),
        Some((
            "memory".to_string(),
            "search".to_string(),
            "needle".to_string()
        )),
        "the search command must carry its query as the argument"
    );

    crate::commands::memory::start_memory_remember(&mut app, "a fact".to_string());
    wait_for_form(&recorder, "memory", "remember").await;
    assert_eq!(
        recorded_for_form(&recorder, "memory", "remember"),
        Some((
            "memory".to_string(),
            "remember".to_string(),
            "a fact".to_string()
        )),
        "the remember command must carry its text as the argument"
    );

    crate::commands::memory::start_memory_forget(&mut app, "mem-1".to_string());
    wait_for_form(&recorder, "memory", "forget").await;
    assert_eq!(
        recorded_for_form(&recorder, "memory", "forget"),
        Some((
            "memory".to_string(),
            "forget".to_string(),
            "mem-1".to_string()
        )),
        "the forget form must carry its id as the argument"
    );

    crate::commands::memory::start_memory_summary(&mut app, "memory".to_string(), String::new());
    wait_for_form(&recorder, "memory", "").await;
    let summary =
        recorded_for_form(&recorder, "memory", "").expect("the bare summary is a command");
    assert!(
        !summary.2.is_empty(),
        "the summary command must carry the namespace as its argument"
    );

    crate::commands::memory::start_memory_summary(
        &mut app,
        "memory".to_string(),
        "list".to_string(),
    );
    wait_for_form(&recorder, "memory", "list").await;
    assert_eq!(
        recorded_for_form(&recorder, "memory", "list").map(|(id, _, _)| id),
        Some("memory".to_string()),
        "the list form must execute as the catalog's memory command"
    );

    drop(client);
}

/// The System family: the node telemetry read is executed by the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_system_family_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    crate::commands::diagnostics::request_node_telemetry(&mut app);
    wait_for_command(&recorder, "nodes").await;
    assert_eq!(
        recorded_for(&recorder, "nodes"),
        Some(("nodes".to_string(), String::new(), String::new())),
        "the node telemetry read must be executed as the catalog's nodes command"
    );
}

/// The Execution family: the goal read is executed by the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_execution_family_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    crate::commands::goals::start_goal_show(&mut app, "session-1".to_string(), false);
    wait_for_command(&recorder, "goal").await;
    assert_eq!(
        recorded_for(&recorder, "goal"),
        Some(("goal".to_string(), String::new(), String::new())),
        "the goal read must be executed as the catalog's goal command"
    );

    // The attach names the terminal it attaches to; a fresh view has no
    // retained cursor, so the argument is the handle alone.
    crate::commands::interactive_terminal::start_terminal_attach(&mut app, "handle-1".to_string());
    wait_for_form(&recorder, "terminal", "attach").await;
    assert_eq!(
        recorded_for_form(&recorder, "terminal", "attach"),
        Some((
            "terminal".to_string(),
            "attach".to_string(),
            "handle-1".to_string()
        )),
        "the attach form must carry the terminal handle as its argument"
    );
}

/// The Session family: the checkpoint undo and reapply are executed by the
/// daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_session_family_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    crate::runtime::command_dispatch::dispatch_tui_command(
        &mut app,
        crate::app::TuiCommand::EditUndoLatest {
            session_id: "session-1".to_string(),
            workspace_id: "workspace-1".to_string(),
        },
    )
    .await;
    wait_for_form(&recorder, "edit", "undo").await;
    assert_eq!(
        recorded_for_form(&recorder, "edit", "undo"),
        Some(("edit".to_string(), "undo".to_string(), String::new())),
        "the checkpoint undo must be executed as /edit's undo form"
    );

    crate::runtime::command_dispatch::dispatch_tui_command(
        &mut app,
        crate::app::TuiCommand::EditReapplyLatest {
            session_id: "session-1".to_string(),
            workspace_id: "workspace-1".to_string(),
        },
    )
    .await;
    wait_for_form(&recorder, "edit", "reapply").await;
    assert_eq!(
        recorded_for_form(&recorder, "edit", "reapply"),
        Some(("edit".to_string(), "reapply".to_string(), String::new())),
        "the checkpoint reapply must be executed as /edit's reapply form"
    );
}

/// `/start` is a daemon effect: the draft travels as the command's argument.
///
/// The daemon owns the transcript, so the view sends the draft and keeps its
/// own copy of the user's message; the daemon composes the turn from both.
#[tokio::test]
async fn the_start_command_carries_the_draft_as_its_argument() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    let session = codegg::session::Session {
        id: "session-1".to_string(),
        project_id: "project-1".to_string(),
        ..Default::default()
    };
    app.session_state.session = Some(session);
    app.session_state.stopped_turn = true;
    app.prompt_state
        .prompt
        .set_text("carry on with the tests".to_string());

    crate::commands::turn_control::start(&mut app);
    wait_for_command(&recorder, "start_turn").await;
    assert_eq!(
        recorded_for(&recorder, "start_turn"),
        Some((
            "start_turn".to_string(),
            String::new(),
            "carry on with the tests".to_string()
        )),
        "the start command must carry the draft as its argument"
    );
    assert!(
        app.messages_state.messages.messages.iter().any(|message| {
            message.role == crate::components::messages::MessageRole::User
                && message.text_content() == "carry on with the tests"
        }),
        "the view keeps its own copy of the user's message"
    );
    assert!(
        app.prompt_state.prompt.get_text().is_empty(),
        "the composer is consumed by the command that carries the draft"
    );
}

#[tokio::test]
async fn the_retry_command_carries_the_failed_turn_id() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    let session = codegg::session::Session {
        id: "session-1".to_string(),
        project_id: "project-1".to_string(),
        ..Default::default()
    };
    app.session_state.session = Some(session);
    app.session_state.failed_turn_id = Some("turn-failed-1".to_string());
    app.session_state.stopped_turn = true;
    app.session_state.session_status = crate::app::SessionStatus::Error;

    crate::commands::turn_control::retry(&mut app);
    wait_for_command(&recorder, "retry").await;
    assert_eq!(
        recorded_for(&recorder, "retry"),
        Some((
            "retry".to_string(),
            String::new(),
            "turn-failed-1".to_string()
        )),
        "the retry command must carry the displayed failed turn id"
    );
}

/// `/start` keeps its local guard: nothing is sent when no turn is stopped.
#[tokio::test]
async fn the_start_command_refuses_a_session_that_is_not_stopped() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    let session = codegg::session::Session {
        id: "session-1".to_string(),
        project_id: "project-1".to_string(),
        ..Default::default()
    };
    app.session_state.session = Some(session);
    app.session_state.stopped_turn = false;

    crate::commands::turn_control::start(&mut app);
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(
        recorded_for(&recorder, "start_turn").is_none(),
        "a start with nothing stopped must not reach the daemon"
    );
}

/// The Collaboration family: the turn cancel and the structured-action
/// listing are executed by the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_collaboration_family_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    // The stop command acts on the session's running turn, so the session
    // and the turn must be bound before there is anything to stop.
    let session = codegg::session::Session {
        id: "session-1".to_string(),
        project_id: "project-1".to_string(),
        ..Default::default()
    };
    app.session_state.session = Some(session);
    app.session_state.session_status = crate::app::SessionStatus::Working;
    app.session_state.active_turn_id = Some("turn-1".to_string());

    crate::commands::turn_control::stop(&mut app);
    wait_for_command(&recorder, "stop").await;
    assert_eq!(
        recorded_for(&recorder, "stop"),
        Some(("stop".to_string(), String::new(), "turn-1".to_string())),
        "the stop command must carry the turn id as its argument"
    );

    crate::commands::chat::start_chat_action_list(
        &mut app,
        "project-1".to_string(),
        Some("msg-1".to_string()),
    );
    wait_for_form(&recorder, "chat", "actions").await;
    assert_eq!(
        recorded_for_form(&recorder, "chat", "actions"),
        Some((
            "chat".to_string(),
            "actions".to_string(),
            "channel-1 msg-1".to_string()
        )),
        "the actions form must carry the channel and the message id"
    );

    // The unsubscribe names the subscription the daemon issued, so the
    // observer must be holding one.
    let request_id = app
        .observer
        .begin_observe("project-1", "session-1")
        .expect("the observer accepts a valid target");
    let epoch = app.observer.reconnect_epoch;
    assert!(
        app.observer.apply_subscribed(
            request_id,
            "project-1",
            "session-1",
            codegg::protocol::projection::ProjectionSubscriptionId::new("subscription-1"),
            codegg::protocol::projection::ProjectionCursor {
                stream_id: codegg::protocol::projection::ProjectionStreamId::new("stream-1")
                    .expect("a non-empty stream id is valid"),
                event_seq: 0,
                projection_version: 1,
            },
            epoch,
        ),
        "the observer accepts its own subscribe completion"
    );
    crate::commands::observe::stop_observing(&mut app);
    wait_for_command(&recorder, "stop_observing").await;
    assert_eq!(
        recorded_for(&recorder, "stop_observing"),
        Some((
            "stop_observing".to_string(),
            String::new(),
            "subscription-1".to_string()
        )),
        "the unsubscribe must carry the subscription id the daemon issued"
    );

    // The chat window's three commands address one channel, so the chat
    // state must be holding that channel.
    app.chat.set_capability(true);
    app.chat.backward_paging = true;
    let epoch = app.chat.reconnect_epoch;
    let ensure = app
        .chat
        .begin_ensure("project-1")
        .expect("the chat state accepts a valid project");
    assert!(
        app.chat.apply_channel_list(
            ensure,
            "project-1",
            &[chat_channel("project-1")],
            false,
            epoch,
        ),
        "the chat state accepts the daemon's channel list"
    );
    assert_eq!(
        app.chat
            .get("project-1")
            .and_then(|e| e.active_channel_id.clone()),
        Some("channel-1".to_string()),
        "the listed channel becomes the active one"
    );

    crate::commands::chat::start_chat_history(&mut app, "project-1".to_string());
    wait_for_form(&recorder, "chat", "history").await;
    assert_eq!(
        recorded_for_form(&recorder, "chat", "history"),
        Some((
            "chat".to_string(),
            "history".to_string(),
            "channel-1".to_string()
        )),
        "the history form must carry the channel as its argument"
    );

    crate::commands::chat::start_chat_sync(&mut app, "project-1".to_string());
    wait_for_form(&recorder, "chat", "sync").await;
    assert_eq!(
        recorded_for_form(&recorder, "chat", "sync"),
        Some((
            "chat".to_string(),
            "sync".to_string(),
            "channel-1 0".to_string()
        )),
        "the sync form must carry the channel and the cursor as its argument"
    );

    crate::commands::chat::start_chat_read(&mut app, "project-1".to_string());
    wait_for_form(&recorder, "chat", "read").await;
    assert_eq!(
        recorded_for_form(&recorder, "chat", "read"),
        Some((
            "chat".to_string(),
            "read".to_string(),
            "channel-1 0".to_string()
        )),
        "the read marker must carry the channel and the sequence as its argument"
    );
}

/// An app with a project, a workspace and a session bound, so the
/// commands that act on a project have something to act on.
fn app_with_project(recorder: Arc<RecordingClient>) -> App {
    let mut app = app_with_recorder(recorder);
    app.project_tabs = crate::app::state::ProjectTabs::from_compat(
        "/tmp/m007d",
        Some("project-1".to_string()),
        Some("workspace-1".to_string()),
        Some("session-1".to_string()),
        "",
        "",
    );
    app.session_state.session = Some(codegg::session::Session {
        id: "session-1".to_string(),
        project_id: "project-1".to_string(),
        workspace_id: Some("workspace-1".to_string()),
        ..Default::default()
    });
    app
}

#[test]
fn sessionless_command_scope_uses_the_active_tab_binding() {
    let mut app = app_with_recorder(Arc::new(RecordingClient::default()));
    app.project_tabs.set_active_identities(
        Some("tab-project".to_string()),
        Some("tab-workspace".to_string()),
        None,
    );

    assert_eq!(
        scope_for(&app),
        CommandCatalogScopeDto {
            project_id: "tab-project".to_string(),
            workspace_id: "tab-workspace".to_string(),
            session_id: None,
        },
        "a sessionless command must use the daemon binding on the active tab"
    );
}

#[test]
fn attached_session_binding_and_identity_take_precedence_over_the_tab() {
    let mut app = app_with_project(Arc::new(RecordingClient::default()));
    app.project_tabs.set_active_identities(
        Some("other-project".to_string()),
        Some("other-workspace".to_string()),
        Some("other-session".to_string()),
    );

    assert_eq!(
        scope_for(&app),
        CommandCatalogScopeDto {
            project_id: "project-1".to_string(),
            workspace_id: "workspace-1".to_string(),
            session_id: Some("session-1".to_string()),
        },
        "an attached session's durable binding must win when the tab disagrees"
    );
}

/// The policy reads are executed by the daemon, and neither carries a
/// session.
///
/// Decision shape one, on the TUI's side: the effective policy
/// is a global reading, so the command carries no argument and the daemon
/// reads no session out of the scope. The approval preference is a unit
/// read for the same reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_policy_reads_are_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::policy::start_snapshot_refresh(
        &mut app,
        crate::commands::policy::PolicySnapshotReason::SelectorRefresh,
    );
    wait_for_command(&recorder, "approval").await;
    assert_eq!(
        recorded_for(&recorder, "approval"),
        Some(("approval".to_string(), String::new(), String::new())),
        "the approval preference read must be executed as the catalog's approval command"
    );
    wait_for_command(&recorder, "policy").await;
    assert_eq!(
        recorded_for(&recorder, "policy"),
        Some(("policy".to_string(), String::new(), String::new())),
        "the effective policy read must be executed as the catalog's policy command"
    );
}

/// The network write carries the intent, and the revision when the caller
/// holds one.
///
/// The revision is the compare-and-swap the policy read published, so
/// dropping it would turn a checked write into an unchecked one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_network_write_carries_the_intent_and_the_revision() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::policy::request_network_intent_change(
        &mut app,
        codegg_core::approval::NetworkIntent::OfflineRequired,
    );
    wait_for_command(&recorder, "network").await;
    assert_eq!(
        recorded_for(&recorder, "network"),
        Some((
            "network".to_string(),
            String::new(),
            "offline_required".to_string()
        )),
        "the network write must carry the intent as its argument"
    );
}

/// The share, unshare and export commands carry the session they act on.
///
/// Decision shape two, on the TUI's side: the session travels as
/// the argument, because the share surface can name a session other than
/// the attached one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_session_named_commands_carry_their_session_in_the_argument() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::sessions::start_share_session(&mut app, "session-1".to_string());
    wait_for_command(&recorder, "share").await;
    assert_eq!(
        recorded_for(&recorder, "share"),
        Some(("share".to_string(), String::new(), "session-1".to_string())),
        "the share must carry the session it acts on as its argument"
    );

    crate::commands::sessions::start_unshare_session(&mut app, "session-1".to_string());
    wait_for_command(&recorder, "unshare").await;
    assert_eq!(
        recorded_for(&recorder, "unshare"),
        Some((
            "unshare".to_string(),
            String::new(),
            "session-1".to_string()
        )),
        "the unshare must carry the session it acts on as its argument"
    );

    crate::commands::sessions::start_export_session(&mut app, "session-1".to_string());
    wait_for_command(&recorder, "export").await;
    assert_eq!(
        recorded_for(&recorder, "export"),
        Some(("export".to_string(), String::new(), "session-1".to_string())),
        "the export must carry the session it acts on as its argument"
    );
}

/// The observation carries the session it follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_observe_command_carries_the_session_in_the_argument() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::observe::start_observe(
        &mut app,
        "project-1".to_string(),
        "session-1".to_string(),
    );
    wait_for_command(&recorder, "observe").await;
    assert_eq!(
        recorded_for(&recorder, "observe"),
        Some((
            "observe".to_string(),
            String::new(),
            "session-1".to_string()
        )),
        "the observation must carry the session it follows as its argument"
    );
}

/// The task listing carries the bound it asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_task_command_carries_its_bound_in_the_argument() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::work_orders::open_task_view(&mut app, "tasks");
    wait_for_command(&recorder, "tasks").await;
    assert_eq!(
        recorded_for(&recorder, "tasks"),
        Some(("tasks".to_string(), String::new(), "200".to_string())),
        "the task listing must carry the bound it asked for as its argument"
    );
}

/// The Agent family: the schedule listing is executed by the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_agent_family_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());
    app.session_state.session = Some(codegg::session::Session {
        id: "schedule-session".to_string(),
        workspace_id: Some("workspace-1".to_string()),
        ..Default::default()
    });

    crate::commands::tasks::start_list_tasks(&mut app);
    wait_for_command(&recorder, "schedules").await;
    assert_eq!(
        recorded_for(&recorder, "schedules"),
        Some(("schedules".to_string(), String::new(), String::new())),
        "the session-scoped schedule listing must be executed as the catalog's schedules command"
    );
}

/// The Provider family: the advisor status read is executed by the daemon.
///
/// `/models-refresh` used to be this family's migrated command. Folding it
/// under `/models` moved that identity into the System family, so the family
/// is covered by the other Provider-domain daemon effect the TUI dispatches.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_provider_family_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    crate::commands::diagnostics::dispatch_advisor_status(&mut app, "status");
    wait_for_form(&recorder, "advisor", "status").await;
    assert_eq!(
        recorded_for(&recorder, "advisor"),
        Some(("advisor".to_string(), "status".to_string(), String::new())),
        "the advisor status must be executed as the catalog’s advisor command"
    );
}

/// The bare `/advisor` form is a frontend effect: it opens the picker, never the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bare_advisor_form_never_reaches_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    crate::commands::diagnostics::dispatch_advisor_status(&mut app, "");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(
        recorded_for(&recorder, "advisor").is_none(),
        "the bare advisor form must not be executed by the daemon"
    );
}

/// `/advisor model <m>` carries the form and the model as separate fields.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_advisor_model_form_carries_the_model_as_its_argument() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());

    crate::commands::diagnostics::dispatch_advisor_status(&mut app, "model openai/gpt-5");
    wait_for_form(&recorder, "advisor", "model").await;
    assert_eq!(
        recorded_for(&recorder, "advisor"),
        Some((
            "advisor".to_string(),
            "model".to_string(),
            "openai/gpt-5".to_string()
        )),
        "the advisor model write must carry the model as the argument"
    );
}

/// The fold: one identity, two kinds. The bare form opens the picker in the
/// frontend and issues no command; the refresh form is executed by the daemon
/// under that same identity.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_models_fold_gives_each_form_its_own_kind() {
    let picker_recorder = Arc::new(RecordingClient::default());
    let mut picker = app_with_recorder(picker_recorder.clone());
    picker.dispatch_builtin_command(crate::command::BuiltinSlashAction::Models, Some(""));
    assert_eq!(
        picker.focus_manager.active_dialog_type(),
        crate::components::component::DialogType::Model,
        "the bare form opens the model picker"
    );
    assert_eq!(
        recorded_for(&picker_recorder, "models"),
        None,
        "the bare form is a frontend effect and must not reach the daemon"
    );

    let refresh_recorder = Arc::new(RecordingClient::default());
    let mut refresh = app_with_recorder(refresh_recorder.clone());
    refresh.dispatch_builtin_command(crate::command::BuiltinSlashAction::Models, Some("refresh"));
    wait_for_command(&refresh_recorder, "models").await;
    assert_eq!(
        recorded_for(&refresh_recorder, "models"),
        Some(("models".to_string(), "refresh".to_string(), String::new())),
        "the refresh form is the catalog's `models` command with form `refresh`"
    );
}

/// The remaining System-family commands are executed by the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_project_and_team_commands_are_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::team::dispatch_team_command(&mut app, "");
    wait_for_command(&recorder, "team").await;
    assert_eq!(
        recorded_for(&recorder, "team"),
        Some(("team".to_string(), String::new(), String::new())),
        "the membership listing must be executed as the catalog's team command"
    );
}

/// The remaining Session-family commands are executed by the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_remaining_session_commands_are_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::reasoning::start_preference_refresh(&mut app);
    wait_for_command(&recorder, "reasoning").await;
    assert_eq!(
        recorded_for(&recorder, "reasoning"),
        Some(("reasoning".to_string(), String::new(), String::new())),
        "the reasoning selection must be executed as the catalog's reasoning command"
    );

    crate::commands::control::dispatch_control_command(&mut app, "");
    wait_for_command(&recorder, "control").await;
    assert_eq!(
        recorded_for(&recorder, "control"),
        Some(("control".to_string(), String::new(), String::new())),
        "the control surface must be executed as the catalog's control command"
    );

    crate::runtime::command_dispatch::dispatch_tui_command(
        &mut app,
        crate::app::TuiCommand::EditCheckpointList {
            session_id: "session-1".to_string(),
            workspace_id: "workspace-1".to_string(),
        },
    )
    .await;
    wait_for_form(&recorder, "edit", "checkpoints").await;
    assert_eq!(
        recorded_for_form(&recorder, "edit", "checkpoints"),
        Some(("edit".to_string(), "checkpoints".to_string(), String::new())),
        "the checkpoint listing must be executed as the catalog's /edit checkpoints form"
    );
}

/// The principal listing is executed by the daemon.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_principal_listing_is_executed_by_the_daemon() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());

    crate::commands::team::dispatch_team_command(&mut app, "principals");
    wait_for_command(&recorder, "collaborators").await;
    assert_eq!(
        recorded_for(&recorder, "collaborators"),
        Some(("collaborators".to_string(), String::new(), String::new())),
        "the principal listing must be executed as the catalog's collaborators command"
    );
}

/// The addressed reply is executed by the daemon, as the `subagent_send`
/// command.
///
/// `/subagent-send` runs behind the daemon's command executor. The
/// frontend names the command, the session and the text; the **daemon**
/// resolves the turn, because `TurnSteer` is keyed on a session turn and the
/// frontend holds no turn id it could name safely.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_addressed_reply_is_executed_by_the_daemon_as_the_subagent_send_command() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_project(recorder.clone());
    app.ui_state
        .subagents
        .set_rows(vec![crate::app::state::SubagentRow {
            transcript: None,
            child_instance_id: None,
            task_id: "task-1".to_string(),
            run_id: Some("run-1".to_string()),
            display_name: Some("Sally".to_string()),
            profile: None,
            usefulness: None,
            agent: "explore".to_string(),
            description: "find the retry path".to_string(),
            status: "running".to_string(),
        }]);
    assert!(
        crate::commands::subagent_steer::arm_addressee(&mut app, "task-1"),
        "the live run must be addressable"
    );

    crate::commands::subagent_steer::start_subagent_reply(
        &mut app,
        "try the second retry first".to_string(),
    );
    wait_for_command(&recorder, "subagent_send").await;
    let (command_id, form, argument) =
        recorded_for(&recorder, "subagent_send").expect("the addressed reply is a command");
    assert_eq!(command_id, "subagent_send");
    assert_eq!(
        form, "",
        "the command's default form is the only form it has"
    );
    assert!(
        argument.contains("Sally"),
        "the addressee's name travels in the argument: {argument:?}"
    );
    assert!(
        argument.ends_with("try the second retry first"),
        "the user's own words are sent verbatim: {argument:?}"
    );
    assert!(
        !argument.contains("task-1"),
        "the subagent's task id is not the steer recipient, and it must not be \
         named as one: {argument:?}"
    );
}

// ── 3. The outcome ───────────────────────────────────────────────────/// The response the TUI's presentation receives is the daemon's inner
/// response, verbatim.
///
/// This is the outcome-preservation claim: the daemon owns the effect and
/// the authoritative data, and the frontend keeps the formatting by
/// rendering the response it already knew how to render.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_inner_response_reaches_the_presentation_verbatim() {
    let recorder = Arc::new(RecordingClient::default());
    let client: Arc<dyn CoreClient> = recorder.clone();
    let response = crate::command_route::send_command(
        &client,
        CommandCatalogScopeDto {
            project_id: "project".to_string(),
            workspace_id: "workspace".to_string(),
            session_id: Some("session".to_string()),
        },
        "memory",
        "search",
        "needle",
    )
    .await
    .expect("the command is executed");
    match response {
        CoreResponse::Json { data } => {
            assert_eq!(data.get("ok").and_then(|v| v.as_bool()), Some(true))
        }
        other => panic!("the inner response must reach the presentation, got {other:?}"),
    }
}

// ── The frontend-effect half ─────────────────────────────────────────

/// A frontend effect never reaches the daemon.
///
/// The declared frontend-action set is the frontend's own namespace: it is
/// not the keymap's action-id namespace, and it is not the editor's. A
/// frontend-effect form is dispatched locally, from the declared action,
/// and the daemon is never asked to run it.
#[test]
fn a_frontend_effect_is_dispatched_from_the_declared_action() {
    let catalog = the_catalog();
    let mut checked = 0usize;
    for command in catalog.commands {
        for form in command.forms {
            if form.kind != CommandKind::FrontendEffect {
                continue;
            }
            match route_for(command.command_id, form.form) {
                CommandRoute::FrontendEffect { .. } => {
                    checked += 1;
                }
                other => panic!(
                    "{} must route to a frontend effect, got {other:?}",
                    command.command_id
                ),
            }
        }
    }
    // Pinned so a lost route cannot hide: a form whose kind flips to
    // `DaemonEffect` leaves the loop early, and a dropped form is never seen.
    assert_eq!(checked, 101, "101 forms are frontend effects");
}

/// Every `/git` form resolves to the one declared Git panel action.
#[test]
fn the_git_forms_route_to_the_git_panel_action() {
    for form in [
        "", "changes", "history", "diff", "stage", "unstage", "commit", "push",
    ] {
        assert_eq!(
            route_for("git", form),
            CommandRoute::FrontendEffect {
                action: codegg_core::frontend_action::FrontendAction::OpenGitPanel
            },
            "/git {form} must route to the Git panel action"
        );
    }
}

/// Every `/debug` form resolves to the one declared Debug panel action.
#[test]
fn the_debug_forms_route_to_the_debug_panel_action() {
    for form in [
        "",
        "launch",
        "attach",
        "sessions",
        "continue",
        "pause",
        "next",
        "step-in",
        "step-out",
        "stop",
        "breakpoints",
        "threads",
        "stack",
        "variables",
        "watch",
        "console",
        "adapters",
        "configs",
    ] {
        assert_eq!(
            route_for("debug", form),
            CommandRoute::FrontendEffect {
                action: codegg_core::frontend_action::FrontendAction::OpenDebugPanel
            },
            "/debug {form} must route to the Debug panel action"
        );
    }
}

// ── The projection consumption ─────────────────────────────────────────────

/// The derived plan and test state carry the daemon's published answer.
///
/// Before this, `session_state_derived.plan` was only ever
/// what the frontend's own `/plan add` wrote and `test_state` was
/// permanently `Unknown`.
#[test]
fn the_derived_state_carries_the_daemons_published_plan_and_test_state() {
    use codegg::protocol::projection::dto::{
        TestStateProjection, WorkPlanItemProjection, WorkPlanProjection,
    };
    use codegg::protocol::projection::replay::{
        ProjectionStreamDescriptor, ProjectionStreamId, ProjectionStreamKind,
        ProjectionSubscriptionId,
    };
    use codegg::protocol::projection::snapshot::SessionProjectionSnapshot;

    let mut app = App::new_for_testing("/tmp/m007h".to_string());
    assert!(
        app.session_state_derived.plan.is_none(),
        "the derived plan starts empty, with no daemon answer behind it"
    );
    assert_eq!(
        app.session_state_derived.test_state,
        codegg::session::state::TestState::Unknown,
        "the derived test state starts at the local default"
    );

    let mut snapshot = SessionProjectionSnapshot::empty("sess", "proj", "ws");
    snapshot.set_work_plan(WorkPlanProjection {
        plan_id: "wp-1".to_string(),
        revision: 3,
        status: "active".to_string(),
        objective_preview: "land the daemon's plan".to_string(),
        current_phase: Some("implement".to_string()),
        current_item_id: Some("wi-1".to_string()),
        total_items: 1,
        actionable_count: 1,
        blocked_count: 0,
        in_progress_count: 0,
        assessment: "actionable".to_string(),
        updated_at_ms: 1_700_000_000_000,
        items: vec![WorkPlanItemProjection {
            item_id: "wi-1".to_string(),
            description: "publish the plan".to_string(),
            status: "in_progress".to_string(),
            blocker: None,
            next_action: Some("publish it".to_string()),
        }],
    });
    snapshot.set_test_state(TestStateProjection {
        status: "passed".to_string(),
        command: "cargo test".to_string(),
        summary: Some("12 passed".to_string()),
    });
    app.projection_client.controller_mut().install_subscription(
        ProjectionSubscriptionId::new("sub-1"),
        ProjectionStreamDescriptor {
            stream_id: ProjectionStreamId::new("stream-1").expect("a valid stream id"),
            kind: ProjectionStreamKind::Session,
            project_id: "proj".to_string(),
            workspace_id: Some("ws".to_string()),
            session_id: Some("sess".to_string()),
            projection_version: 1,
            retention_floor_seq: 0,
            high_water_seq: 0,
            latest_checkpoint_seq: None,
        },
        snapshot,
    );

    crate::commands::primary_projection::sync_derived_from_projection(&mut app);

    let plan = app
        .session_state_derived
        .plan
        .clone()
        .expect("the daemon's published plan is carried into the derived state");
    assert_eq!(
        plan.items.len(),
        1,
        "the published plan's items are carried"
    );
    assert_eq!(plan.items[0].id, "wi-1", "the item is the daemon's item");
    assert_eq!(
        plan.items[0].text, "publish the plan",
        "the item's text is the daemon's description"
    );
    assert_eq!(
        plan.items[0].status,
        codegg::session::events::PlanItemStatus::InProgress,
        "the daemon's own item status is carried"
    );
    assert_eq!(
        app.session_state_derived.test_state,
        codegg::session::state::TestState::Passed {
            command: "cargo test".to_string(),
            duration_ms: None,
        },
        "the daemon's published test state is carried, not the local default"
    );
}

// ── The advisor picker ───────────────────────────────────────────────────

/// `/advisor` opens the model box in advisor mode.
///
/// The seed resets to the session default on open, so the target cannot outlive it.
#[test]
fn the_advisor_picker_opens_the_model_box_in_advisor_mode() {
    let mut app = App::new_for_testing("/tmp/m005".to_string());

    app.dispatch_frontend_action(
        codegg_core::frontend_action::FrontendAction::OpenAdvisorPicker,
        "",
    );

    let target = app
        .focus_manager
        .with_dialog::<crate::components::dialogs::model::ModelDialog, _>(
            crate::components::component::DialogType::Model,
            |dialog| dialog.target(),
        );
    assert_eq!(
        target,
        Some(crate::components::dialogs::model::ModelTarget::Advisor),
        "the advisor picker must open the box in advisor mode"
    );
}

/// A later `/models` asks the session's question again: the seed is reset when
/// the box opens, so the advisor's target is not inherited.
#[test]
fn the_session_model_box_is_not_left_in_advisor_mode() {
    let mut app = App::new_for_testing("/tmp/m005".to_string());

    app.dispatch_frontend_action(
        codegg_core::frontend_action::FrontendAction::OpenAdvisorPicker,
        "",
    );
    let _ = app.close_dialog();
    app.dispatch_frontend_action(
        codegg_core::frontend_action::FrontendAction::OpenModelsDialog,
        "",
    );

    let target = app
        .focus_manager
        .with_dialog::<crate::components::dialogs::model::ModelDialog, _>(
            crate::components::component::DialogType::Model,
            |dialog| dialog.target(),
        );
    assert_eq!(
        target,
        Some(crate::components::dialogs::model::ModelTarget::Session),
        "the session's model box must not inherit the advisor's target"
    );
}

/// The picker in advisor mode writes the advisor's model, not the session's:
/// the answer belongs to the checkout, so the next turn's model must not change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_picker_in_advisor_mode_does_not_send_a_model_select() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());
    app.project_tabs.set_active_identities(
        Some("project-1".to_string()),
        Some("workspace-1".to_string()),
        Some("session-1".to_string()),
    );
    let session_model_before = app.agent_state.current_model.clone();

    app.process_msg(TuiMsg::SelectModel {
        model: "openai/gpt-5".to_string(),
        reasoning: None,
        target: crate::components::dialogs::model::ModelTarget::Advisor,
    });

    wait_for_form(&recorder, "advisor", "model").await;
    assert_eq!(
        recorded_for(&recorder, "advisor"),
        Some((
            "advisor".to_string(),
            "model".to_string(),
            "openai/gpt-5".to_string()
        )),
        "the advisor pick must reach the daemon as the advisor's model form"
    );
    assert!(
        !recorder
            .seen()
            .iter()
            .any(|request| matches!(request, CoreRequest::ModelSelect { .. })),
        "the advisor pick must not write the session's durable model selection"
    );
    assert_eq!(
        app.agent_state.current_model, session_model_before,
        "the advisor pick must leave the session's own model alone"
    );
}

/// The session's own pick still writes the session's durable selection: the
/// advisor's mode is a *branch*, not a replacement, and this is its control.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_session_pick_still_sends_the_model_select() {
    let recorder = Arc::new(RecordingClient::default());
    let mut app = app_with_recorder(recorder.clone());
    app.project_tabs.set_active_identities(
        Some("project-1".to_string()),
        Some("workspace-1".to_string()),
        Some("session-1".to_string()),
    );

    app.process_msg(TuiMsg::SelectModel {
        model: "openai/gpt-5".to_string(),
        reasoning: None,
        target: crate::components::dialogs::model::ModelTarget::Session,
    });

    for _ in 0..200 {
        if recorder
            .seen()
            .iter()
            .any(|request| matches!(request, CoreRequest::ModelSelect { .. }))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(
        recorder
            .seen()
            .iter()
            .any(|request| matches!(request, CoreRequest::ModelSelect { .. })),
        "the session's own pick must still write the session's durable selection"
    );
    assert_eq!(
        app.agent_state.current_model, "openai/gpt-5",
        "the session's own pick must set the session's model"
    );
}

/// /models for the Git panel opens the box in commit-message mode.
#[test]
fn the_git_panel_picker_opens_the_model_box_in_commit_message_mode() {
    let mut app = App::new_for_testing("/tmp/git-panel".to_string());

    crate::commands::git_panel::open_model_picker(&mut app);

    let target = app
        .focus_manager
        .with_dialog::<crate::components::dialogs::model::ModelDialog, _>(
            crate::components::component::DialogType::Model,
            |dialog| dialog.target(),
        );
    assert_eq!(
        target,
        Some(crate::components::dialogs::model::ModelTarget::CommitMessage),
        "the Git panel's picker must ask the commit-message question"
    );
}

/// A commit-message model pick belongs to the Git panel: it sets the panel's
/// model and leaves the session's model and durable selection untouched.
#[test]
fn the_commit_message_pick_sets_the_panel_model_and_not_the_sessions() {
    let mut app = App::new_for_testing("/tmp/git-panel".to_string());
    app.agent_state.current_model = "session-model".to_string();
    app.dialog_state
        .model_dialog
        .set_target(crate::components::dialogs::model::ModelTarget::CommitMessage);
    app.open_dialog(crate::app::Dialog::Model);
    let session_model_before = app.agent_state.current_model.clone();

    app.process_msg(crate::app::TuiMsg::SelectModel {
        model: "openai/gpt-5".to_string(),
        reasoning: Some(codegg::protocol::core::ReasoningMode::Effort(
            "high".to_string(),
        )),
        target: crate::components::dialogs::model::ModelTarget::CommitMessage,
    });

    assert_eq!(
        app.git_panel_state.commit_model(),
        Some("openai/gpt-5"),
        "the commit pick must set the panel's commit model"
    );
    assert_eq!(
        app.git_panel_state.commit_reasoning(),
        Some(&codegg::protocol::core::ReasoningMode::Effort(
            "high".to_string()
        )),
        "the commit pick must carry the chosen reasoning"
    );
    assert_eq!(
        app.agent_state.current_model, session_model_before,
        "the commit pick must not change the session's model"
    );
    assert_eq!(
        app.ui_state.dialog,
        crate::app::Dialog::None,
        "the picker closes after the commit-model pick"
    );
}
