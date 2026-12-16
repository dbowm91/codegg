//! The `commands` request family for `CoreDaemon`.
//!
//! ADR-0052 (accepted 2026-10-24) moved command ownership into the daemon:
//! [`CoreRequest::CommandCatalog`] serves the daemon's catalog, the single
//! definition of what commands exist, and
//! [`CoreRequest::CommandExecute`] executes one **daemon-effect** form
//! under the capability the catalog entry names, audited as a canonical
//! `Run`. A refusal is typed and produces **no** `Run`; each code is a
//! `REFUSAL_*` constant.
//!
//! A command's effect is served by the daemon's handler for the equivalent
//! request. That inner request is authorized **again**, on its own
//! operation and capability, rather than inheriting the command's decision:
//! `command.execute` is the authority to *run* a command, never a widening
//! of what it may touch.

use crate::error::AppError;
use crate::protocol::core::{
    CommandCatalogDto, CommandDescriptorDto, CommandExecuteRequestDto, CommandExecuteResultDto,
    CommandFormDto, CommandKindDto, CommandOutcomeStatusDto, CommandReportDto, CoreRequest,
    CoreResponse,
};

use super::daemon::CoreDaemon;

use codegg_core::command_catalog::{
    self, bounds, catalog_version, find_by_command_id, the_catalog, CommandCapability, CommandKind,
};
use serde_json::json;

use codegg_core::run_store::{
    ActualBackend, BackendRecord, PlannedBackend, RiskRecord, RunCompletion, RunDraft,
    RunInvocation, RunKind, RunOwnership, RunStatus, RunStore,
};

/// The command identity is not in the catalog.
pub const REFUSAL_UNKNOWN_COMMAND: &str = "unknown_command";
/// The command has no such argument form.
pub const REFUSAL_UNKNOWN_FORM: &str = "unknown_form";
/// The form is a frontend effect; the daemon does not execute it.
pub const REFUSAL_NOT_DAEMON_EFFECT: &str = "not_daemon_effect";
/// The request names a catalog version the daemon no longer serves.
pub const REFUSAL_STALE_CATALOG: &str = "stale_catalog";
/// The argument exceeds its bound.
pub const REFUSAL_ARGUMENT_TOO_LONG: &str = "argument_too_long";
/// The catalog entry names no `command.execute` capability.
pub const REFUSAL_CAPABILITY_REQUIRED: &str = "capability_required";
/// The daemon cannot record the run, so it refuses to execute.
pub const REFUSAL_RUN_STORE_UNAVAILABLE: &str = "run_store_unavailable";
/// The daemon's own catalog exceeds its bounds.
pub const REFUSAL_CATALOG_OVER_BOUND: &str = "catalog_over_bound";
/// The produced result exceeds its bounds.
pub const REFUSAL_RESULT_OVER_BOUND: &str = "result_over_bound";
/// The daemon does not serve this command's effect yet.
pub const REFUSAL_COMMAND_NOT_SERVED: &str = "command_not_served";
/// The command acts on a session and the caller named none.
pub const REFUSAL_NO_SESSION: &str = "no_session";
/// The daemon serves the form, but the argument is not one it can read.
///
/// This is deliberately not `command_not_served`: that would say the
/// daemon does not serve the command, which is false.
pub const REFUSAL_ARGUMENT_UNREADABLE: &str = "argument_unreadable";
/// The daemon could not resolve a command's workspace binding.
pub const REFUSAL_WORKSPACE_UNRESOLVED: &str = "workspace_unresolved";

#[derive(Debug, Clone, PartialEq, Eq)]
enum CommandWorkspaceRoot {
    Bound(std::path::PathBuf),
    Unbound,
    Unresolvable(String),
}

/// The daemon-side context a command's effect is built from: the project,
/// the workspace, and the session the caller named.
pub struct CommandContext<'a> {
    /// The project the command acts in.
    pub project_id: &'a str,
    /// The workspace the command acts in.
    pub workspace_id: &'a str,
    /// The session the command acts on, when the caller named one.
    pub session_id: Option<&'a str>,
    /// The turn the effect acts on, when the daemon resolved one.
    pub turn_id: Option<&'a str>,
    /// The command's argument.
    pub argument: &'a str,
    /// The authority the effect resolves for an identity the caller named.
    pub authority: Option<CommandAuthority<'a>>,
}

/// The binding the daemon resolved for an identity the caller named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandAuthority<'a> {
    pub project_id: &'a str,
    pub workspace_id: &'a str,
    pub session_id: Option<&'a str>,
}

/// The identifier the argument names: its first whitespace-separated token.
fn argument_identifier(argument: &str) -> &str {
    let trimmed = argument.trim_start();
    trimmed.split_whitespace().next().unwrap_or_default()
}

/// The number in the argument's second token.
///
/// `Ok(None)` — the argument carries no second token, so the row reads an
/// absent value. `Ok(Some(n))` — the second token is the number.
/// `Err(())` — the argument carries a second token that is not a number,
/// so the row cannot read it and the call is refused as
/// `argument_unreadable` rather than as an unserved command.
fn argument_number(rest: &str) -> Result<Option<u64>, ()> {
    if rest.is_empty() {
        return Ok(None);
    }
    rest.parse::<u64>().map(Some).map_err(|_| ())
}

/// The revision a write expects: the status read's token, unreadable if not an integer.
fn advisor_revision(text: &str) -> Result<Option<i64>, ()> {
    match argument_number(text.trim())? {
        Some(revision) => i64::try_from(revision).map(Some).map_err(|_| ()),
        None => Ok(None),
    }
}

/// The listing bound in the argument's first token.
///
/// `Ok(None)` — the argument names no bound, so the row reads an absent
/// value and the daemon's own default applies. `Ok(Some(n))` — the first
/// token is the bound. `Err(())` — the first token is not a number, so
/// the row cannot read it and the call is refused as
/// `argument_unreadable` rather than as an unserved command.
fn argument_bound(first: &str) -> Result<Option<u32>, ()> {
    if first.is_empty() {
        return Ok(None);
    }
    first.parse::<u32>().map(Some).map_err(|_| ())
}

/// Parse the daemon-owned "/research" arguments.
fn parse_research_argument(
    argument: &str,
) -> Result<
    (
        String,
        crate::research::types::ResearchMode,
        crate::research::types::ResearchDepth,
    ),
    (),
> {
    let mut question_parts = Vec::new();
    let mut mode = "narrow-answer";
    let mut depth = "medium";
    let mut tokens = argument.split_whitespace();
    while let Some(token) = tokens.next() {
        match token {
            "--mode" => mode = tokens.next().ok_or(())?,
            "--depth" => depth = tokens.next().ok_or(())?,
            _ => question_parts.push(token),
        }
    }
    let question = question_parts.join(" ");
    if question.is_empty() {
        return Err(());
    }
    Ok((
        question,
        crate::research::service::parse_mode(mode).map_err(|_| ())?,
        crate::research::service::parse_depth(depth).map_err(|_| ())?,
    ))
}

/// Build a daemon request from its wire shape.
///
/// The requests are built from JSON rather than from typed constructors so
/// that one table row is one line, and so that a row which names a shape the
/// protocol does not have fails *closed* — the deserialisation fails, the
/// entry yields nothing, and the command is refused with
/// `command_not_served` instead of dispatching a half-built request.
fn json_request(shape: serde_json::Value) -> Option<CoreRequest> {
    match serde_json::from_value(shape.clone()) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!(
                "PROBE-SHAPE-FAIL {} :: {}",
                shape.get("type").and_then(|v| v.as_str()).unwrap_or("?"),
                e
            );
            None
        }
    }
}

/// What the daemon's effect table yields for one command form.
#[derive(Debug)]
pub enum CommandEffect {
    /// The request that serves the form.
    ///
    /// The request is boxed: it is far larger than the other variant, and
    /// an unboxed pair would make every match on this enum copy a
    /// `CoreRequest`.
    Ready(Box<CoreRequest>),
    /// The form acts on a session and the caller named none.
    ///
    /// The daemon resolves the project and the workspace from its own durable
    /// binding, but the session is the caller's selection: the daemon cannot
    /// guess which session a user is looking at.
    NeedsSession,
    /// The form has a row, and the argument the caller gave is not one the
    /// row can read.
    ///
    /// This is its own outcome rather than a missing row. The daemon *does*
    /// serve the form, so refusing it as `command_not_served` would
    /// misreport the daemon's capability — and the catalog publishes
    /// serve-ability from the row's presence, so the form stays dispatchable.
    UnreadableArgument,
    /// Daemon-owned research workflow; its workspace and runtime stay server-side.
    Research {
        question: String,
        mode: crate::research::types::ResearchMode,
        depth: crate::research::types::ResearchDepth,
    },
    /// Ensure the project's default chat channel and send within the daemon.
    ChatSend,
    /// Resume a stopped session by submitting its persisted transcript plus the draft.
    StartTurn,
    /// The command status is produced from daemon-owned config and the shared advisor resolver.
    AdvisorStatus,
    AdvisorSetEnabled {
        enabled: bool,
        expected_revision: Option<i64>,
    },
    AdvisorSetModel {
        model: String,
        expected_revision: Option<i64>,
    },
}

/// The command's effect table.
///
/// Each row names the daemon request that serves the form, built from the
/// scope and the argument. A form with no row is refused with
/// `command_not_served`: the daemon does not guess what a command means.
pub fn build_inner_request(
    command_id: &str,
    form: &str,
    ctx: &CommandContext<'_>,
) -> Option<CommandEffect> {
    let project_id = ctx.project_id;
    let workspace_id = ctx.workspace_id;
    let session = ctx.session_id;
    let argument = ctx.argument;
    let trimmed = argument.trim_start();
    let first = argument_identifier(argument);
    let rest = trimmed[first.len()..].trim_start();
    let shape = match (command_id, form) {
        // ── advisor ──
        //
        // ADR-0079: bare `/advisor` is the frontend's picker, so only the verbs
        // are rows. Each arm returns its effect so one table serves the closure
        // test and `scripts/check_command_catalog_ownership.py`.
        ("advisor", "status") => {
            return Some(if argument.trim().is_empty() {
                CommandEffect::AdvisorStatus
            } else {
                CommandEffect::UnreadableArgument
            });
        }
        ("advisor", "on") | ("advisor", "off") => {
            let expected_revision = match advisor_revision(trimmed) {
                Ok(revision) => revision,
                Err(()) => return Some(CommandEffect::UnreadableArgument),
            };
            return Some(CommandEffect::AdvisorSetEnabled {
                enabled: form == "on",
                expected_revision,
            });
        }
        ("advisor", "model") => {
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            let expected_revision = match advisor_revision(rest) {
                Ok(revision) => revision,
                Err(()) => return Some(CommandEffect::UnreadableArgument),
            };
            return Some(CommandEffect::AdvisorSetModel {
                model: first.to_owned(),
                expected_revision,
            });
        }
        // ── assets and the project ──
        ("reload", "") => json!({
            "type": "asset_refresh",
            "request": {
                "scope": { "project_id": project_id, "workspace_id": workspace_id },
                "reason": "reload",
                "session_id": session,
            }
        }),
        ("project_init", "") => json!({
            "type": "project_init_draft_get",
            "project_id": project_id,
            "workspace_id": workspace_id,
        }),

        // ── the effective policy and the preferences ──
        //
        // The `policy` row names **no** session.
        // The effective runtime policy is a global reading, so a
        // session-scoped read would answer a different question.
        ("policy", "") => json!({
            "type": "execution_policy_get",
            "session_id": null,
        }),
        ("approval", "") => json!({ "type": "approval_preference_get" }),
        ("reasoning", "") => json!({ "type": "reasoning_preference_get" }),
        // The network intent travels as the argument's first token and
        // the revision the caller holds as its second. The revision is
        // the compare-and-swap the policy read published, so dropping it
        // would turn a checked write into an unchecked one.
        ("network", "") => {
            let expected_revision = match argument_number(rest) {
                Ok(revision) => revision,
                Err(()) => return Some(CommandEffect::UnreadableArgument),
            };
            let expected_revision = match expected_revision {
                Some(revision) => serde_json::json!(revision),
                None => serde_json::Value::Null,
            };
            json!({
                "type": "network_intent_set",
                "network_intent": first,
                "expected_revision": expected_revision,
            })
        }
        // The profile first, then the revision its policy read published.
        ("sandbox", "") => {
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            let expected_revision = match argument_number(rest) {
                Ok(revision) => revision,
                Err(()) => return Some(CommandEffect::UnreadableArgument),
            };
            let expected_revision = match expected_revision {
                Some(revision) => serde_json::json!(revision),
                None => serde_json::Value::Null,
            };
            json!({
                "type": "sandbox_profile_set",
                "sandbox_profile": first,
                "expected_revision": expected_revision,
            })
        }

        // ── the daemon's own catalogues ──
        //
        // `Skills`, `worktree` and `tool_contracts` are frontend effects.
        ("models", "refresh") => json!({ "type": "models_refresh" }),
        ("nodes", "") => json!({ "type": "node_telemetry", "node_id": null }),
        ("research", "") => {
            let Ok((question, mode, depth)) = parse_research_argument(argument) else {
                return Some(CommandEffect::UnreadableArgument);
            };
            return Some(CommandEffect::Research {
                question,
                mode,
                depth,
            });
        }

        // ── sessions ──
        //
        // A share, an unshare or an export acts on the session the **caller**
        // named, so the id travels as the argument; naming none is refused.
        ("share", "") => {
            if first.is_empty() {
                return Some(CommandEffect::NeedsSession);
            }
            json!({ "type": "session_share", "session_id": first })
        }
        ("unshare", "") => {
            if first.is_empty() {
                return Some(CommandEffect::NeedsSession);
            }
            json!({ "type": "session_unshare", "session_id": first })
        }
        ("export", "") => {
            if first.is_empty() {
                return Some(CommandEffect::NeedsSession);
            }
            json!({ "type": "session_export", "session_id": first })
        }
        // The compaction request acts on the session the
        // **caller** selected, so the session travels in the scope and a
        // call that names none is refused with `no_session`.
        ("compact", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "session_compact",
                "session_id": session_id,
            })
        }
        // `Status` is a frontend effect now, so its row is gone.

        // ── goals, tasks and schedules ──
        //
        // The task listing's bound travels as the argument's first token.
        // The bound is a *reading* bound — how many work orders the
        // caller wants to see — and it belongs to the caller, so the
        // daemon does not pick one for it.
        ("tasks", "") => {
            let limit = match argument_bound(first) {
                Ok(Some(limit)) => serde_json::json!(limit),
                // A caller that names no bound gets the daemon's own
                // reading bound, which is the one the row carried before
                // the bound became the caller's to choose.
                Ok(None) => serde_json::json!(20),
                Err(()) => return Some(CommandEffect::UnreadableArgument),
            };
            json!({
                "type": "work_order_list",
                "project_id": project_id,
                "state_filter": null,
                "cursor": null,
                "limit": limit,
            })
        }
        ("schedules", "") => json!({
            "type": "schedule_list",
            "workspace_id": workspace_id,
            "include_archived": false,
        }),
        // The interval and the message are the argument's two tokens.
        ("loop", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            let Some(interval) = crate::background_task_migration::parse_duration(first) else {
                return Some(CommandEffect::UnreadableArgument);
            };
            let message = rest.trim_matches('"').trim();
            if message.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            let spec = crate::background_task_migration::loop_schedule_spec(
                workspace_id.to_string(),
                session_id.to_string(),
                interval,
                message.to_string(),
            );
            json!({ "type": "schedule_create", "spec": spec })
        }
        ("goal", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({ "type": "goal_show", "session_id": session_id })
        }
        ("state", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({ "type": "active_goal_load", "session_id": session_id })
        }

        // ── memory ──
        ("memory", "") | ("memory", "list") => json!({
            "type": "memory_list",
            "namespace": if argument.is_empty() { "user/preferences".to_string() } else { argument.to_string() },
        }),
        ("memory", "search") => json!({ "type": "memory_search", "query": argument }),
        ("memory", "remember") => json!({
            "type": "memory_remember",
            "text": argument,
            "namespace": Some("user/preferences".to_string()),
        }),
        ("memory", "forget") => json!({ "type": "memory_forget", "id": argument }),
        ("memory", "consolidate") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({ "type": "memory_consolidate", "session_id": session_id })
        }
        ("habit", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "habit_candidate_list",
                "session_id": session_id,
                "ready_only": argument.trim() == "ready",
            })
        }
        ("habit", "dismiss") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            let habit_id = argument.trim();
            if habit_id.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({
                "type": "habit_candidate_dismiss",
                "session_id": session_id,
                "habit_id": habit_id,
            })
        }

        // ── the skill promotion workflow ──
        //
        // One daemon-owned request; the **action** is the form's meaning.
        ("skill", "promote") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({
                "type": "skill_promotion",
                "request": {
                    "workspace_id": workspace_id,
                    "session_id": session_id,
                    "action": "begin",
                    "habit_id": first,
                }
            })
        }
        ("skill", "proposals") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "skill_promotion",
                "request": {
                    "workspace_id": workspace_id,
                    "session_id": session_id,
                    "action": "list",
                }
            })
        }
        ("skill", "proposal") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            // `publish <id> <scope>`, `reject <id>`, or a bare `<id>` to preview.
            let trimmed = argument.trim();
            let (action, proposal_id, target_scope) =
                if let Some(publish) = trimmed.strip_prefix("publish") {
                    let tokens = publish.split_whitespace().collect::<Vec<_>>();
                    let [proposal_id, scope] = tokens.as_slice() else {
                        return Some(CommandEffect::UnreadableArgument);
                    };
                    match *scope {
                        "project" => ("publish", *proposal_id, Some("project")),
                        "global" => ("publish", *proposal_id, Some("global")),
                        _ => return Some(CommandEffect::UnreadableArgument),
                    }
                } else if let Some(reject) = trimmed.strip_prefix("reject") {
                    let proposal_id = reject.trim();
                    if proposal_id.is_empty() {
                        return Some(CommandEffect::UnreadableArgument);
                    }
                    ("reject", proposal_id, None)
                } else if trimmed.is_empty() {
                    return Some(CommandEffect::UnreadableArgument);
                } else {
                    ("preview", trimmed, None)
                };
            let mut request = json!({
                "workspace_id": workspace_id,
                "session_id": session_id,
                "action": action,
                "proposal_id": proposal_id,
            });
            if let Some(scope) = target_scope {
                request["target_scope"] = json!(scope);
            }
            json!({ "type": "skill_promotion", "request": request })
        }

        // ── collaboration ──
        //
        // The presence panel's own effect gets its own form. The
        // panel refreshes a **named** project, so the project travels in the
        // argument rather than in the scope.
        ("collaborators", "presence") => {
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({ "type": "presence_snapshot_get", "project_id": first })
        }
        ("collaborators", "") => json!({
            "type": "team_principal_list",
            "limit": null,
        }),
        ("team", "") => json!({
            "type": "team_membership_list",
            "project_id": project_id,
            "limit": null,
        }),
        ("control", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({ "type": "session_control_get", "session_id": session_id })
        }
        // The observation the user asked for names the session it
        // follows. The scope's session is the *attached* session, and
        // `/observe <session-id>` names another one, so the session id
        // travels as the argument — the same place the share rows carry
        // theirs.
        ("observe", "") => {
            if first.is_empty() {
                return Some(CommandEffect::NeedsSession);
            }
            json!({
                "type": "projection_subscribe",
                "request": {
                    "scope": "session",
                    "scope_id": first,
                    "cursor": null,
                    "projection_version": 1,
                }
            })
        }
        ("start_turn", "") => {
            if session.is_none() {
                return Some(CommandEffect::NeedsSession);
            }
            if argument.trim().is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            return Some(CommandEffect::StartTurn);
        }
        ("retry", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "session_retry",
                "session_id": session_id,
                "expected_turn_id": if first.is_empty() {
                    serde_json::Value::Null
                } else {
                    json!(first)
                },
            })
        }
        // The turn the user wants stopped. The session travels in the scope
        // and the turn id travels as the argument: the daemon refuses a
        // turn that does not belong to the session.
        ("stop", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "turn_cancel",
                "session_id": session_id,
                "turn_id": first,
            })
        }
        // The daemon owns the channel: ensure the default, then send.
        ("chat", "send") => {
            if argument.trim().is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            return Some(CommandEffect::ChatSend);
        }
        // The structured actions of one channel. The argument carries the
        // channel and the optional message id, in that order; a channel the
        // daemon does not know fails closed.
        ("chat", "actions") => {
            let message_id = if rest.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(rest.to_string())
            };
            json!({
                "type": "chat_action_list",
                "channel_id": first,
                "message_id": message_id,
                "limit": null,
            })
        }
        // The projection subscription the user is following. The daemon
        // issued the id and the frontend holds the one it owns, so the id
        // travels as the argument.
        ("stop_observing", "") => json!({
            "type": "projection_unsubscribe",
            "subscription_id": first,
        }),
        // The newest window of one channel. The channel travels as the
        // argument and the cursor is unanchored, which is the "newest N"
        // query the chat window wants.
        ("chat", "history") => json!({
            "type": "chat_history_older",
            "channel_id": first,
            "before_seq": null,
            "limit": null,
        }),
        // The incremental sync of one channel. The argument carries the
        // channel and the cursor the frontend holds. The cursor is
        // required: an argument the daemon cannot read is refused as
        // `argument_unreadable`, not as an unserved command.
        ("chat", "sync") => {
            let Some(from_seq) = argument_number(rest).ok().flatten() else {
                return Some(CommandEffect::UnreadableArgument);
            };
            json!({
                "type": "chat_sync",
                "channel_id": first,
                "from_seq": from_seq,
                "limit": null,
            })
        }
        // The read marker of one channel. The argument carries the channel
        // and the sequence the frontend marked. The sequence is required.
        ("chat", "read") => {
            let Some(last_read_seq) = argument_number(rest).ok().flatten() else {
                return Some(CommandEffect::UnreadableArgument);
            };
            json!({
                "type": "chat_read_set",
                "channel_id": first,
                "last_read_seq": last_read_seq,
            })
        }
        // The attachment of one interactive process. The argument carries
        // the handle and, when the frontend resumes from a retained
        // cursor, that cursor. The cursor is optional; a cursor the daemon
        // cannot read is refused.
        ("terminal", "attach") => {
            let from_seq = match argument_number(rest) {
                Ok(seq) => seq,
                Err(()) => return Some(CommandEffect::UnreadableArgument),
            };
            let from_seq = match from_seq {
                Some(seq) => serde_json::json!(seq),
                None => serde_json::Value::Null,
            };
            json!({
                "type": "interactive_process_attach",
                "handle": first,
                "from_seq": from_seq,
                "max_bytes": null,
            })
        }
        // The resume of one interactive process. The argument carries the
        // attachment and the cursor the frontend resumes from. The cursor
        // is required.
        ("terminal", "resume") => {
            let Some(from_seq) = argument_number(rest).ok().flatten() else {
                return Some(CommandEffect::UnreadableArgument);
            };
            json!({
                "type": "interactive_process_resume",
                "attachment_id": first,
                "from_seq": from_seq,
                "max_bytes": null,
            })
        }
        // The wait for a submitted job. The argument carries the job id
        // and, when the frontend asked for a bound, that bound in
        // milliseconds. The bound is optional; a bound the daemon cannot
        // read is refused.
        ("test", "") => {
            let timeout_ms = match argument_number(rest) {
                Ok(ms) => ms,
                Err(()) => return Some(CommandEffect::UnreadableArgument),
            };
            let timeout_ms = match timeout_ms {
                Some(ms) => serde_json::json!(ms),
                None => serde_json::Value::Null,
            };
            json!({
                "type": "job_wait",
                "job_id": first,
                "timeout_ms": timeout_ms,
            })
        }

        // ── the editor's checkpoints ──
        //
        // The three operations are `/edit`'s verbs. The form path is
        // the selector; the argument is the same one the retired spelling
        // carried.
        ("edit", "undo") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "edit_checkpoint_undo_latest",
                "workspace_id": workspace_id,
                "session_id": session_id,
            })
        }
        ("edit", "reapply") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "edit_checkpoint_reapply_latest",
                "workspace_id": workspace_id,
                "session_id": session_id,
            })
        }
        ("edit", "checkpoints") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "edit_checkpoint_list",
                "workspace_id": workspace_id,
                "session_id": session_id,
                "limit": 20,
            })
        }

        // ── the editor and the subagents ──
        //
        // `/Open` opens a document; the argument is the path.
        ("open_document", "") => {
            let path = argument.trim();
            if path.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({
                "type": "document_open",
                "project_id": project_id,
                "workspace_id": workspace_id,
                "relative_path": path,
            })
        }
        // `/Subagent-send` steers the **parent** turn, so the row
        // names the turn the session is running. A session with no active
        // turn names none, and the turn handler refuses it — exactly as the
        // `stop` row refuses a turn it cannot name.
        ("subagent_send", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "turn_steer",
                "session_id": session_id,
                "turn_id": ctx.turn_id.unwrap_or(""),
                "text": argument,
            })
        }
        // The read-back is project-scoped like the read (ADR-0089).
        ("review", "") => {
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({
                "type": "lsp_preview_read",
                "request": {
                    "preview_id": first,
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "session_id": session.unwrap_or_default(),
                }
            })
        }
        ("security_review", "") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "security_review_start",
                "request": {
                    "protocol_version": codegg_protocol::security_review::SECURITY_REVIEW_PROTOCOL_VERSION,
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "session_id": session_id,
                    "argument": argument.trim(),
                }
            })
        }
        ("security_review", "show") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "security_review_read",
                "request": {
                    "protocol_version": codegg_protocol::security_review::SECURITY_REVIEW_PROTOCOL_VERSION,
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "session_id": session_id,
                    "run_id": if first.is_empty() { serde_json::Value::Null } else { json!(first) },
                }
            })
        }
        ("security_review", "cancel") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "turn_cancel",
                "session_id": session_id,
                "turn_id": ctx.turn_id.unwrap_or(""),
            })
        }
        ("shell", "rerun") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            json!({
                "type": "human_shell_run_list",
                "request": {
                    "protocol_version": codegg_protocol::human_shell::HUMAN_SHELL_PROTOCOL_VERSION,
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "session_id": session_id,
                    "limit": 20,
                }
            })
        }
        // Folded into `/review-change patch`: the read is the working tree
        // against `HEAD`. The daemon
        // owns it: it resolves the checkout from its own durable binding and
        // reads the bytes through the read-only git fact layer. The argument
        // is the repository-relative path; the **empty** argument is the bare
        // branch, which diffs the whole tree.
        ("review", "patch") => {
            let path = argument.trim();
            let path = if path.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::json!(path)
            };
            json!({
                "type": "git_diff",
                "request": {
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "session_id": session,
                    "path": path,
                }
            })
        }
        // `/Revert` restores paths in the
        // project's checkout. The daemon owns the write: it resolves the
        // checkout from its own durable binding, contains every path inside
        // it, and takes the checkout's writer permit before the first
        // effect. The argument is the repository-relative path.
        ("revert", "") => {
            let path = argument.trim();
            if path.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({
                "type": "git_revert",
                "request": {
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "session_id": session,
                    "paths": [path],
                }
            })
        }

        // ── the human shell ──
        //
        // `Shell_list` is a frontend effect now.
        ("shell", "show") | ("shell", "expand") => json!({
            "type": "human_shell_run_read",
            "request": {
                "run_id": first,
                "project_id": project_id,
                "workspace_id": workspace_id,
                "session_id": session,
                "from_sequence": 0,
                "max_bytes": 65536,
            }
        }),
        // The cancel's authority is the **run's own** binding, not the
        // caller's scope: the daemon resolved it before this row was built.
        ("shell", "kill") => {
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            let Some(authority) = ctx.authority else {
                return Some(CommandEffect::UnreadableArgument);
            };
            json!({
                "type": "human_shell_run_cancel",
                "request": {
                    "run_id": first,
                    "project_id": authority.project_id,
                    "workspace_id": authority.workspace_id,
                    "session_id": authority.session_id,
                }
            })
        }

        // ── the interactive terminal ──
        //
        // The listing carries no bound of its own: the daemon's own
        // default is the bound the caller asked for, and a bound written
        // into the row would silently change how many terminals it shows.
        //
        // `Terminal_show` is a frontend effect now.
        ("terminal", "list") => json!({
            "type": "interactive_process_list",
            "workspace_id": workspace_id,
            "limit": null,
        }),
        ("terminal", "send") => json!({
            "type": "interactive_process_input",
            "attachment_id": first,
            "data_b64": rest,
        }),

        ("lsp", "status") | ("lsp", "servers") | ("lsp", "capabilities") | ("lsp", "errors") => {
            let selected_server = matches!(form, "capabilities" | "errors");
            if selected_server && ctx.argument.trim().is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({
                "type": "lsp_server_status_get",
                "request": {
                    "session_id": session.unwrap_or_default(),
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "server_id": if selected_server { Some(ctx.argument.trim()) } else { None },
                },
            })
        }
        ("lsp", "restart") | ("lsp", "stop") => {
            if argument.trim().is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            json!({
                "type": "lsp_control",
                "request": {
                    "session_id": session.unwrap_or_default(),
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "server_id": argument.trim(),
                    "action": if form == "stop" { "stop" } else { "restart" },
                },
            })
        }
        ("lsp", "cache status") | ("lsp", "cache clear") => {
            json!({
                "type": "lsp_control",
                "request": {
                    "session_id": session.unwrap_or_default(),
                    "project_id": project_id,
                    "workspace_id": workspace_id,
                    "server_id": "",
                    "action": if form == "cache clear" { "cache_clear" } else { "cache_status" },
                },
            })
        }
        ("lsp", "root")
        | ("lsp", "repair local")
        | ("lsp", "review file")
        | ("lsp", "context diagnostics")
        | ("lsp", "impact")
        | ("lsp", "repair test")
        | ("lsp", "interface")
        | ("lsp", "repair cross")
        | ("lsp", "call-neighbors") => {
            let argument = argument.trim();
            if argument.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            let mut request = serde_json::Map::new();
            request.insert("session_id".into(), json!(session.unwrap_or_default()));
            request.insert("project_id".into(), json!(project_id));
            request.insert("workspace_id".into(), json!(workspace_id));
            let mut primary_path = argument;
            let mut related_paths: Vec<&str> = Vec::new();
            let mut line = None;
            let mut column = None;
            let mut symbol = None;
            let mut direction = None;
            let mut failure_text = None;
            let workflow = match form {
                "root" => "root_diagnosis",
                "repair local" => {
                    let parts: Vec<&str> = argument.splitn(3, ':').collect();
                    primary_path = parts[0];
                    line = parts.get(1).and_then(|value| value.parse::<u32>().ok());
                    column = parts.get(2).and_then(|value| value.parse::<u32>().ok());
                    if (parts.get(1).is_some() && line.is_none())
                        || (parts.get(2).is_some() && column.is_none())
                    {
                        return Some(CommandEffect::UnreadableArgument);
                    }
                    "repair_local"
                }
                "review file" | "context diagnostics" => "review_file",
                "impact" => {
                    let parts: Vec<&str> = argument.splitn(3, ':').collect();
                    if parts.len() != 3 {
                        return Some(CommandEffect::UnreadableArgument);
                    }
                    let (Ok(parsed_line), Ok(parsed_column)) =
                        (parts[1].parse::<u32>(), parts[2].parse::<u32>())
                    else {
                        return Some(CommandEffect::UnreadableArgument);
                    };
                    primary_path = parts[0];
                    line = Some(parsed_line);
                    column = Some(parsed_column);
                    "impact_analysis"
                }
                "repair test" => {
                    let (path, detail) = argument.split_once(' ').unwrap_or((argument, ""));
                    primary_path = path;
                    failure_text = (!detail.is_empty()).then_some(detail);
                    "test_failure_repair"
                }
                "interface" => {
                    let (path, name) = argument.split_once(':').unwrap_or((argument, ""));
                    primary_path = path;
                    symbol = (!name.is_empty()).then_some(name);
                    "interface_boundary"
                }
                "repair cross" => {
                    let paths: Vec<&str> = argument.split_whitespace().collect();
                    if paths.is_empty() || paths.len() > 9 {
                        return Some(CommandEffect::UnreadableArgument);
                    }
                    primary_path = paths[0];
                    related_paths = paths[1..].to_vec();
                    "cross_file_repair"
                }
                "call-neighbors" => {
                    let mut parts = argument.split_whitespace();
                    let position = parts.next().unwrap_or_default();
                    let position_parts: Vec<&str> = position.splitn(3, ':').collect();
                    if position_parts.len() != 3 {
                        return Some(CommandEffect::UnreadableArgument);
                    }
                    let (Ok(parsed_line), Ok(parsed_column)) = (
                        position_parts[1].parse::<u32>(),
                        position_parts[2].parse::<u32>(),
                    ) else {
                        return Some(CommandEffect::UnreadableArgument);
                    };
                    primary_path = position_parts[0];
                    line = Some(parsed_line);
                    column = Some(parsed_column);
                    direction = parts.next();
                    if parts.next().is_some() {
                        return Some(CommandEffect::UnreadableArgument);
                    }
                    "call_neighborhood"
                }
                _ => unreachable!("matched LSP workflow form above"),
            };
            request.insert("workflow".into(), json!(workflow));
            request.insert("primary_path".into(), json!(primary_path));
            request.insert("related_paths".into(), json!(related_paths));
            request.insert("line".into(), json!(line));
            request.insert("column".into(), json!(column));
            request.insert("symbol".into(), json!(symbol));
            request.insert("direction".into(), json!(direction));
            request.insert("failure_text".into(), json!(failure_text));
            json!({ "type": "lsp_workflow_execute", "request": request })
        }

        // ── The plugin family ──
        //
        // The three read-only plugin forms are frontend effects over the
        // daemon's published catalogue, so they have no row here. The four
        // mutating forms are daemon effects, each acting on a session:
        // the `plugin.manage` grant is checked against that session's
        // project.
        ("plugin", "enable") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            plugin_manage_shape(session_id, "enable", first)
        }
        ("plugin", "disable") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            plugin_manage_shape(session_id, "disable", first)
        }
        ("plugin", "remove") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            if first.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            plugin_manage_shape(session_id, "remove", first)
        }
        // The install target is a **path**, and a path may contain
        // spaces, so the whole trimmed argument is the target here rather
        // than the argument's first token.
        ("plugin", "install") => {
            let Some(session_id) = session else {
                return Some(CommandEffect::NeedsSession);
            };
            let target = argument.trim();
            if target.is_empty() {
                return Some(CommandEffect::UnreadableArgument);
            }
            plugin_manage_shape(session_id, "install", target)
        }

        _ => return None,
    };
    json_request(shape).map(|request| CommandEffect::Ready(Box::new(request)))
}

async fn compose_start_turn_messages(
    history: &[codegg_core::session::message::Message],
    draft: Vec<crate::protocol::dto::ProviderMessage>,
    artifact_store: &dyn crate::context::ContextArtifactStore,
) -> Vec<crate::protocol::dto::ProviderMessage> {
    let mut messages = persisted_provider_messages(history, artifact_store).await;
    messages.extend(draft);
    messages
}

async fn persisted_provider_messages(
    history: &[codegg_core::session::message::Message],
    artifact_store: &dyn crate::context::ContextArtifactStore,
) -> Vec<crate::protocol::dto::ProviderMessage> {
    use crate::protocol::dto::{ContentPart, ImageUrl, ProviderMessage, ToolCall};
    use codegg_core::session::message::{MessageRole, PartData};

    let mut messages = Vec::new();
    for message in history {
        let inferred_role = if message.data.parts.iter().any(|part| {
            matches!(
                &part.data,
                PartData::Reasoning { .. } | PartData::ToolCall { .. }
            )
        }) {
            MessageRole::Assistant
        } else {
            MessageRole::User
        };
        let role = message.data.role.unwrap_or(inferred_role);
        let mut content = Vec::new();
        let mut replay_media = Vec::new();
        let mut tool_calls = Vec::new();
        let mut tool_results = Vec::new();
        for part in &message.data.parts {
            match &part.data {
                PartData::Text { text } => content.push(ContentPart::Text { text: text.clone() }),
                PartData::Reasoning { reasoning } => content.push(ContentPart::Text {
                    text: format!("[Reasoning]\n{reasoning}"),
                }),
                PartData::ToolCall {
                    id,
                    name,
                    input,
                    output,
                    ..
                } => {
                    tool_calls.push(ToolCall {
                        id: id.clone(),
                        name: name.clone(),
                        arguments: input.clone(),
                    });
                    tool_results.push(ProviderMessage::Tool {
                        tool_call_id: id.clone(),
                        content: output.clone().unwrap_or_default(),
                    });
                }
                PartData::Image { url } => content.push(ContentPart::Image {
                    image_url: ImageUrl { url: url.clone() },
                }),
                PartData::Media {
                    media_type,
                    handle,
                    size_bytes,
                    name,
                    width,
                    height,
                } => {
                    let media = crate::protocol::core::MediaPartDto {
                        media_type: media_type.clone(),
                        handle: handle.clone(),
                        size_bytes: *size_bytes,
                        name: name.clone(),
                        width: *width,
                        height: *height,
                    };
                    let resolved =
                        replay_media_content(&media, &message.session_id, artifact_store).await;
                    match role {
                        MessageRole::User => content.extend(resolved),
                        MessageRole::Assistant => replay_media.extend(resolved),
                    }
                }
                PartData::File {
                    path,
                    content: file_content,
                } => {
                    content.push(ContentPart::Text {
                        text: format!("File: {path}\n{file_content}"),
                    });
                }
            }
        }
        match role {
            MessageRole::User => {
                if !content.is_empty() {
                    messages.push(ProviderMessage::User { content });
                }
            }
            MessageRole::Assistant => {
                if !content.is_empty() || !tool_calls.is_empty() {
                    messages.push(ProviderMessage::Assistant {
                        content,
                        tool_calls,
                    });
                }
                messages.extend(tool_results);
                if !replay_media.is_empty() {
                    messages.push(ProviderMessage::User {
                        content: replay_media,
                    });
                }
            }
        }
    }
    messages
}

async fn replay_media_content(
    media: &crate::protocol::core::MediaPartDto,
    expected_session_id: &str,
    artifact_store: &dyn crate::context::ContextArtifactStore,
) -> Vec<crate::protocol::dto::ContentPart> {
    use crate::protocol::dto::ContentPart;

    let Ok(media) = crate::context::projection::project_media_part(media) else {
        return vec![ContentPart::Text {
            text: "[Media unavailable: invalid metadata]".to_string(),
        }];
    };
    let Ok(handle) = crate::context::handle::ContextHandle::parse(&media.handle) else {
        return vec![ContentPart::Text {
            text: "[Media unavailable: invalid metadata]".to_string(),
        }];
    };
    if handle.session_id != expected_session_id {
        return vec![ContentPart::Text {
            text: "[Media unavailable: invalid metadata]".to_string(),
        }];
    }
    let bytes = match artifact_store.get_media_bytes(&media.handle).await {
        Ok(Some(bytes)) if bytes.len() as u64 == media.size_bytes => bytes,
        _ => {
            return vec![ContentPart::Text {
                text: format!("[Media unavailable: {}]", media.handle),
            }];
        }
    };
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes);
    let kind = media.media_type.split('/').next().unwrap_or("document");
    let caption = format!(
        "[{kind} {} {} bytes {}]",
        media.media_type, media.size_bytes, media.handle
    );
    let payload = match kind {
        "image" => ContentPart::Image {
            image_url: crate::protocol::dto::ImageUrl {
                url: format!("data:{};base64,{encoded}", media.media_type),
            },
        },
        "audio" => ContentPart::Audio {
            data: encoded,
            media_type: media.media_type,
        },
        _ => ContentPart::Document {
            data: encoded,
            media_type: media.media_type,
            name: media.name,
        },
    };
    vec![ContentPart::Text { text: caption }, payload]
}

/// Extract bounded chat mentions using the slash/composer token convention.
fn command_chat_mentions(body: &str) -> Vec<String> {
    let mut mentions = Vec::new();
    for token in body.split_whitespace().take(64) {
        if mentions.len() >= 16 {
            break;
        }
        let handle = token.trim_matches(|c: char| {
            c == ',' || c == '.' || c == ';' || c == ':' || c == '!' || c == '?' || c == ')'
        });
        let Some(name) = handle.strip_prefix('@') else {
            continue;
        };
        let name = name.trim_matches(|c: char| c == '(' || c == '"' || c == '\'');
        if name.is_empty() || name.len() > 64 {
            continue;
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
        {
            continue;
        }
        if !mentions.iter().any(|mention: &String| mention == name) {
            mentions.push(name.to_string());
        }
    }
    mentions
}

/// The effect shape of one mutating plugin form.
fn plugin_manage_shape(session_id: &str, action: &str, target: &str) -> serde_json::Value {
    json!({
        "type": "plugin_manage",
        "request": {
            "session_id": session_id,
            "action": action,
            "target": target,
        }
    })
}

/// Whether the daemon serves this command's effect: a form with a row is
/// served even when the caller's scope makes this particular call a refusal.
pub fn serves_form(command_id: &str, form: &str) -> bool {
    let ctx = CommandContext {
        project_id: "probe",
        workspace_id: "probe",
        session_id: Some("probe"),
        argument: "",

        authority: None,
        turn_id: None,
    };
    build_inner_request(command_id, form, &ctx).is_some()
}

/// The outcome of one command execution, before it becomes a DTO.
#[derive(Debug, Clone)]
pub struct CommandOutcome {
    /// How the execution ended.
    pub status: CommandOutcomeStatusDto,
    /// A one-line summary.
    pub summary: String,
    /// The structured output lines.
    pub lines: Vec<String>,
    /// The structured report, when the command produces one.
    pub report: Option<CommandReportDto>,
}

const ADVISOR_STATUS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const ADVISOR_FORWARDING_DISCLOSURE: &str =
    "Forwarded: the entire conversation, including tool results, is sent to this advisor provider.";

enum AdvisorWrite {
    Enabled { enabled: bool },
    Model { model: String },
}

enum AdvisorWriteDone {
    Enabled {
        selection: String,
        row: codegg_core::storage::WorktreePreference,
    },
    Model {
        model: String,
        row: codegg_core::storage::WorktreePreference,
    },
    Cleared(usize),
}

enum AdvisorWriteFailure {
    Refused(String),
    Storage(codegg_core::error::StorageError),
}

fn advisor_deadline_ms(advisor: Option<&crate::config::schema::AdvisorConfig>) -> u64 {
    advisor.map_or_else(
        || crate::config::schema::AdvisorConfig::default().resolved_deadline_ms(),
        crate::config::schema::AdvisorConfig::resolved_deadline_ms,
    )
}

fn format_advisor_status(
    scope: &crate::advisor::AdvisorScope,
    advisor: Option<&crate::config::schema::AdvisorConfig>,
    preferences: Result<&crate::advisor::AdvisorPreferences, &str>,
    resolution: Result<Option<(String, String)>, String>,
) -> Vec<String> {
    let mut lines = vec![scope.line()];
    let preferences = match preferences {
        Ok(preferences) => preferences,
        Err(reason) => {
            lines.push(
                "Advisor: unknown (the checkout preference store could not be read)".to_owned(),
            );
            lines.push(format!("Store: {reason}"));
            lines.push("State: unknown; an unreadable store is never reported as off".to_owned());
            lines.push(ADVISOR_FORWARDING_DISCLOSURE.to_owned());
            return lines;
        }
    };
    let selection = preferences.selection(advisor);
    let configured_model = || {
        selection
            .clone()
            .unwrap_or_else(|| "invalid model selection".to_owned())
    };
    let deadline = format!("Deadline: {}ms", advisor_deadline_ms(advisor));
    if !preferences.enabled(advisor) {
        lines.push("Advisor: off".to_owned());
        match selection {
            None => {
                lines.push("Reason: no advisor model is configured for this checkout".to_owned());
                lines.push("Fix: run /advisor and pick a model".to_owned());
            }
            Some(model) => {
                lines.push(format!("Model: {model}"));
                lines.push(
                    "Reason: a model is set but the advisor is not enabled for this checkout"
                        .to_owned(),
                );
                lines.push("Fix: run /advisor on (the model is kept)".to_owned());
            }
        }
    } else {
        match resolution {
            Ok(Some((provider_id, model))) => {
                lines.push("Advisor: on".to_owned());
                lines.push(format!("Model: {provider_id}/{model}"));
                lines.push(deadline);
                lines.push(format!(
                    "Source: {}",
                    if preferences.decides() {
                        "checkout preference"
                    } else {
                        "config"
                    }
                ));
            }
            Ok(None) => {
                lines.push("Advisor: configured but unresolvable".to_owned());
                lines.push(format!("Configured model: {}", configured_model()));
                lines.push(deadline);
                lines.push("Resolution: no model was resolved".to_owned());
            }
            Err(reason) => {
                lines.push("Advisor: configured but unresolvable".to_owned());
                lines.push(format!("Configured model: {}", configured_model()));
                lines.push(deadline);
                lines.push(format!("Resolution: {reason}"));
            }
        }
    }
    lines.push(ADVISOR_FORWARDING_DISCLOSURE.to_owned());
    lines
}

fn advisor_write_outcome(
    status: CommandOutcomeStatusDto,
    reason: String,
) -> (CommandOutcome, Option<CoreResponse>) {
    (
        CommandOutcome {
            status,
            summary: reason.clone(),
            lines: vec![reason],
            report: None,
        },
        None,
    )
}

fn advisor_enable_selection(
    advisor: Option<&crate::config::schema::AdvisorConfig>,
    preferences: &crate::advisor::AdvisorPreferences,
) -> Result<String, String> {
    preferences.selection(advisor).ok_or_else(|| {
        "no advisor model is configured for this checkout; run /advisor and pick a model".to_owned()
    })
}

/// Remove both advisor keys, so off and never-configured are one state (R2).
async fn clear_advisor_preferences(
    store: &codegg_core::storage::WorktreePreferences,
    scope: &crate::advisor::AdvisorScope,
) -> Result<usize, codegg_core::error::StorageError> {
    let Some((project_id, worktree_id)) = scope.checkout() else {
        return Ok(0);
    };
    let mut removed = 0;
    for key in [
        crate::advisor::ADVISOR_ENABLED_KEY,
        crate::advisor::ADVISOR_MODEL_KEY,
    ] {
        if store
            .delete_worktree_preference(project_id, worktree_id, key)
            .await?
        {
            removed += 1;
        }
    }
    Ok(removed)
}

async fn current_preference_revision(
    store: &codegg_core::storage::WorktreePreferences,
    scope: &crate::advisor::AdvisorScope,
    key: &str,
) -> String {
    let Some((project_id, worktree_id)) = scope.checkout() else {
        return "none".to_owned();
    };
    match store
        .get_worktree_preference(project_id, worktree_id, key)
        .await
    {
        Ok(Some(row)) => row.revision.to_string(),
        Ok(None) => "none".to_owned(),
        Err(error) => format!("unknown ({error})"),
    }
}

async fn advisor_write_refusal(
    store: &codegg_core::storage::WorktreePreferences,
    scope: &crate::advisor::AdvisorScope,
    key: &str,
    error: codegg_core::error::StorageError,
) -> (CommandOutcome, Option<CoreResponse>) {
    let message = error.to_string();
    let mut lines = vec![format!("Refused: {message}")];
    if matches!(error, codegg_core::error::StorageError::Conflict(_)) {
        let revision = current_preference_revision(store, scope, key).await;
        lines.push(format!("Current revision: {revision}"));
    }
    (
        CommandOutcome {
            status: CommandOutcomeStatusDto::Refused,
            summary: message,
            lines,
            report: None,
        },
        None,
    )
}

#[cfg(test)]
mod advisor_status_tests {
    use super::{
        build_inner_request, format_advisor_status, CommandContext, CommandEffect,
        CommandOutcomeStatusDto, ADVISOR_FORWARDING_DISCLOSURE,
    };
    use crate::advisor::{AdvisorPreferences, AdvisorScope};
    use crate::config::schema::AdvisorConfig;

    fn checkout_scope() -> AdvisorScope {
        AdvisorScope::Checkout {
            project_id: "project-1".to_owned(),
            worktree_id: "worktree-a".to_owned(),
        }
    }

    #[test]
    fn advisor_status_distinguishes_off_resolved_and_unresolvable() {
        let unconfigured = AdvisorPreferences::default();
        let off = format_advisor_status(
            &AdvisorScope::Config,
            None,
            Ok(&unconfigured),
            Err("unused".to_string()),
        );
        assert!(off.iter().any(|line| line == "Advisor: off"));
        assert!(off
            .iter()
            .any(|line| line == "Fix: run /advisor and pick a model"));
        assert!(off
            .iter()
            .any(|line| line == "Scope: config (no checkout preference)"));
        assert!(off.iter().any(|line| line == ADVISOR_FORWARDING_DISCLOSURE));
        assert!(off
            .iter()
            .all(|line| !line.contains("Maximum consultations per turn")));

        let resolved_config = AdvisorConfig {
            model: Some("reviewer/model-a".to_string()),
            ..Default::default()
        };
        let resolved = format_advisor_status(
            &checkout_scope(),
            Some(&resolved_config),
            Ok(&unconfigured),
            Ok(Some(("reviewer".to_string(), "model-a".to_string()))),
        );
        assert!(resolved.iter().any(|line| line == "Advisor: on"));
        assert!(resolved
            .iter()
            .any(|line| line == "Model: reviewer/model-a"));
        assert!(resolved.iter().any(|line| line == "Deadline: 300000ms"));
        assert!(resolved
            .iter()
            .all(|line| !line.contains("Maximum consultations per turn")));
        assert!(resolved
            .iter()
            .any(|line| line.contains("including tool results")));

        let unresolved_config = AdvisorConfig {
            model: Some("reviewer/missing".to_string()),
            ..Default::default()
        };
        let unresolved = format_advisor_status(
            &checkout_scope(),
            Some(&unresolved_config),
            Ok(&unconfigured),
            Err("provider model catalog is unavailable".to_string()),
        );
        assert!(unresolved
            .iter()
            .any(|line| line == "Advisor: configured but unresolvable"));
        assert!(unresolved
            .iter()
            .any(|line| line == "Configured model: reviewer/missing"));
        assert!(unresolved.iter().any(|line| line == "Deadline: 300000ms"));
        assert!(unresolved
            .iter()
            .all(|line| !line.contains("Maximum consultations per turn")));
        assert!(unresolved
            .iter()
            .any(|line| line.contains("including tool results")));
        assert!(unresolved
            .iter()
            .any(|line| line.contains("catalog is unavailable")));
    }

    #[test]
    fn advisor_status_refuses_extra_arguments_as_unreadable() {
        let request = |form: &'static str, argument: &'static str| {
            build_inner_request(
                "advisor",
                form,
                &CommandContext {
                    project_id: "project",
                    workspace_id: "workspace",
                    session_id: Some("session"),
                    turn_id: None,
                    argument,
                    authority: None,
                },
            )
        };
        // The bare form is the frontend's picker, so the daemon serves no row.
        assert!(request("", "unexpected").is_none());
        assert!(matches!(
            request("status", "unexpected"),
            Some(CommandEffect::UnreadableArgument)
        ));
        assert!(matches!(
            request("on", "unexpected"),
            Some(CommandEffect::UnreadableArgument)
        ));
        assert!(matches!(
            request("off", "unexpected"),
            Some(CommandEffect::UnreadableArgument)
        ));
        assert!(matches!(
            request("model", "vendor/model unexpected"),
            Some(CommandEffect::UnreadableArgument)
        ));
    }

    #[test]
    fn the_advisor_verbs_are_served_and_the_picker_is_not() {
        let request = |form: &'static str, argument: &'static str| {
            build_inner_request(
                "advisor",
                form,
                &CommandContext {
                    project_id: "project",
                    workspace_id: "workspace",
                    session_id: Some("session"),
                    turn_id: None,
                    argument,
                    authority: None,
                },
            )
        };
        assert!(
            request("", "").is_none(),
            "the bare form opens the frontend's picker"
        );
        assert!(matches!(
            request("status", ""),
            Some(CommandEffect::AdvisorStatus)
        ));
        assert!(matches!(
            request("on", ""),
            Some(CommandEffect::AdvisorSetEnabled {
                enabled: true,
                expected_revision: None
            })
        ));
        assert!(matches!(
            request("off", "7"),
            Some(CommandEffect::AdvisorSetEnabled {
                enabled: false,
                expected_revision: Some(7)
            })
        ));
        assert!(matches!(
            request("model", "vendor/model-a"),
            Some(CommandEffect::AdvisorSetModel {
                model,
                expected_revision: None
            }) if model == "vendor/model-a"
        ));
        assert!(matches!(
            request("model", "vendor/model-a 3"),
            Some(CommandEffect::AdvisorSetModel {
                expected_revision: Some(3),
                ..
            })
        ));
        assert!(matches!(
            request("model", ""),
            Some(CommandEffect::UnreadableArgument)
        ));
    }

    #[test]
    fn an_unreadable_preference_store_is_reported_and_never_as_off() {
        let lines =
            format_advisor_status(&checkout_scope(), None, Err("database is locked"), Ok(None));
        assert!(
            lines.iter().any(|line| line.contains("could not be read")),
            "the store failure must be named, got {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line == "Advisor: off"),
            "an unreadable store is never reported as off, got {lines:?}"
        );
        assert!(lines.iter().any(|line| line.contains("database is locked")));
        assert!(lines
            .iter()
            .any(|line| line == ADVISOR_FORWARDING_DISCLOSURE));
        assert!(lines
            .iter()
            .any(|line| line == "Scope: checkout worktree-a of project project-1"));
    }

    #[test]
    fn advisor_status_reads_the_checkout_before_the_config_block() {
        let model_only = AdvisorPreferences {
            model: Some(codegg_core::storage::WorktreePreference {
                project_id: "project-1".to_owned(),
                worktree_id: "worktree-a".to_owned(),
                key: crate::advisor::ADVISOR_MODEL_KEY.to_owned(),
                value: "vendor/reviewer".to_owned(),
                revision: 1,
                updated_at: 0,
            }),
            ..Default::default()
        };
        let off = format_advisor_status(&checkout_scope(), None, Ok(&model_only), Ok(None));
        assert!(off.iter().any(|line| line == "Advisor: off"));
        assert!(off.iter().any(|line| line == "Model: vendor/reviewer"));
        assert!(off
            .iter()
            .any(|line| line == "Fix: run /advisor on (the model is kept)"));
        assert!(off.iter().any(|line| line == ADVISOR_FORWARDING_DISCLOSURE));

        let enabled = AdvisorPreferences {
            enabled: Some(codegg_core::storage::WorktreePreference {
                project_id: "project-1".to_owned(),
                worktree_id: "worktree-a".to_owned(),
                key: crate::advisor::ADVISOR_ENABLED_KEY.to_owned(),
                value: "true".to_owned(),
                revision: 2,
                updated_at: 0,
            }),
            ..model_only
        };
        let on = format_advisor_status(
            &checkout_scope(),
            Some(&AdvisorConfig {
                model: Some("other/model".to_owned()),
                ..Default::default()
            }),
            Ok(&enabled),
            Ok(Some(("vendor".to_owned(), "reviewer".to_owned()))),
        );
        assert!(on.iter().any(|line| line == "Advisor: on"));
        assert!(on.iter().any(|line| line == "Model: vendor/reviewer"));
        assert!(on.iter().any(|line| line == "Source: checkout preference"));
        assert!(on.iter().any(|line| line == "Deadline: 300000ms"));
        assert!(on.iter().any(|line| line == ADVISOR_FORWARDING_DISCLOSURE));
    }

    #[test]
    fn advisor_on_without_a_model_refuses_and_names_the_picker() {
        let refusal = super::advisor_enable_selection(None, &AdvisorPreferences::default())
            .expect_err("no model must refuse");
        assert!(
            refusal.contains("run /advisor and pick a model"),
            "the refusal must name the picker, got {refusal:?}"
        );
        let config = AdvisorConfig {
            model: Some("vendor/reviewer".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            super::advisor_enable_selection(Some(&config), &AdvisorPreferences::default())
                .expect("the config block names a model"),
            "vendor/reviewer"
        );
    }

    async fn preference_pool() -> sqlx::SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect to the preference store");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrate the preference schema");
        pool
    }

    #[tokio::test]
    async fn advisor_off_clears_both_keys_of_its_checkout_only() {
        let store = codegg_core::storage::WorktreePreferences::new(preference_pool().await);
        store
            .set_worktree_preference(
                "project-1",
                "worktree-a",
                crate::advisor::ADVISOR_ENABLED_KEY,
                "true",
                None,
            )
            .await
            .expect("enable checkout a");
        store
            .set_worktree_preference(
                "project-1",
                "worktree-a",
                crate::advisor::ADVISOR_MODEL_KEY,
                "vendor/reviewer",
                None,
            )
            .await
            .expect("set a model on checkout a");
        store
            .set_worktree_preference(
                "project-1",
                "worktree-b",
                crate::advisor::ADVISOR_ENABLED_KEY,
                "true",
                None,
            )
            .await
            .expect("enable checkout b");

        let removed = super::clear_advisor_preferences(&store, &checkout_scope())
            .await
            .expect("clear checkout a");
        assert_eq!(removed, 2, "off removes the enabled and the model row");
        assert!(
            crate::advisor::read_preferences(&store, &checkout_scope())
                .await
                .expect("read cleared checkout")
                .enabled
                .is_none(),
            "no advisor row survives /advisor off"
        );
        let other = crate::advisor::read_preferences(
            &store,
            &AdvisorScope::Checkout {
                project_id: "project-1".to_owned(),
                worktree_id: "worktree-b".to_owned(),
            },
        )
        .await
        .expect("read checkout b");
        assert!(
            other.enabled.is_some(),
            "clearing one checkout must not touch another"
        );
        assert_eq!(
            super::clear_advisor_preferences(&store, &checkout_scope())
                .await
                .expect("clear an already clear checkout"),
            0
        );
    }

    #[tokio::test]
    async fn a_stale_preference_write_is_refused_with_the_current_revision() {
        let store = codegg_core::storage::WorktreePreferences::new(preference_pool().await);
        store
            .set_worktree_preference(
                "project-1",
                "worktree-a",
                crate::advisor::ADVISOR_MODEL_KEY,
                "vendor/reviewer",
                None,
            )
            .await
            .expect("create the model row");
        let error = store
            .set_worktree_preference(
                "project-1",
                "worktree-a",
                crate::advisor::ADVISOR_MODEL_KEY,
                "vendor/other",
                Some(0),
            )
            .await
            .expect_err("a stale revision must be refused");
        let (outcome, response) = super::advisor_write_refusal(
            &store,
            &checkout_scope(),
            crate::advisor::ADVISOR_MODEL_KEY,
            error,
        )
        .await;
        assert!(response.is_none());
        assert_eq!(outcome.status, CommandOutcomeStatusDto::Refused);
        assert!(
            outcome
                .lines
                .iter()
                .any(|line| line == "Current revision: 1"),
            "the refusal reports the typed current revision, got {:?}",
            outcome.lines
        );
        assert_eq!(
            store
                .get_worktree_preference(
                    "project-1",
                    "worktree-a",
                    crate::advisor::ADVISOR_MODEL_KEY
                )
                .await
                .expect("re-read the row")
                .expect("the row survives the refusal")
                .value,
            "vendor/reviewer",
            "a refused write must not change the stored value"
        );
    }
}

impl CoreDaemon {
    /// The `commands` request family.
    pub(crate) async fn handle_command_request(
        &self,
        request: CoreRequest,
        request_id: &str,
        trusted_client_id: &str,
        authority: codegg_core::transport_auth::RequestAuthorityContext,
        authz_decision: codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CoreResponse, AppError> {
        match request {
            CoreRequest::CommandCatalog { scope } => Ok(CoreResponse::CommandCatalog {
                catalog: self.command_catalog_dto(&scope)?,
            }),
            CoreRequest::CommandExecute { request } => {
                let result = self
                    .execute_command(
                        &request,
                        request_id,
                        trusted_client_id,
                        &authority,
                        &authz_decision,
                    )
                    .await?;
                Ok(CoreResponse::CommandExecute { result })
            }
            _ => {
                tracing::warn!("Unhandled CoreRequest variant");
                Ok(CoreResponse::Error {
                    code: "unimplemented".to_string(),
                    message: "This request type is not yet implemented".to_string(),
                })
            }
        }
    }

    /// Build the catalog DTO.
    ///
    /// An over-bound catalog is **refused**, never truncated: the daemon
    /// will not hand a frontend a silently shortened command list.
    fn command_catalog_dto(
        &self,
        _scope: &crate::protocol::core::CommandCatalogScopeDto,
    ) -> Result<CommandCatalogDto, AppError> {
        let catalog = the_catalog();
        if let Err(error) = command_catalog::check_catalog_bounds(catalog) {
            return Err(AppError::Other(anyhow::anyhow!(
                "{REFUSAL_CATALOG_OVER_BOUND}: {error}"
            )));
        }
        let commands = catalog
            .commands
            .iter()
            .map(|command| CommandDescriptorDto {
                command_id: command.command_id.to_string(),
                name: command.name.to_string(),
                aliases: command
                    .aliases
                    .iter()
                    .map(|alias| (*alias).to_string())
                    .collect(),
                description: command.description.to_string(),
                domain: command.domain.to_string(),
                kind: command_kind_dto(command.kind),
                capability: command
                    .capability
                    .map(|capability| capability.as_str().to_string()),
                forms: command
                    .forms
                    .iter()
                    .map(|form| CommandFormDto {
                        form: form.form.to_string(),
                        kind: command_kind_dto(form.kind),
                        argument_hint: form.argument_hint.to_string(),
                        argument_required: form.argument_required,
                        // The daemon serves exactly the forms its effect
                        // table has a row for. A frontend-effect form has no
                        // row: the frontend owns it.
                        daemon_served: serves_form(command.command_id, form.form),
                        // The action the frontend performs.
                        action: codegg_core::frontend_action::action_for_form(
                            command.command_id,
                            form.form,
                        )
                        .map(|action| action.as_str().to_string()),
                    })
                    .collect(),
            })
            .collect();
        Ok(CommandCatalogDto {
            catalog_version: catalog.version,
            commands,
        })
    }

    /// Resolve the authority an effect is authorized against, when the effect
    /// acts on an identity the caller named.
    async fn resolve_command_authority(
        &self,
        command_id: &str,
        form: &str,
        argument: &str,
    ) -> Option<crate::shell::daemon::HumanShellRunScope> {
        if command_id != "shell" || form != "kill" {
            return None;
        }
        let run_id = argument_identifier(argument);
        if run_id.is_empty() {
            return None;
        }
        self.human_shell_runs.scope_for(run_id).await
    }

    /// Execute one daemon-effect command form.
    async fn execute_command(
        &self,
        request: &CommandExecuteRequestDto,
        request_id: &str,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
        _authz_decision: &codegg_core::authorization::AuthorizationDecision,
    ) -> Result<CommandExecuteResultDto, AppError> {
        let started_at_ms = chrono::Utc::now().timestamp_millis();

        // The catalog version is checked first: a stale request is refused
        // with the current version so the frontend refetches rather than
        // guessing which command it is running.
        if request.catalog_version != catalog_version() {
            return Ok(refusal(
                &request.command_id,
                REFUSAL_STALE_CATALOG,
                format!(
                    "catalog version {} is current; refetch and re-issue",
                    catalog_version()
                ),
                started_at_ms,
            ));
        }

        let Some(command) = find_by_command_id(&request.command_id) else {
            return Ok(refusal(
                &request.command_id,
                REFUSAL_UNKNOWN_COMMAND,
                format!("no command named {}", request.command_id),
                started_at_ms,
            ));
        };

        let Some(form) = command.forms.iter().find(|form| form.form == request.form) else {
            return Ok(refusal(
                &request.command_id,
                REFUSAL_UNKNOWN_FORM,
                format!("{} has no form named {}", command.name, request.form),
                started_at_ms,
            ));
        };

        // A frontend effect never reaches the daemon: the frontend owns it,
        // and this refusal produces no run.
        if form.kind != CommandKind::DaemonEffect {
            return Ok(refusal(
                &request.command_id,
                REFUSAL_NOT_DAEMON_EFFECT,
                format!("the form named {} is a frontend effect", request.form),
                started_at_ms,
            ));
        }

        if request.argument.len() > bounds::MAX_ARGUMENT_BYTES {
            return Ok(refusal(
                &request.command_id,
                REFUSAL_ARGUMENT_TOO_LONG,
                format!(
                    "argument is {} bytes, over the {} byte bound",
                    request.argument.len(),
                    bounds::MAX_ARGUMENT_BYTES
                ),
                started_at_ms,
            ));
        }

        // The capability is a property of the catalog entry, never a
        // client-supplied widening. The request DTO carries no capability
        // field at all, so there is nothing for a client to widen.
        match command.capability {
            Some(CommandCapability::CommandExecute) => {}
            _ => {
                return Ok(refusal(
                    &request.command_id,
                    REFUSAL_CAPABILITY_REQUIRED,
                    format!("{} names no command.execute capability", command.name),
                    started_at_ms,
                ));
            }
        }

        // The effect table is the daemon's own map from a command form to the
        // request that serves it. A form with no row is refused: the daemon
        // does not guess what a command means.
        //
        // The daemon resolves the binding before the row is built.
        let resolved_authority = self
            .resolve_command_authority(command.command_id, form.form, &request.argument)
            .await;
        let command_authority = resolved_authority.as_ref().map(|scope| CommandAuthority {
            project_id: scope.project_id.as_str(),
            workspace_id: scope.workspace_id.as_str(),
            session_id: scope.session_id.as_deref(),
        });
        // A row that steers a turn names the turn the session runs.
        let active_turn_id = match request.scope.session_id.as_deref() {
            Some(session_id) => match self.sessions.get(session_id) {
                Some(runtime) => runtime
                    .active_turn
                    .read()
                    .await
                    .as_ref()
                    .map(|handle| handle.turn_id.clone()),
                None => None,
            },
            None => None,
        };
        // The cancel names the review run's turn.
        let turn_id = match request.command_id.as_str() {
            "security_review_cancel" => match request.scope.session_id.as_deref() {
                Some(session_id) => self.security_reviews.running_turn_id(session_id),
                None => None,
            },
            _ => active_turn_id,
        };
        let ctx = CommandContext {
            project_id: &request.scope.project_id,
            workspace_id: &request.scope.workspace_id,
            session_id: request.scope.session_id.as_deref(),
            turn_id: turn_id.as_deref(),
            argument: &request.argument,
            authority: command_authority,
        };
        let effect = build_inner_request(command.command_id, form.form, &ctx);
        match effect.as_ref() {
            None => {
                return Ok(refusal(
                    &request.command_id,
                    REFUSAL_COMMAND_NOT_SERVED,
                    format!("the daemon does not serve {} yet", command.name),
                    started_at_ms,
                ))
            }
            Some(CommandEffect::NeedsSession) => {
                return Ok(refusal(
                    &request.command_id,
                    REFUSAL_NO_SESSION,
                    format!(
                        "{} acts on a session and the request named none",
                        command.name
                    ),
                    started_at_ms,
                ))
            }
            Some(CommandEffect::UnreadableArgument) => {
                // The daemon serves this form. The caller's argument is
                // what it cannot read, and saying so is the difference
                // between a fixable call and a missing capability.
                return Ok(refusal(
                    &request.command_id,
                    REFUSAL_ARGUMENT_UNREADABLE,
                    format!("{} takes an argument the daemon cannot read", command.name),
                    started_at_ms,
                ));
            }
            Some(
                CommandEffect::Ready(_)
                | CommandEffect::Research { .. }
                | CommandEffect::ChatSend
                | CommandEffect::StartTurn
                | CommandEffect::AdvisorStatus
                | CommandEffect::AdvisorSetEnabled { .. }
                | CommandEffect::AdvisorSetModel { .. },
            ) => {}
        }

        // The daemon audits every daemon-effect command as a
        // canonical `Run` (ADR-0052), and the run lands in the
        // **workspace's own** run store — `<workspace_root>/.codegg/runs`.
        // An absent identity is unbound; malformed or stale identities keep
        // the resolver's reason. Neither may fall back to daemon cwd or a
        // daemon-global run store.
        let workspace_root = match self.command_workspace_root(&request.scope).await {
            CommandWorkspaceRoot::Bound(root) => root,
            CommandWorkspaceRoot::Unbound => {
                return Ok(workspace_binding_refusal(
                    &request.command_id,
                    "is unbound because the scope omitted its project or workspace identity"
                        .to_string(),
                    started_at_ms,
                ));
            }
            CommandWorkspaceRoot::Unresolvable(reason) => {
                return Ok(workspace_binding_refusal(
                    &request.command_id,
                    format!("could not be resolved by the daemon: {reason}"),
                    started_at_ms,
                ));
            }
        };
        let workspace_store;
        let store: &dyn RunStore = match self.run_store.as_ref() {
            Some(store) => store.as_ref(),
            None => {
                workspace_store = codegg_core::run_store::FsRunStore::new(
                    crate::work_plan_repository_binding::run_store_root(&workspace_root),
                );
                &workspace_store
            }
        };

        let draft = RunDraft {
            kind: RunKind::Command,
            invocation: RunInvocation {
                command: format!("/{}", command.command_id),
                argv: Some(vec![
                    command.command_id.to_string(),
                    form.form.to_string(),
                    request.argument.clone(),
                ]),
                script_hash: None,
            },
            session_id: None,
            parent_run_id: None,
            workspace_root: workspace_root.clone(),
            cwd: workspace_root.clone(),
            backend: BackendRecord {
                family: "command".to_string(),
                detail: Some(command.command_id.to_string()),
            },
            risk: RiskRecord {
                level: "low".to_string(),
                has_subprocess: false,
                has_git_mutation: false,
                has_destructive_mutation: false,
            },
            planned_backend: Some(PlannedBackend::NativeTool),
            actual_backend: Some(ActualBackend::NativeTool),
            ownership: RunOwnership::Caller,
            asset_provenance: None,
        };

        let handle = match store.begin_run(draft).await {
            Ok(handle) => handle,
            Err(error) => {
                return Ok(refusal(
                    &request.command_id,
                    REFUSAL_RUN_STORE_UNAVAILABLE,
                    format!("the run could not be opened: {error}"),
                    started_at_ms,
                ));
            }
        };
        let run_id = handle.run_id.as_str().to_string();

        let (outcome, inner) = match effect {
            Some(CommandEffect::AdvisorStatus) => {
                let lines = self
                    .advisor_status_lines(request.scope.session_id.as_deref())
                    .await;
                let summary = lines
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Advisor: off".into());
                (
                    CommandOutcome {
                        status: CommandOutcomeStatusDto::Completed,
                        summary,
                        lines,
                        report: None,
                    },
                    None,
                )
            }
            Some(CommandEffect::AdvisorSetEnabled {
                enabled,
                expected_revision,
            }) => {
                self.dispatch_advisor_write(
                    request.scope.session_id.as_deref(),
                    AdvisorWrite::Enabled { enabled },
                    expected_revision,
                )
                .await
            }
            Some(CommandEffect::AdvisorSetModel {
                model,
                expected_revision,
            }) => {
                self.dispatch_advisor_write(
                    request.scope.session_id.as_deref(),
                    AdvisorWrite::Model { model },
                    expected_revision,
                )
                .await
            }
            // Everything else preflight admits is daemon-owned work that
            // `dispatch_command_effect` builds and runs: the JSON ready shapes,
            // plus the three effects main's hierarchy added that carry their own
            // request. The arm lists them explicitly so the set here and the
            // preflight set above stay the same set.
            Some(
                CommandEffect::Ready(_)
                | CommandEffect::Research { .. }
                | CommandEffect::ChatSend
                | CommandEffect::StartTurn,
            ) => {
                self.dispatch_command_effect(
                    command.command_id,
                    form.form,
                    &workspace_root,
                    &ctx,
                    request_id,
                    trusted_client_id,
                    authority,
                )
                .await
            }
            _ => unreachable!("non-executable command effect passed preflight"),
        };

        let completed_at_ms = chrono::Utc::now().timestamp_millis();
        let run_status = match outcome.status {
            CommandOutcomeStatusDto::Completed => RunStatus::Complete,
            CommandOutcomeStatusDto::Refused => RunStatus::Failed,
            CommandOutcomeStatusDto::Failed => RunStatus::Failed,
            CommandOutcomeStatusDto::Cancelled => RunStatus::Cancelled,
        };
        let completion = RunCompletion {
            status: run_status,
            completed_at: chrono::Utc::now(),
            permissions: Vec::new(),
            sandbox: None,
            projection: None,
            changes: Vec::new(),
            rerun: None,
            actual_backend: Some(ActualBackend::NativeTool),
            fallback: None,
            remote_resources: None,
        };
        if let Err(error) = store.complete_run(handle, completion).await {
            tracing::warn!(
                run_id = %run_id,
                error = %error,
                "M007-D: the command run could not be closed"
            );
        }

        if outcome.lines.len() > bounds::MAX_RESULT_LINES {
            return Ok(refusal(
                &request.command_id,
                REFUSAL_RESULT_OVER_BOUND,
                format!(
                    "the result carries {} lines, over the {} line bound",
                    outcome.lines.len(),
                    bounds::MAX_RESULT_LINES
                ),
                started_at_ms,
            ));
        }
        let serialized = serde_json::to_string(&outcome.lines).unwrap_or_default();
        if serialized.len() > bounds::MAX_RESULT_BYTES {
            return Ok(refusal(
                &request.command_id,
                REFUSAL_RESULT_OVER_BOUND,
                format!(
                    "the result serializes to {} bytes, over the {} byte bound",
                    serialized.len(),
                    bounds::MAX_RESULT_BYTES
                ),
                started_at_ms,
            ));
        }

        Ok(CommandExecuteResultDto {
            run_id,
            command_id: request.command_id.clone(),
            status: outcome.status,
            summary: outcome.summary,
            lines: outcome.lines,
            report: outcome.report,
            started_at_ms,
            completed_at_ms,
            // The inner response travels verbatim: the daemon owns the
            // effect and the authoritative data, and the frontend keeps the
            // formatting by rendering the response it already knows how to
            // render.
            response: inner.and_then(|response| serde_json::to_value(response).ok()),
        })
    }

    /// Missing identity is distinct from an identity the resolver cannot
    /// validate. Lookup is catalog-only: it never registers a path.
    async fn command_workspace_root(
        &self,
        scope: &crate::protocol::core::CommandCatalogScopeDto,
    ) -> CommandWorkspaceRoot {
        if scope.project_id.is_empty() || scope.workspace_id.is_empty() {
            return CommandWorkspaceRoot::Unbound;
        }
        let request = match codegg_core::context::ProjectContextRequest::from_raw(
            &scope.project_id,
            &scope.workspace_id,
            scope.session_id.as_deref(),
        ) {
            Ok(request) => request,
            Err(error) => return CommandWorkspaceRoot::Unresolvable(error.to_string()),
        };
        let Some(resolver) = self.context_resolver.as_ref() else {
            return CommandWorkspaceRoot::Unresolvable(
                "the project context resolver is unavailable".to_string(),
            );
        };
        match resolver.resolve(request).await {
            Ok(context) => CommandWorkspaceRoot::Bound(context.workspace_root),
            Err(error) => CommandWorkspaceRoot::Unresolvable(error.to_string()),
        }
    }

    async fn dispatch_start_turn_effect(
        &self,
        workspace_root: &std::path::Path,
        ctx: &CommandContext<'_>,
        request_id: &str,
        trusted_client_id: &str,
    ) -> (CommandOutcome, Option<CoreResponse>) {
        let Some(session_id) = ctx.session_id else {
            let response = CoreResponse::Error {
                code: REFUSAL_NO_SESSION.to_string(),
                message: "this command needs a bound session".to_string(),
            };
            return (summarize(&response), Some(response));
        };
        let (model, agents, draft_messages) = match self
            .resolve_prompt_submit_composition(session_id, ctx.argument)
            .await
        {
            Ok(composed) => composed,
            Err(error) => {
                let response = error.into_core_response();
                return (summarize(&response), Some(response));
            }
        };
        let Some(pool) = self.pool.clone() else {
            let response = CoreResponse::Error {
                code: "session_storage_unavailable".to_string(),
                message: "durable session storage is required to resume the transcript".to_string(),
            };
            return (summarize(&response), Some(response));
        };
        let history = match crate::session::MessageStore::new(pool)
            .list(session_id)
            .await
        {
            Ok(history) => history,
            Err(error) => {
                let response = CoreResponse::Error {
                    code: "transcript_unavailable".to_string(),
                    message: format!("the persisted session transcript could not be read: {error}"),
                };
                return (summarize(&response), Some(response));
            }
        };
        let artifact_store = crate::context::artifact::FileArtifactStore::new(workspace_root);
        let messages = compose_start_turn_messages(&history, draft_messages, &artifact_store).await;
        let inner = CoreRequest::TurnSubmit {
            session_id: session_id.to_string(),
            text: ctx.argument.to_string(),
            plan_mode: false,
            model,
            agents,
            current_agent_idx: 0,
            messages,
            reasoning: None,
            // `/start` resumes only the persisted transcript; shell promotions stay explicit.
            human_shell_promotion_ids: Vec::new(),
        };
        let envelope = crate::core::new_request(format!("{request_id}-start-turn"), inner);
        let response = self
            .handle_request_for_client(envelope, trusted_client_id)
            .await
            .unwrap_or_else(|error| CoreResponse::Error {
                code: "command_effect_failed".to_string(),
                message: format!("the command's turn could not be submitted: {error}"),
            });
        (summarize(&response), Some(response))
    }

    async fn dispatch_chat_send_effect(
        &self,
        ctx: &CommandContext<'_>,
        request_id: &str,
        trusted_client_id: &str,
    ) -> (CommandOutcome, Option<CoreResponse>) {
        let ensure = crate::core::new_request(
            format!("{request_id}-chat-channel"),
            CoreRequest::ChatChannelEnsure {
                project_id: ctx.project_id.to_string(),
                name: None,
            },
        );
        let ensured = match self
            .handle_request_for_client(ensure, trusted_client_id)
            .await
        {
            Ok(response) => response,
            Err(error) => CoreResponse::Error {
                code: "command_effect_failed".to_string(),
                message: format!("the chat channel could not be ensured: {error}"),
            },
        };
        let CoreResponse::ChatChannel { channel } = &ensured else {
            return (summarize(&ensured), Some(ensured));
        };

        let body = ctx.argument.trim();
        let send = crate::core::new_request(
            format!("{request_id}-chat-send"),
            CoreRequest::ChatSend {
                channel_id: channel.channel_id.clone(),
                body: body.to_string(),
                reply_to: None,
                thread_root: None,
                mentions: command_chat_mentions(body),
                references: Vec::new(),
                idempotency_key: Some(uuid::Uuid::new_v4().to_string()),
            },
        );
        let response = match self
            .handle_request_for_client(send, trusted_client_id)
            .await
        {
            Ok(response) => response,
            Err(error) => CoreResponse::Error {
                code: "command_effect_failed".to_string(),
                message: format!("the chat message could not be sent: {error}"),
            },
        };
        (summarize(&response), Some(response))
    }

    async fn dispatch_research_effect(
        &self,
        workspace_root: std::path::PathBuf,
        question: String,
        mode: crate::research::types::ResearchMode,
        depth: crate::research::types::ResearchDepth,
    ) -> (CommandOutcome, Option<CoreResponse>) {
        let service = crate::research::service::ResearchService::new(workspace_root);
        let service = match self.deps.search_runtime.as_ref() {
            Some(runtime) => service.with_search_runtime(runtime.clone()),
            None => service,
        };
        match service.answer_for_agent(&question, mode, depth).await {
            Ok(answer) => {
                // One bounded line: the compact answer shape, under the result bound.
                let mut chars = answer.chars();
                let mut output = chars.by_ref().take(10_000).collect::<String>();
                if chars.next().is_some() {
                    output.push_str(
                        "
…[truncated]",
                    );
                }
                (
                    CommandOutcome {
                        status: CommandOutcomeStatusDto::Completed,
                        summary: "research completed".to_string(),
                        lines: vec![output],
                        report: None,
                    },
                    None,
                )
            }
            Err(error) => {
                let message = format!("research failed: {error}");
                (
                    CommandOutcome {
                        status: CommandOutcomeStatusDto::Failed,
                        summary: message.clone(),
                        lines: vec![message.clone()],
                        report: None,
                    },
                    Some(CoreResponse::Error {
                        code: "research_failed".to_string(),
                        message,
                    }),
                )
            }
        }
    }

    /// The checkout the session's own durable record binds, never the caller's.
    async fn checkout_preference_scope(
        &self,
        session_id: Option<&str>,
    ) -> Result<crate::advisor::AdvisorScope, String> {
        let Some(session_id) = session_id else {
            return Ok(crate::advisor::AdvisorScope::Config);
        };
        let Some(pool) = self.pool.clone() else {
            return Ok(crate::advisor::AdvisorScope::Config);
        };
        let storage = codegg_core::project_storage::ProjectStorage::new(pool);
        let binding = storage
            .session_binding(session_id)
            .await
            .map_err(|error| error.to_string())?;
        let Some(workspace_id) = binding
            .filter(|binding| {
                binding.status == codegg_core::project_storage::BindingStatus::Resolved
            })
            .and_then(|binding| binding.workspace_id)
        else {
            return Ok(crate::advisor::AdvisorScope::Config);
        };
        match storage.resolve_worktree_scope(&workspace_id).await {
            Ok(Some((project_id, worktree_id))) => Ok(crate::advisor::AdvisorScope::Checkout {
                project_id,
                worktree_id,
            }),
            Ok(None) => Ok(crate::advisor::AdvisorScope::Config),
            Err(error) => Err(error.to_string()),
        }
    }

    async fn advisor_registry(
        &self,
        config: &crate::config::schema::Config,
    ) -> crate::provider::ProviderRegistry {
        let locators = match self.pool.as_ref() {
            Some(pool) => {
                crate::core::session_selection::pool_connection_credential_locators(pool).await
            }
            None => Vec::new(),
        };
        let mut registry = crate::provider::ProviderRegistry::new();
        crate::provider::register_builtin_with_config_connections(
            &mut registry,
            config,
            &locators,
            None,
        );
        registry
    }

    async fn advisor_turn_provider_id(&self, session_id: Option<&str>) -> String {
        match (self.selection_service.as_ref(), session_id) {
            (Some(service), Some(session_id)) => match service.get(session_id).await {
                Ok(crate::protocol::provider::SessionSelectionDto::Selected {
                    connection, ..
                }) => connection.provider_kind.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }

    async fn advisor_preferences(
        &self,
        scope: &crate::advisor::AdvisorScope,
    ) -> Result<crate::advisor::AdvisorPreferences, String> {
        let Some(pool) = self.pool.clone() else {
            return Ok(crate::advisor::AdvisorPreferences::default());
        };
        crate::advisor::read_preferences(
            &codegg_core::storage::WorktreePreferences::new(pool),
            scope,
        )
        .await
        .map_err(|error| error.to_string())
    }

    /// The status form: the checkout preference first, the config block second.
    async fn advisor_status_lines(&self, session_id: Option<&str>) -> Vec<String> {
        let config = super::load_config_or_default();
        let scope = match self.checkout_preference_scope(session_id).await {
            Ok(scope) => scope,
            Err(reason) => {
                return format_advisor_status(
                    &crate::advisor::AdvisorScope::Config,
                    config.advisor.as_ref(),
                    Err(&reason),
                    Ok(None),
                )
            }
        };
        let preferences = match self.advisor_preferences(&scope).await {
            Ok(preferences) => preferences,
            Err(reason) => {
                return format_advisor_status(
                    &scope,
                    config.advisor.as_ref(),
                    Err(&reason),
                    Ok(None),
                )
            }
        };
        if !preferences.enabled(config.advisor.as_ref()) {
            return format_advisor_status(
                &scope,
                config.advisor.as_ref(),
                Ok(&preferences),
                Ok(None),
            );
        }
        let resolution = tokio::time::timeout(ADVISOR_STATUS_TIMEOUT, async {
            let registry = self.advisor_registry(&config).await;
            let turn_provider_id = self.advisor_turn_provider_id(session_id).await;
            let advisor_session = session_id.map(std::sync::Arc::from);
            crate::advisor::resolve_effective(
                config.advisor.as_ref(),
                &preferences,
                &registry,
                &turn_provider_id,
                advisor_session,
            )
            .await
            .map(|resolved| resolved.map(|resolved| (resolved.provider_id, resolved.model)))
            .map_err(|error| error.to_string())
        })
        .await;
        let resolution = match resolution {
            Ok(resolution) => resolution,
            Err(_) => Err("provider status resolution exceeded the 5-second bound".to_string()),
        };
        format_advisor_status(
            &scope,
            config.advisor.as_ref(),
            Ok(&preferences),
            resolution,
        )
    }

    async fn dispatch_advisor_write(
        &self,
        session_id: Option<&str>,
        write: AdvisorWrite,
        expected_revision: Option<i64>,
    ) -> (CommandOutcome, Option<CoreResponse>) {
        let config = super::load_config_or_default();
        let scope = match self.checkout_preference_scope(session_id).await {
            Ok(scope) => scope,
            Err(reason) => {
                return advisor_write_outcome(
                    CommandOutcomeStatusDto::Refused,
                    format!("the checkout preference store could not be read: {reason}"),
                )
            }
        };
        let Some((project_id, worktree_id)) = scope.checkout() else {
            return advisor_write_outcome(
                CommandOutcomeStatusDto::Refused,
                "the session's workspace is not bound to a checkout, so this preference has no \
                 checkout to be scoped to"
                    .to_owned(),
            );
        };
        let Some(pool) = self.pool.clone() else {
            return advisor_write_outcome(
                CommandOutcomeStatusDto::Refused,
                "the daemon has no session storage, so the checkout preference cannot be stored"
                    .to_owned(),
            );
        };
        let (project_id, worktree_id) = (project_id.to_owned(), worktree_id.to_owned());
        let store = codegg_core::storage::WorktreePreferences::new(pool);
        let key = match &write {
            AdvisorWrite::Enabled { .. } => crate::advisor::ADVISOR_ENABLED_KEY,
            AdvisorWrite::Model { .. } => crate::advisor::ADVISOR_MODEL_KEY,
        };
        let bounded = tokio::time::timeout(ADVISOR_STATUS_TIMEOUT, async {
            let preferences = crate::advisor::read_preferences(&store, &scope)
                .await
                .map_err(|error| AdvisorWriteFailure::Refused(error.to_string()))?;
            match &write {
                AdvisorWrite::Enabled { enabled: false } => {
                    clear_advisor_preferences(&store, &scope)
                        .await
                        .map(AdvisorWriteDone::Cleared)
                        .map_err(AdvisorWriteFailure::Storage)
                }
                AdvisorWrite::Enabled { enabled: true } => {
                    let selection = advisor_enable_selection(config.advisor.as_ref(), &preferences)
                        .map_err(AdvisorWriteFailure::Refused)?;
                    let registry = self.advisor_registry(&config).await;
                    let turn_provider_id = self.advisor_turn_provider_id(session_id).await;
                    crate::advisor::resolve_selection(
                        config.advisor.as_ref(),
                        &selection,
                        &registry,
                        &turn_provider_id,
                        None,
                    )
                    .await
                    .map_err(|error| {
                        AdvisorWriteFailure::Refused(format!(
                            "{error}; run /advisor and pick a model"
                        ))
                    })?;
                    let expected = expected_revision
                        .or_else(|| preferences.enabled.as_ref().map(|row| row.revision));
                    store
                        .set_worktree_preference(&project_id, &worktree_id, key, "true", expected)
                        .await
                        .map(|row| AdvisorWriteDone::Enabled { selection, row })
                        .map_err(AdvisorWriteFailure::Storage)
                }
                AdvisorWrite::Model { model } => {
                    let registry = self.advisor_registry(&config).await;
                    let turn_provider_id = self.advisor_turn_provider_id(session_id).await;
                    crate::advisor::resolve_selection(
                        config.advisor.as_ref(),
                        model,
                        &registry,
                        &turn_provider_id,
                        None,
                    )
                    .await
                    .map_err(|error| AdvisorWriteFailure::Refused(error.to_string()))?;
                    let expected = expected_revision
                        .or_else(|| preferences.model.as_ref().map(|row| row.revision));
                    store
                        .set_worktree_preference(&project_id, &worktree_id, key, model, expected)
                        .await
                        .map(|row| AdvisorWriteDone::Model {
                            model: model.clone(),
                            row,
                        })
                        .map_err(AdvisorWriteFailure::Storage)
                }
            }
        })
        .await;
        let done = match bounded {
            Err(_) => {
                return advisor_write_outcome(
                    CommandOutcomeStatusDto::Refused,
                    "the checkout preference write exceeded the 5-second bound".to_owned(),
                )
            }
            Ok(Err(AdvisorWriteFailure::Refused(reason))) => {
                return advisor_write_outcome(CommandOutcomeStatusDto::Refused, reason)
            }
            Ok(Err(AdvisorWriteFailure::Storage(error))) => {
                return advisor_write_refusal(&store, &scope, key, error).await
            }
            Ok(Ok(done)) => done,
        };
        let changed = match &done {
            AdvisorWriteDone::Enabled { selection, row } => format!(
                "Set: advisor.enabled = \"true\" for this checkout at revision {} (model {selection})",
                row.revision
            ),
            AdvisorWriteDone::Cleared(removed) => format!(
                "Cleared: removed {removed} advisor preference row(s) from this checkout"
            ),
            AdvisorWriteDone::Model { model, row } => format!(
                "Set: advisor.model = \"{model}\" at revision {}; this does not enable the advisor",
                row.revision
            ),
        };
        let mut lines = vec![changed.clone()];
        lines.extend(self.advisor_status_lines(session_id).await);
        (
            CommandOutcome {
                status: CommandOutcomeStatusDto::Completed,
                summary: changed,
                lines,
                report: None,
            },
            None,
        )
    }

    async fn dispatch_command_effect(
        &self,
        command_id: &str,
        form: &str,
        workspace_root: &std::path::Path,
        ctx: &CommandContext<'_>,
        request_id: &str,
        trusted_client_id: &str,
        authority: &codegg_core::transport_auth::RequestAuthorityContext,
    ) -> (CommandOutcome, Option<CoreResponse>) {
        let inner = match build_inner_request(command_id, form, ctx) {
            Some(CommandEffect::Ready(inner)) => *inner,
            Some(CommandEffect::StartTurn) => {
                return self
                    .dispatch_start_turn_effect(workspace_root, ctx, request_id, trusted_client_id)
                    .await;
            }
            Some(CommandEffect::ChatSend) => {
                return self
                    .dispatch_chat_send_effect(ctx, request_id, trusted_client_id)
                    .await;
            }
            Some(CommandEffect::Research {
                question,
                mode,
                depth,
            }) => {
                return self
                    .dispatch_research_effect(workspace_root.to_path_buf(), question, mode, depth)
                    .await;
            }
            _ => {
                return (
                    CommandOutcome {
                        status: CommandOutcomeStatusDto::Failed,
                        summary: "the command's effect could not be prepared".to_string(),
                        lines: Vec::new(),
                        report: None,
                    },
                    None,
                )
            }
        };

        let family = super::daemon_family::DaemonRequestFamily::of(&inner);
        // Chat, Team, Interactive, HumanShell and Work Orders are served by
        // the dispatch pre-routers, and the family match deliberately treats
        // them as unreachable. A command effect still has to reach them — the
        // terminal's `terminal_attach` builds an `InteractiveProcessAttach` —
        // so it re-enters the one path that runs the pre-routers instead of
        // falling through to `unimplemented`. The inner request is authorized
        // there on its own operation, exactly as it would be on the wire.
        if matches!(
            family,
            super::daemon_family::DaemonRequestFamily::Chat
                | super::daemon_family::DaemonRequestFamily::Team
                | super::daemon_family::DaemonRequestFamily::Interactive
                | super::daemon_family::DaemonRequestFamily::HumanShell
                | super::daemon_family::DaemonRequestFamily::WorkOrders
        ) {
            let envelope = crate::core::new_request(request_id.to_string(), inner);
            let response = self
                .handle_request_for_client(envelope, trusted_client_id)
                .await
                .unwrap_or_else(|error| CoreResponse::Error {
                    code: "command_effect_failed".to_string(),
                    message: format!("the command's effect failed: {error}"),
                });
            let outcome = summarize(&response);
            return (outcome, Some(response));
        }

        // The inner request is authorized on its own operation and
        // capability. `command.execute` is the authority to run a command,
        // never a widening of what the command may touch.
        let decision = match self.authorize_request(authority, request_id, &inner).await {
            Ok(decision) => decision,
            Err(error) => {
                return (
                    CommandOutcome {
                        status: CommandOutcomeStatusDto::Refused,
                        summary: format!("the command's effect was refused: {error}"),
                        lines: vec![format!("refused: {error}")],
                        report: None,
                    },
                    None,
                )
            }
        };

        let response = match self
            .dispatch_family_request(
                family,
                inner,
                request_id,
                trusted_client_id,
                authority.clone(),
                decision,
            )
            .await
        {
            Ok(response) => response,
            Err(error) => {
                return (
                    CommandOutcome {
                        status: CommandOutcomeStatusDto::Failed,
                        summary: format!("the command's effect failed: {error}"),
                        lines: vec![format!("failed: {error}")],
                        report: None,
                    },
                    None,
                )
            }
        };

        let outcome = summarize(&response);
        (outcome, Some(response))
    }
}

/// Summarize the inner response into the command's bounded result.
///
/// The renderer is variant-agnostic on purpose: it reads the response's
/// wire shape, so one function covers every command family and a new
/// family needs no new renderer. A frontend that wants richer text reads
/// the inner response itself and renders it with the presentation code it
/// already had.
fn summarize(response: &CoreResponse) -> CommandOutcome {
    if let CoreResponse::Error { code, message } = response {
        return CommandOutcome {
            status: CommandOutcomeStatusDto::Refused,
            summary: message.clone(),
            lines: vec![format!("{code}: {message}")],
            report: None,
        };
    }
    let value = serde_json::to_value(response).ok();
    let kind = value
        .as_ref()
        .and_then(|value| value.get("type"))
        .and_then(|value| value.as_str())
        .unwrap_or("result")
        .to_string();
    let lines = render_lines(value.as_ref(), &kind);
    CommandOutcome {
        status: CommandOutcomeStatusDto::Completed,
        summary: format!("{kind} completed"),
        lines,
        report: None,
    }
}

/// The bounded lines a response renders to.
///
/// A list of records renders as one line per record's naming field; every
/// other shape renders as its kind. The renderer never renders a payload
/// that is not already bounded by the protocol.
fn render_lines(value: Option<&serde_json::Value>, kind: &str) -> Vec<String> {
    let Some(object) = value.and_then(|value| value.as_object()) else {
        return vec![kind.to_string()];
    };
    if kind == "lsp_workflow_result" {
        if let Some(rendered) = object
            .get("result")
            .and_then(|result| result.get("rendered"))
            .and_then(serde_json::Value::as_str)
        {
            return rendered
                .lines()
                .take(bounds::MAX_RESULT_LINES)
                .map(|line| line.chars().take(2_000).collect())
                .collect();
        }
    }
    if kind == "plugin_manage_result" {
        if let Some(result) = object.get("result").and_then(serde_json::Value::as_object) {
            let plugin_id = result
                .get("plugin_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let message = result
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("the plugin request completed");
            if !plugin_id.is_empty() {
                return vec![format!("{plugin_id}: {message}")];
            }
            return vec![message.to_string()];
        }
    }
    if kind == "lsp_control_result" {
        if let Some(result) = object.get("result").and_then(serde_json::Value::as_object) {
            let server_id = result
                .get("server_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let state = result
                .get("state")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown");
            if !server_id.is_empty() {
                return vec![format!("{server_id}: {state}")];
            }
            let entries = result
                .get("cache_entries")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            let bytes = result
                .get("cache_bytes")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            return vec![format!(
                "LSP semantic cache: {entries} entries, {bytes} bytes ({state})"
            )];
        }
    }
    for field in ["items", "sessions", "entries", "skills", "records", "rows"] {
        let Some(serde_json::Value::Array(items)) = object.get(field) else {
            continue;
        };
        if items.is_empty() {
            return vec![format!("{kind}: 0")];
        }
        return items
            .iter()
            .take(64)
            .map(|item| {
                item.get("name")
                    .or_else(|| item.get("title"))
                    .or_else(|| item.get("id"))
                    .and_then(|value| value.as_str())
                    .unwrap_or("entry")
                    .to_string()
            })
            .collect();
    }
    vec![kind.to_string()]
}

/// Build a typed refusal. A refusal produces **no** run.
fn refusal(
    command_id: &str,
    code: &str,
    reason: String,
    started_at_ms: i64,
) -> CommandExecuteResultDto {
    CommandExecuteResultDto {
        run_id: String::new(),
        command_id: command_id.to_string(),
        status: CommandOutcomeStatusDto::Refused,
        summary: reason.clone(),
        lines: vec![format!("{code}: {reason}")],
        report: None,
        started_at_ms,
        completed_at_ms: started_at_ms,
        response: None,
    }
}

fn workspace_binding_refusal(
    command_id: &str,
    detail: String,
    started_at_ms: i64,
) -> CommandExecuteResultDto {
    let code = if command_id == "research" {
        REFUSAL_WORKSPACE_UNRESOLVED
    } else {
        REFUSAL_RUN_STORE_UNAVAILABLE
    };
    let subject = if command_id == "research" {
        "research workspace"
    } else {
        "command workspace"
    };
    refusal(
        command_id,
        code,
        format!("the {subject} {detail}; the command requires a resolved workspace"),
        started_at_ms,
    )
}

/// Map the domain kind onto the wire kind.
fn command_kind_dto(kind: CommandKind) -> CommandKindDto {
    match kind {
        CommandKind::DaemonEffect => CommandKindDto::DaemonEffect,
        CommandKind::FrontendEffect => CommandKindDto::FrontendEffect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codegg_core::command_catalog::{the_catalog, CommandKind};

    /// Every row of the effect table.
    ///
    /// The list is the table's key set. The `the_effect_table_is_closed` test
    /// proves it agrees with the match arms in both directions, so a row
    /// cannot be added to one and forgotten in the other.
    const EFFECT_TABLE: &[(&str, &str, &str)] = &[
        ("reload", "", ""),
        ("project_init", "", ""),
        ("start_turn", "", "Continue where you left off."),
        ("policy", "", ""),
        ("approval", "", ""),
        ("reasoning", "", ""),
        ("network", "", "offline 7"),
        ("sandbox", "", "workspace-write"),
        ("models", "refresh", ""),
        ("nodes", "", ""),
        ("share", "", "session-1"),
        ("unshare", "", "session-1"),
        ("export", "", "session-1"),
        ("compact", "", ""),
        ("tasks", "", "200"),
        ("schedules", "", ""),
        ("loop", "", "5m \"check status\""),
        ("goal", "", ""),
        ("state", "", ""),
        ("memory", "", ""),
        ("memory", "list", ""),
        ("memory", "search", ""),
        ("memory", "remember", ""),
        ("memory", "forget", ""),
        ("memory", "consolidate", ""),
        ("habit", "", "ready"),
        ("habit", "dismiss", "habit-1"),
        ("skill", "promote", "habit-1"),
        ("skill", "proposals", ""),
        ("skill", "proposal", "publish proposal-1 project"),
        ("collaborators", "", ""),
        ("collaborators", "presence", "probe-project"),
        ("team", "", ""),
        ("control", "", ""),
        ("observe", "", "session-1"),
        ("stop", "", ""),
        (
            "research",
            "",
            "compare the approaches --mode narrow-answer --depth low",
        ),
        ("chat", "send", "hello @reviewer"),
        ("chat", "actions", ""),
        ("stop_observing", "", ""),
        ("chat", "history", ""),
        ("chat", "sync", "probe 1"),
        ("chat", "read", "probe 1"),
        ("terminal", "attach", "probe 1"),
        ("terminal", "resume", "probe 1"),
        ("test", "", "probe 1"),
        ("edit", "undo", ""),
        ("edit", "reapply", ""),
        ("edit", "checkpoints", ""),
        // The editor, the subagents, the review, the shell.
        ("open_document", "", "src/lib.rs"),
        ("subagent_send", "", "probe-agent"),
        ("review", "", "preview-1"),
        ("review", "patch", "src/lib.rs"),
        ("security_review", "", "--changed"),
        ("security_review", "show", ""),
        ("security_review", "cancel", ""),
        ("shell", "rerun", "run-1"),
        // The daemon's own `/revert`.
        ("revert", "", "src/lib.rs"),
        ("shell", "show", "probe"),
        ("shell", "expand", "probe"),
        ("shell", "kill", "probe"),
        ("terminal", "list", ""),
        ("terminal", "send", "probe ZGF0YQ=="),
        ("lsp", "status", ""),
        ("lsp", "servers", ""),
        ("lsp", "capabilities", "rust-analyzer"),
        ("lsp", "errors", "rust-analyzer"),
        ("lsp", "restart", "rust-analyzer"),
        ("lsp", "stop", "rust-analyzer"),
        ("lsp", "cache status", ""),
        ("lsp", "cache clear", ""),
        ("lsp", "review file", "src/lib.rs"),
        ("lsp", "impact", "src/lib.rs:1:1"),
        ("lsp", "root", "src/lib.rs"),
        ("lsp", "context diagnostics", "src/lib.rs"),
        ("lsp", "repair local", "src/lib.rs:1"),
        ("lsp", "repair test", "tests/foo.rs failed"),
        ("lsp", "interface", "src/lib.rs:Thing"),
        ("lsp", "repair cross", "src/lib.rs tests/foo.rs"),
        ("lsp", "call-neighbors", "src/lib.rs:1:1 incoming"),
        // The four mutating plugin forms.
        ("plugin", "enable", "probe-plugin"),
        ("plugin", "disable", "probe-plugin"),
        ("plugin", "remove", "probe-plugin"),
        ("plugin", "install", "/tmp/probe-plugin"),
    ];

    /// Served daemon-effect forms whose effect is not a `Ready` request, so no
    /// table row can describe them. The `/advisor` verbs answer with their own
    /// effects, and the row shape below would refuse them as a wrong shape.
    const NON_READY_SERVED: &[(&str, &str)] = &[
        ("advisor", "status"),
        ("advisor", "on"),
        ("advisor", "off"),
        ("advisor", "model"),
    ];

    fn daemon_effect_forms() -> Vec<(&'static str, &'static str)> {
        the_catalog()
            .commands
            .iter()
            .flat_map(|command| {
                command
                    .forms
                    .iter()
                    .filter(|form| form.kind == CommandKind::DaemonEffect)
                    .map(move |form| (command.command_id, form.form))
            })
            .collect()
    }

    /// Every row of the effect table names a real daemon-effect form, and
    /// every daemon-effect form the table serves is listed.
    ///
    /// The two directions matter: a row naming a form the catalog does not
    /// have is dead, and a listed row whose match arm is missing is a
    /// command the daemon claims to serve and then refuses.
    #[test]
    fn the_effect_table_is_closed() {
        let daemon_forms = daemon_effect_forms();
        for (command_id, form, _) in EFFECT_TABLE {
            assert!(
                daemon_forms.contains(&(*command_id, *form)),
                "{command_id}/{form} is not a daemon-effect form in the catalog"
            );
            assert!(
                serves_form(command_id, form),
                "{command_id}/{form} is listed but the daemon does not build a request for it"
            );
        }
        for (command_id, form) in NON_READY_SERVED {
            assert!(
                daemon_forms.contains(&(*command_id, *form)) && serves_form(command_id, form),
                "{command_id}/{form} is excused from the table and must still be served"
            );
        }
        let served = daemon_forms
            .iter()
            .filter(|(command_id, form)| serves_form(command_id, form))
            .count();
        assert_eq!(
            served,
            EFFECT_TABLE.len() + NON_READY_SERVED.len(),
            "the served daemon-effect forms and the listed rows must agree"
        );
    }

    /// The locators a request carries, when it is one of the three LSP shapes.
    fn lsp_locators(request: &CoreRequest) -> Option<(Option<&str>, Option<&str>, &str)> {
        match request {
            CoreRequest::LspServerStatusGet { request } => Some((
                request.project_id.as_deref(),
                request.workspace_id.as_deref(),
                &request.session_id,
            )),
            CoreRequest::LspControl { request } => Some((
                request.project_id.as_deref(),
                request.workspace_id.as_deref(),
                &request.session_id,
            )),
            CoreRequest::LspWorkflowExecute { request } => Some((
                request.project_id.as_deref(),
                request.workspace_id.as_deref(),
                &request.session_id,
            )),
            _ => None,
        }
    }

    /// Every `/lsp` form builds a project-scoped request with no session —
    /// which `serves_form`'s always-bound probe context cannot see — while
    /// every mutating plugin form still refuses a call that names none.
    #[test]
    fn every_lsp_form_builds_a_project_scoped_request_without_a_session() {
        let forms: Vec<(&str, &str)> = EFFECT_TABLE
            .iter()
            .filter(|(command_id, _, _)| *command_id == "lsp")
            .map(|(_, form, argument)| (*form, *argument))
            .collect();
        assert!(
            !forms.is_empty(),
            "the effect table must list the /lsp rows this test proves"
        );
        for (form, argument) in forms {
            let ctx = CommandContext {
                project_id: "project",
                workspace_id: "workspace",
                session_id: None,
                argument,
                authority: None,
                turn_id: None,
            };
            let effect = build_inner_request("lsp", form, &ctx)
                .unwrap_or_else(|| panic!("lsp/{form} must have a row"));
            let CommandEffect::Ready(request) = effect else {
                panic!("lsp/{form} must build a request with no session attached");
            };
            let (project, workspace, session) = lsp_locators(&request)
                .unwrap_or_else(|| panic!("lsp/{form} must build an LSP request"));
            assert_eq!(project, Some("project"), "lsp/{form} must name the project");
            assert_eq!(
                workspace,
                Some("workspace"),
                "lsp/{form} must name the workspace"
            );
            assert_eq!(
                session, "",
                "lsp/{form} names the session it has, and it has none"
            );
        }

        for form in ["enable", "disable", "remove", "install"] {
            let ctx = CommandContext {
                project_id: "project",
                workspace_id: "workspace",
                session_id: None,
                argument: "probe-plugin",
                authority: None,
                turn_id: None,
            };
            let refused = build_inner_request("plugin", form, &ctx)
                .unwrap_or_else(|| panic!("plugin/{form} must have a row"));
            assert!(
                matches!(refused, CommandEffect::NeedsSession),
                "plugin/{form} still acts on a session and must refuse one that names none"
            );
        }
    }

    /// The preview read-back names the project and workspace and still builds
    /// with no session (ADR-0089), which `serves_form`'s probe cannot see.
    #[test]
    fn the_preview_read_back_builds_without_a_session() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: None,
            argument: "editor-preview-1",
            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(inner)) = build_inner_request("review", "", &ctx) else {
            panic!("the preview read-back must build with no session attached");
        };
        let CoreRequest::LspPreviewRead { request } = *inner else {
            panic!("the read-back must build a preview read");
        };
        assert_eq!(request.preview_id, "editor-preview-1");
        assert_eq!(request.project_id.as_deref(), Some("project"));
        assert_eq!(request.workspace_id.as_deref(), Some("workspace"));
        assert_eq!(request.session_id, "", "the caller has no session");

        let empty = CommandContext {
            argument: "",
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("review", "", &empty),
                Some(CommandEffect::UnreadableArgument)
            ),
            "a read-back that names no preview is unreadable, not sessionless"
        );
    }

    #[test]
    fn lsp_regrouped_forms_are_served_only_under_the_new_paths() {
        let regrouped = [
            ("cache status", "cache-status"),
            ("cache clear", "cache-clear"),
            ("repair local", "repair-local"),
            ("repair test", "test-repair"),
            ("repair cross", "cross-repair"),
            ("review file", "review-file"),
            ("context diagnostics", "context-diagnostics"),
        ];
        for (new_form, old_form) in regrouped {
            assert!(
                serves_form("lsp", new_form),
                "new path {new_form} is served"
            );
            assert!(
                !serves_form("lsp", old_form),
                "retired flat path {old_form} is not served"
            );
        }
    }

    /// The seven plugin forms split across the daemon's
    /// two surfaces exactly as the accepted ADR says they do.
    ///
    /// The three read-only forms are frontend effects over the daemon's
    /// published catalogue and have no effect-table row. The four mutating
    /// forms each build a `PluginManage` request that carries the action
    /// and the target, and each refuses a call that names no session.
    #[test]
    fn the_plugin_forms_split_between_the_daemons_two_surfaces() {
        for (command_id, form) in [("plugin", ""), ("plugin", "info"), ("plugin", "doctor")] {
            assert!(
                !serves_form(command_id, form),
                "{command_id}/{form} is a read-only plugin form and the daemon must not serve it"
            );
            let ctx = CommandContext {
                project_id: "project",
                workspace_id: "workspace",
                session_id: Some("session"),
                argument: "",
                authority: None,
                turn_id: None,
            };
            assert!(
                build_inner_request(command_id, form, &ctx).is_none(),
                "{command_id}/{form} must have no effect-table row"
            );
        }

        let expected = [
            ("plugin", "enable", "enable", "probe-plugin"),
            ("plugin", "disable", "disable", "probe-plugin"),
            ("plugin", "remove", "remove", "probe-plugin"),
            ("plugin", "install", "install", "/tmp/probe-plugin"),
        ];
        for (command_id, form, action, target) in expected {
            let ctx = CommandContext {
                project_id: "project",
                workspace_id: "workspace",
                session_id: Some("session-1"),
                argument: target,
                authority: None,
                turn_id: None,
            };
            let effect = build_inner_request(command_id, form, &ctx)
                .unwrap_or_else(|| panic!("{command_id}/{form} must have a row"));
            let CommandEffect::Ready(inner) = effect else {
                panic!("{command_id} must build a request");
            };
            let CoreRequest::PluginManage { request } = *inner else {
                panic!("{command_id} must build a plugin management request");
            };
            assert_eq!(
                request.action.as_str(),
                action,
                "{command_id} must name its own action"
            );
            assert_eq!(request.target, target);
            assert_eq!(request.session_id, "session-1");

            let without_session = CommandContext {
                project_id: "project",
                workspace_id: "workspace",
                session_id: None,
                argument: target,
                authority: None,
                turn_id: None,
            };
            let refused = build_inner_request(command_id, form, &without_session)
                .unwrap_or_else(|| panic!("{command_id}/{form} must have a row"));
            assert!(
                matches!(refused, CommandEffect::NeedsSession),
                "{command_id} must refuse a call that names no session"
            );
        }
    }

    /// Every row builds the effect it declares; a wrong shape fails closed.
    #[test]
    fn every_row_builds() {
        for (command_id, form, argument) in EFFECT_TABLE {
            let ctx = CommandContext {
                project_id: "project",
                workspace_id: "workspace",
                session_id: Some("session"),
                argument,
                // A row that acts on a named identity carries its binding.
                authority: Some(CommandAuthority {
                    project_id: "project",
                    workspace_id: "workspace",
                    session_id: Some("session"),
                }),
                turn_id: Some("turn-1"),
            };
            let effect = build_inner_request(command_id, form, &ctx)
                .unwrap_or_else(|| panic!("{command_id}/{form} must have a row"));
            assert!(
                matches!(
                    effect,
                    CommandEffect::Ready(_)
                        | CommandEffect::Research { .. }
                        | CommandEffect::ChatSend
                        | CommandEffect::StartTurn
                ),
                "{command_id}/{form} must build its daemon effect for the argument it declares"
            );
        }
    }

    #[tokio::test]
    async fn start_turn_composes_persisted_history_before_the_draft() {
        use crate::context::artifact::{ContextArtifactStore, InMemoryArtifactStore};
        use crate::protocol::dto::{ContentPart, ProviderMessage};
        use codegg_core::session::message::{
            Message, MessageData, MessageRole, PartData, PartInfo, ToolStatus,
        };

        fn part(id: &str, message_id: &str, data: PartData) -> PartInfo {
            PartInfo {
                id: id.to_string(),
                session_id: "session-1".to_string(),
                message_id: message_id.to_string(),
                data,
            }
        }
        fn message(id: &str, role: Option<MessageRole>, parts: Vec<PartInfo>) -> Message {
            Message {
                id: id.to_string(),
                session_id: "session-1".to_string(),
                time_created: 0,
                time_updated: 0,
                data: MessageData {
                    id: id.to_string(),
                    session_id: "session-1".to_string(),
                    message_id: id.to_string(),
                    parts,
                    role,
                },
            }
        }

        let media_handle = "ctx://tool/session-1/3/call-1";
        let media_bytes = [0_u8, 1, 2, 254, 255];
        let artifact_store = InMemoryArtifactStore::new();
        artifact_store
            .put_media_bytes(media_handle, &media_bytes)
            .await
            .expect("store provider replay bytes");

        let history = vec![
            message(
                "user-1",
                Some(MessageRole::User),
                vec![part(
                    "user-1-part-1",
                    "user-1",
                    PartData::Text {
                        text: "prior request".to_string(),
                    },
                )],
            ),
            message(
                "assistant-1",
                None,
                vec![
                    part(
                        "assistant-1-part-1",
                        "assistant-1",
                        PartData::Reasoning {
                            reasoning: "thinking".to_string(),
                        },
                    ),
                    part(
                        "assistant-1-part-2",
                        "assistant-1",
                        PartData::ToolCall {
                            id: "call-1".to_string(),
                            name: "read".to_string(),
                            input: serde_json::json!({"path": "src/lib.rs"}),
                            output: Some("file contents".to_string()),
                            status: ToolStatus::Completed,
                        },
                    ),
                    part(
                        "assistant-1-part-3",
                        "assistant-1",
                        PartData::Media {
                            media_type: "image/png".to_string(),
                            handle: media_handle.to_string(),
                            size_bytes: media_bytes.len() as u64,
                            name: Some("replay.png".to_string()),
                            width: Some(1),
                            height: Some(1),
                        },
                    ),
                ],
            ),
        ];
        let durable_row = serde_json::to_string(&history).expect("serialize durable history");
        let encoded =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, media_bytes);
        assert!(durable_row.contains(media_handle));
        assert!(
            !durable_row.contains(&encoded),
            "durable history keeps only the handle"
        );

        let projected_media =
            crate::context::projection::project_media_part(&crate::protocol::core::MediaPartDto {
                media_type: "image/png".to_string(),
                handle: media_handle.to_string(),
                size_bytes: media_bytes.len() as u64,
                name: Some("replay.png".to_string()),
                width: Some(1),
                height: Some(1),
            })
            .expect("media metadata projects");
        let projected_row = serde_json::to_string(&projected_media).expect("serialize projection");
        assert!(projected_row.contains(media_handle));
        assert!(
            !projected_row.contains(&encoded),
            "projections keep only the handle"
        );

        let draft = vec![ProviderMessage::User {
            content: vec![ContentPart::Text {
                text: "continue the work".to_string(),
            }],
        }];
        let messages = compose_start_turn_messages(&history, draft, &artifact_store).await;

        assert_eq!(messages.len(), 5);
        assert!(matches!(
            &messages[0],
            ProviderMessage::User { content }
                if matches!(&content[0], ContentPart::Text { text } if text == "prior request")
        ));
        assert!(matches!(
            &messages[1],
            ProviderMessage::Assistant { content, tool_calls }
                if matches!(&content[0], ContentPart::Text { text } if text == "[Reasoning]\nthinking")
                    && tool_calls.len() == 1
                    && tool_calls[0].id == "call-1"
                    && tool_calls[0].arguments == serde_json::json!({"path": "src/lib.rs"})
        ));
        assert!(matches!(
            &messages[2],
            ProviderMessage::Tool { tool_call_id, content }
                if tool_call_id == "call-1" && content == "file contents"
        ));
        match &messages[3] {
            ProviderMessage::User { content } => {
                assert!(matches!(
                    &content[0],
                    ContentPart::Text { text } if text.contains(media_handle)
                ));
                assert!(matches!(
                    &content[1],
                    ContentPart::Image { image_url }
                        if image_url.url == format!("data:image/png;base64,{encoded}")
                ));
            }
            other => panic!("expected replayed media provider message, got {other:?}"),
        }
        assert!(matches!(
            &messages[4],
            ProviderMessage::User { content }
                if matches!(&content[0], ContentPart::Text { text } if text == "continue the work")
        ));
        let provider_request =
            serde_json::to_string(&messages).expect("serialize provider request");
        assert!(
            provider_request.contains(&encoded),
            "bytes materialize only in provider request"
        );
    }

    async fn isolated_pool() -> sqlx::SqlitePool {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::str::FromStr;

        let url = format!(
            "file:media_replay_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4().simple()
        );
        let options = SqliteConnectOptions::from_str(&url)
            .expect("valid isolated sqlite options")
            .create_if_missing(true)
            .busy_timeout(std::time::Duration::from_secs(5))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect isolated sqlite pool");
        codegg_core::session::schema::migrate(&pool)
            .await
            .expect("migrate isolated pool");

        let now = chrono::Utc::now().timestamp_millis();
        sqlx::query(
            "INSERT INTO project(id, worktree, sandboxes, time_created, time_updated) VALUES ('p', '/tmp', '[]', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .expect("insert project");
        sqlx::query(
            "INSERT INTO session(id, project_id, slug, directory, title, version, time_created, time_updated) VALUES ('session-1', 'p', 'media-replay', '/tmp', 'media replay', '1', ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .expect("insert session");
        pool
    }

    #[tokio::test(flavor = "current_thread")]
    async fn real_read_png_persists_and_replays_provider_history() {
        use crate::agent::media::{prepare_tool_attachments, MediaBudget};
        use crate::context::artifact::{ContextArtifactStore, FileArtifactStore};
        use crate::protocol::dto::{ContentPart, ProviderMessage};
        use crate::provider::{
            ContentPart as PreparedContentPart, MediaCapabilities, MediaKind, MediaSupport,
        };
        use crate::tool::{Tool, ToolBackendKind, ToolExecutionContext};
        use codegg_core::session::message::{
            MessageData, MessageRole, PartData, PartInfo, ToolStatus,
        };
        use codegg_core::session::MessageStore;
        use image::ImageEncoder;

        let root = tempfile::tempdir().expect("read fixture");
        let png_path = root.path().join("small.png");
        let mut png_bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png_bytes)
            .write_image(&[255, 0, 0, 255], 1, 1, image::ColorType::Rgba8.into())
            .expect("encode PNG");
        std::fs::write(&png_path, &png_bytes).expect("write PNG");

        let session_id = "session-1";
        let turn_index = 7;
        let tool_call_id = "read-real-png-call";
        let tool_input = serde_json::json!({"path": "small.png"});
        let mut execution = ToolExecutionContext::with_backend(ToolBackendKind::Native);
        execution.cwd = root.path().to_path_buf();
        execution.session_id = Some(session_id.to_owned());
        execution.turn_id = Some("read-real-png-turn".to_owned());
        execution.invocation_key = Some(tool_call_id.to_owned());
        let result = crate::tool::read::ReadTool::new()
            .with_allowed_root(root.path().to_path_buf())
            .execute_structured(tool_input.clone(), Some(execution))
            .await
            .expect("invoke actual read tool");

        assert_eq!(
            result
                .provenance
                .as_ref()
                .map(|provenance| provenance.implementation.as_str()),
            Some("read")
        );
        assert_eq!(result.attachments.len(), 1);
        assert_eq!(result.attachments[0].kind, MediaKind::Image);
        assert_eq!(result.attachments[0].media_type, "image/png");
        assert_eq!(result.attachments[0].bytes, png_bytes);
        assert!(result.output.contains("1x1"));
        assert!(!result.output.to_ascii_lowercase().contains("base64"));
        let tool_output = result.output.clone();

        let artifact_dir = tempfile::tempdir().expect("artifact directory");
        let artifact_store = FileArtifactStore::new(artifact_dir.path());
        let mut budget = MediaBudget::default();
        let capabilities = MediaCapabilities {
            image: MediaSupport::Supported,
            ..MediaCapabilities::default()
        };
        let (prepared_parts, withheld) = prepare_tool_attachments(
            result.attachments,
            capabilities,
            &mut budget,
            &artifact_store,
            true,
            crate::agent::media::AttachmentOrigin {
                session_id,
                turn_index,
                tool_call_id,
                tool_name: "read",
            },
        )
        .await;
        assert!(withheld.is_empty(), "unexpected withholding: {withheld:?}");
        assert!(prepared_parts
            .iter()
            .any(|part| matches!(part, PreparedContentPart::Image { .. })));
        assert_eq!(budget.transcript_media.len(), 1);
        let (attributed_call_id, media) =
            budget.transcript_media.pop().expect("media message part");
        assert_eq!(attributed_call_id, tool_call_id);
        assert_eq!(media.media_type, "image/png");
        assert_eq!(media.name.as_deref(), Some("small.png"));
        assert_eq!(media.width, Some(1));
        assert_eq!(media.height, Some(1));
        let expected_handle = crate::context::ContextHandle::build_tool(
            session_id,
            turn_index,
            &format!("{tool_call_id}_media_0"),
        )
        .expect("build expected artifact handle")
        .to_string();
        assert_eq!(media.handle, expected_handle);

        let stored_artifact = artifact_store
            .get(&media.handle)
            .await
            .expect("read artifact metadata")
            .expect("artifact metadata exists");
        assert_eq!(stored_artifact.kind, crate::context::ArtifactKind::Image);
        assert_eq!(stored_artifact.tool_name.as_deref(), Some("read"));
        assert_eq!(stored_artifact.tool_call_id.as_deref(), Some(tool_call_id));
        let stored_bytes = artifact_store
            .get_media_bytes(&media.handle)
            .await
            .expect("resolve persisted image bytes")
            .expect("image bytes exist");
        assert_eq!(stored_bytes, png_bytes);
        let encoded_bytes =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &stored_bytes);

        let pool = isolated_pool().await;
        let message_store = MessageStore::new(pool.clone());
        let tool_message_id = "read-tool-message";
        let tool_message = MessageData {
            id: tool_message_id.to_owned(),
            session_id: session_id.to_owned(),
            message_id: tool_message_id.to_owned(),
            parts: vec![PartInfo {
                id: "read-tool-call-part".to_owned(),
                session_id: session_id.to_owned(),
                message_id: tool_message_id.to_owned(),
                data: PartData::ToolCall {
                    id: tool_call_id.to_owned(),
                    name: "read".to_owned(),
                    input: tool_input,
                    output: Some(tool_output.clone()),
                    status: ToolStatus::Completed,
                },
            }],
            role: Some(MessageRole::Assistant),
        };
        message_store
            .create_with_id(
                tool_message_id,
                session_id,
                serde_json::to_value(tool_message).expect("serialize real read result message"),
            )
            .await
            .expect("persist tool result message");

        let media_message_id = "read-media-message";
        let media_message = MessageData {
            id: media_message_id.to_owned(),
            session_id: session_id.to_owned(),
            message_id: media_message_id.to_owned(),
            parts: vec![PartInfo {
                id: "read-media-part".to_owned(),
                session_id: session_id.to_owned(),
                message_id: media_message_id.to_owned(),
                data: PartData::Media {
                    media_type: media.media_type,
                    handle: media.handle.clone(),
                    size_bytes: media.size_bytes,
                    name: media.name,
                    width: media.width,
                    height: media.height,
                },
            }],
            role: Some(MessageRole::User),
        };
        message_store
            .create_with_id(
                media_message_id,
                session_id,
                serde_json::to_value(media_message).expect("serialize media message part"),
            )
            .await
            .expect("persist media message");
        drop(message_store);

        let history = MessageStore::new(pool)
            .list(session_id)
            .await
            .expect("reload persisted read and media messages");
        assert_eq!(history.len(), 2);
        let provider_messages =
            compose_start_turn_messages(&history, Vec::new(), &artifact_store).await;
        assert!(
            provider_messages.iter().any(|message| matches!(
                message,
                ProviderMessage::Assistant { tool_calls, .. }
                    if tool_calls.iter().any(|call| {
                        call.id == tool_call_id
                            && call.name == "read"
                            && call.arguments == serde_json::json!({"path": "small.png"})
                    })
            )),
            "provider history must contain the actual read invocation"
        );
        assert!(
            provider_messages.iter().any(|message| matches!(
                message,
                ProviderMessage::Tool { tool_call_id: id, content }
                    if id == tool_call_id && content == &tool_output
            )),
            "provider history must contain the actual read result"
        );
        let expected_image_url = format!("data:image/png;base64,{encoded_bytes}");
        assert!(
            provider_messages.iter().any(|message| matches!(
                message,
                ProviderMessage::User { content }
                    if content.iter().any(|part| matches!(
                        part,
                        ContentPart::Image { image_url }
                            if image_url.url.as_str() == expected_image_url
                    ))
            )),
            "provider history must contain the persisted PNG bytes, not only its handle"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn production_store_round_trips_persisted_media_and_replays_bytes() {
        use crate::context::artifact::{
            ArtifactKind, ContextArtifact, ContextArtifactStore, FileArtifactStore,
        };
        use crate::protocol::dto::{ContentPart, ProviderMessage};
        use codegg_core::session::message::{MessageData, MessageRole, PartData, PartInfo};
        use codegg_core::session::MessageStore;

        let session_id = "session-1";
        let handle = "ctx://tool/session-1/7/call-7_media_0";
        let bytes = b"%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\n%%EOF\n";
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
        let artifact_dir = tempfile::tempdir().expect("artifact directory");
        {
            let store = FileArtifactStore::new(artifact_dir.path());
            store
                .put(ContextArtifact {
                    handle: handle.to_string(),
                    session_id: session_id.to_string(),
                    turn_index: 7,
                    tool_call_id: Some("call-7".to_string()),
                    tool_name: Some("read".to_string()),
                    kind: ArtifactKind::Document,
                    created_at_ms: 1,
                    content_hash: crate::context::artifact::stable_hash_hex(bytes),
                    redacted_content: format!("[document application/pdf {} bytes]", bytes.len()),
                    raw_bytes_len: bytes.len(),
                    estimated_tokens: 0,
                })
                .await
                .expect("persist artifact metadata");
            store
                .put_media_bytes(handle, bytes)
                .await
                .expect("persist artifact bytes");
        }
        let artifact_store = FileArtifactStore::new(artifact_dir.path());
        let stored_artifact = artifact_store
            .get(handle)
            .await
            .expect("read persisted artifact metadata")
            .expect("artifact metadata exists");
        assert_eq!(stored_artifact.kind, ArtifactKind::Document);
        assert_eq!(stored_artifact.raw_bytes_len, bytes.len());
        assert_eq!(
            artifact_store
                .get_media_bytes(handle)
                .await
                .expect("resolve persisted artifact bytes"),
            Some(bytes.to_vec())
        );

        let pool = isolated_pool().await;
        let message_store = MessageStore::new(pool.clone());
        let message_data = MessageData {
            id: "media-message".to_string(),
            session_id: session_id.to_string(),
            message_id: "media-message".to_string(),
            parts: vec![PartInfo {
                id: "media-part".to_string(),
                session_id: session_id.to_string(),
                message_id: "media-message".to_string(),
                data: PartData::Media {
                    media_type: "application/pdf".to_string(),
                    handle: handle.to_string(),
                    size_bytes: bytes.len() as u64,
                    name: Some("replay.pdf".to_string()),
                    width: None,
                    height: None,
                },
            }],
            role: Some(MessageRole::User),
        };
        message_store
            .create_with_id(
                "media-message",
                session_id,
                serde_json::to_value(message_data).expect("serialize durable media message"),
            )
            .await
            .expect("persist durable media message");
        drop(message_store);
        let history = MessageStore::new(pool.clone())
            .list(session_id)
            .await
            .expect("reload durable message");
        assert_eq!(history.len(), 1);
        let durable_json = serde_json::to_string(&history).expect("serialize reloaded message");
        let stored_data: String =
            sqlx::query_scalar("SELECT data FROM message WHERE session_id = ? AND id = ?")
                .bind(session_id)
                .bind("media-message")
                .fetch_one(&pool)
                .await
                .expect("read persisted message JSON");
        assert!(durable_json.contains(handle));
        assert!(stored_data.contains(handle));
        assert!(!durable_json.contains(&encoded));
        assert!(!stored_data.contains(&encoded));

        let projected =
            crate::context::projection::project_media_part(&crate::protocol::core::MediaPartDto {
                media_type: "application/pdf".to_string(),
                handle: handle.to_string(),
                size_bytes: bytes.len() as u64,
                name: Some("replay.pdf".to_string()),
                width: None,
                height: None,
            })
            .expect("project handle-only media metadata");
        let projected_json = serde_json::to_string(&projected).expect("serialize projection");
        assert!(projected_json.contains(handle));
        assert!(!projected_json.contains(&encoded));

        let provider_messages =
            compose_start_turn_messages(&history, Vec::new(), &artifact_store).await;
        assert_eq!(provider_messages.len(), 1);
        assert!(matches!(
            &provider_messages[0],
            ProviderMessage::User { content }
                if matches!(&content[1], ContentPart::Document { data, media_type, name }
                    if data == &encoded && media_type == "application/pdf" && name.as_deref() == Some("replay.pdf"))
        ));
        let provider_json =
            serde_json::to_string(&provider_messages).expect("serialize provider request");
        assert!(provider_json.contains(&encoded));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn downgraded_artifact_reader_refuses_new_document_kind() {
        use crate::context::artifact::{
            ArtifactKind, ContextArtifact, ContextArtifactStore, FileArtifactStore,
        };
        use serde::Deserialize;

        #[derive(Debug, Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum PreMediaArtifactKind {
            ToolResult,
            CommandOutput,
            ReadResult,
            Diff,
            TestOutput,
            WebFetch,
            Image,
            ContinuationEvidence,
        }

        #[derive(Debug, Deserialize)]
        struct PreMediaArtifactRecord {
            #[serde(rename = "kind")]
            _kind: PreMediaArtifactKind,
        }

        let handle = "ctx://tool/legacy-session/2/call-2_media_0";
        let bytes = b"%PDF-1.4\n%%EOF\n";
        let dir = tempfile::tempdir().expect("artifact directory");
        let store = FileArtifactStore::new(dir.path());
        store
            .put(ContextArtifact {
                handle: handle.to_string(),
                session_id: "legacy-session".to_string(),
                turn_index: 2,
                tool_call_id: Some("call-2".to_string()),
                tool_name: Some("read".to_string()),
                kind: ArtifactKind::Document,
                created_at_ms: 1,
                content_hash: crate::context::artifact::stable_hash_hex(bytes),
                redacted_content: "[document application/pdf]".to_string(),
                raw_bytes_len: bytes.len(),
                estimated_tokens: 0,
            })
            .await
            .expect("persist new-kind artifact metadata");
        store
            .put_media_bytes(handle, bytes)
            .await
            .expect("persist artifact bytes");
        let metadata_path = dir
            .path()
            .join(".codegg")
            .join("context_artifacts")
            .join(format!(
                "{}.json",
                crate::context::artifact::stable_hash_hex(handle)
            ));
        let metadata = tokio::fs::read(metadata_path)
            .await
            .expect("read persisted production artifact metadata");
        let value: serde_json::Value =
            serde_json::from_slice(&metadata).expect("decode persisted metadata object");
        assert_eq!(
            value.get("kind").expect("persisted artifact kind"),
            "document"
        );
        let error = serde_json::from_slice::<PreMediaArtifactRecord>(&metadata)
            .expect_err("pre-media daemon cannot decode the new artifact record");
        assert!(error.to_string().contains("unknown variant"));
        assert!(error.to_string().contains("document"));
    }

    #[test]
    fn research_and_chat_send_are_daemon_owned_workflows() {
        let research_ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: None,
            turn_id: None,
            argument: "compare the approaches --mode narrow-answer --depth low",
            authority: None,
        };
        let Some(CommandEffect::Research {
            question,
            mode,
            depth,
        }) = build_inner_request("research", "", &research_ctx)
        else {
            panic!("research must resolve to its daemon workflow");
        };
        assert_eq!(question, "compare the approaches");
        assert!(matches!(
            mode,
            crate::research::types::ResearchMode::NarrowAnswer
        ));
        assert!(matches!(depth, crate::research::types::ResearchDepth::Low));

        let chat_ctx = CommandContext {
            argument: "hello @reviewer",
            ..research_ctx
        };
        assert!(matches!(
            build_inner_request("chat", "send", &chat_ctx),
            Some(CommandEffect::ChatSend)
        ));
        assert!(matches!(
            build_inner_request(
                "chat",
                "send",
                &CommandContext {
                    argument: "  ",
                    ..chat_ctx
                }
            ),
            Some(CommandEffect::UnreadableArgument)
        ));
    }

    /// The `subagent_send` row steers the turn the **session** runs, and never
    /// the subagent's task id.
    ///
    /// `/subagent-send` runs behind the command executor, so this row
    /// is what names the turn. The frontend holds the subagent's `task_id` — a
    /// daemon-local `u64` — and `TurnSteer` is keyed on a *session turn*, so a
    /// steer naming the task id would resolve to `turn_id_mismatch` every
    /// time. The row takes the turn the daemon resolved for the session.
    ///
    /// A session that runs no turn names none: the daemon's own `TurnSteer`
    /// handler refuses the empty turn, which is the answer the user sees.
    #[test]
    fn the_subagent_send_row_steers_the_resolved_session_turn() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            turn_id: Some("turn-live"),
            argument: "try the second retry first",
            authority: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("subagent_send", "", &ctx)
        else {
            panic!("the addressed reply must build a request");
        };
        let value = serde_json::to_value(request).expect("request serializes");
        assert_eq!(value["type"], "turn_steer");
        assert_eq!(value["session_id"], "session");
        assert_eq!(
            value["turn_id"], "turn-live",
            "the steer names the turn the session runs"
        );
        assert_eq!(value["text"], "try the second retry first");

        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            turn_id: None,
            argument: "try the second retry first",
            authority: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("subagent_send", "", &ctx)
        else {
            panic!("the addressed reply must build a request");
        };
        let value = serde_json::to_value(request).expect("request serializes");
        assert_eq!(
            value["turn_id"], "",
            "a session that runs no turn names no turn, and never the task id"
        );
    }

    /// The `compact` row asks the daemon to compact the
    /// **caller's** session, and refuses a call that names none.
    #[test]
    fn the_compact_row_asks_for_the_callers_session() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session-1"),
            argument: "",
            authority: None,
            turn_id: None,
        };
        let effect = build_inner_request("compact", "", &ctx)
            .unwrap_or_else(|| panic!("compact must have a row"));
        let CommandEffect::Ready(inner) = effect else {
            panic!("compact must build a request");
        };
        assert!(
            matches!(
                inner.as_ref(),
                CoreRequest::SessionCompact { session_id } if session_id == "session-1"
            ),
            "the row must name the session it compacts"
        );

        let without_session = CommandContext {
            session_id: None,
            ..ctx
        };
        let refused = build_inner_request("compact", "", &without_session)
            .unwrap_or_else(|| panic!("compact must have a row"));
        assert!(
            matches!(refused, CommandEffect::NeedsSession),
            "compact must refuse a call that names no session"
        );
    }

    #[test]
    fn lsp_workflow_forms_build_typed_session_scoped_requests() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "src/lib.rs:5:7 outgoing",
            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) =
            build_inner_request("lsp", "call-neighbors", &ctx)
        else {
            panic!("call-neighborhood command must build its typed request");
        };
        let value = serde_json::to_value(request).expect("request serializes");
        assert_eq!(value["type"], "lsp_workflow_execute");
        assert_eq!(value["request"]["session_id"], "session");
        assert_eq!(value["request"]["workflow"], "call_neighborhood");
        assert_eq!(value["request"]["primary_path"], "src/lib.rs");
        assert_eq!(value["request"]["line"], 5);
        assert_eq!(value["request"]["column"], 7);
        assert_eq!(value["request"]["direction"], "outgoing");
    }

    #[test]
    fn lsp_workflow_rejects_malformed_position_and_excess_related_paths() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "src/lib.rs:not-a-position",
            authority: None,
            turn_id: None,
        };
        assert!(matches!(
            build_inner_request("lsp", "impact", &ctx),
            Some(CommandEffect::UnreadableArgument)
        ));
        let ctx = CommandContext {
            argument: "primary.rs a.rs b.rs c.rs d.rs e.rs f.rs g.rs h.rs i.rs",
            ..ctx
        };
        assert!(matches!(
            build_inner_request("lsp", "repair cross", &ctx),
            Some(CommandEffect::UnreadableArgument)
        ));
    }

    /// An unreadable argument is refused as such, and the form stays
    /// served.
    ///
    /// The two facts are one invariant: serve-ability is a property of the
    /// form, so a caller that got the argument wrong must be told the
    /// argument was wrong — not that the daemon does not serve the
    /// command.
    #[test]
    fn an_unreadable_argument_is_refused_and_the_form_stays_served() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "channel-1 not-a-number",

            authority: None,
            turn_id: None,
        };
        let effect = build_inner_request("chat", "sync", &ctx);
        assert!(
            matches!(effect, Some(CommandEffect::UnreadableArgument)),
            "a cursor the daemon cannot read must be its own outcome"
        );
        assert!(
            serves_form("chat", "sync"),
            "a form whose argument was wrong is still served"
        );
        // The same argument with a readable cursor builds.
        let ctx = CommandContext {
            argument: "channel-1 42",
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("chat", "sync", &ctx),
                Some(CommandEffect::Ready(_))
            ),
            "a readable cursor must build the row"
        );
    }

    /// A session-scoped row refuses when the caller named no session.
    ///
    /// The refusal is distinct from `command_not_served`: the daemon serves
    /// the form, it just cannot guess which session the caller meant.
    #[test]
    fn a_session_scoped_row_refuses_without_a_session() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: None,
            argument: "",

            authority: None,
            turn_id: None,
        };
        let effect = build_inner_request("share", "", &ctx).expect("share has a row");
        assert!(
            matches!(effect, CommandEffect::NeedsSession),
            "share acts on a session and must refuse without one"
        );
        // A row that does not act on a session still builds.
        let effect = build_inner_request("policy", "", &ctx).expect("policy has a row");
        assert!(
            matches!(effect, CommandEffect::Ready(_)),
            "policy does not act on a session and must build without one"
        );
    }

    /// A form with no row is not served, and the daemon says so.
    #[test]
    fn a_form_with_no_row_is_not_served() {
        assert!(!serves_form("not_a_command", ""));
        assert!(!serves_form("reload", "not_a_form"));
    }

    /// The three promotion forms are one request; the action is the form's meaning.
    #[test]
    fn the_promotion_rows_name_the_action_the_form_means() {
        use crate::protocol::skill::{SkillPromotionActionDto, SkillTargetScopeDto};

        let context = |argument: &'static str| CommandContext {
            project_id: "project",
            workspace_id: "workspace-1",
            session_id: Some("session-1"),
            argument,
            authority: None,
            turn_id: None,
        };
        let request = |command_id: &str, form: &str, argument: &'static str| {
            let Some(CommandEffect::Ready(inner)) =
                build_inner_request(command_id, form, &context(argument))
            else {
                panic!("{command_id}/{form} {argument:?} must build a request");
            };
            let CoreRequest::SkillPromotion { request } = *inner else {
                panic!("{command_id} must build a promotion request");
            };
            request
        };

        let begin = request("skill", "promote", "habit-7");
        assert_eq!(begin.action, SkillPromotionActionDto::Begin);
        assert_eq!(begin.habit_id.as_deref(), Some("habit-7"));
        assert_eq!(
            (begin.workspace_id.as_str(), begin.session_id.as_str()),
            ("workspace-1", "session-1"),
            "the workflow is keyed on the workspace and names the session"
        );

        let list = request("skill", "proposals", "");
        assert_eq!(list.action, SkillPromotionActionDto::List);
        assert_eq!(list.proposal_id, None);

        let preview = request("skill", "proposal", "proposal-3");
        assert_eq!(preview.action, SkillPromotionActionDto::Preview);
        assert_eq!(preview.proposal_id.as_deref(), Some("proposal-3"));

        let publish = request("skill", "proposal", "publish proposal-3 global");
        assert_eq!(publish.action, SkillPromotionActionDto::Publish);
        assert_eq!(
            publish.target_scope,
            Some(SkillTargetScopeDto::Global),
            "the publication names the scope the caller asked for"
        );
        assert_eq!(publish.proposal_id.as_deref(), Some("proposal-3"));

        let reject = request("skill", "proposal", "reject proposal-3");
        assert_eq!(reject.action, SkillPromotionActionDto::Reject);

        // An unreadable scope is refused, not defaulted: it decides where the skill lands.
        let Some(CommandEffect::UnreadableArgument) = build_inner_request(
            "skill",
            "proposal",
            &context("publish proposal-3 global-write"),
        ) else {
            panic!("an unknown publication scope must be refused");
        };
    }

    /// `/Loop` is one durable interval schedule on the caller's session.
    #[test]
    fn the_loop_row_schedules_an_interval_job_on_the_callers_session() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace-1",
            session_id: Some("session-1"),
            argument: "5m \"check status\"",
            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(inner)) = build_inner_request("loop", "", &ctx) else {
            panic!("loop must build a request");
        };
        let CoreRequest::ScheduleCreate { spec } = *inner else {
            panic!("loop must create a durable schedule");
        };
        assert_eq!(
            spec.kind.get("kind").and_then(|kind| kind.as_str()),
            Some("interval"),
            "a loop is an interval schedule"
        );
        assert_eq!(
            spec.kind
                .get("every")
                .and_then(|every| every.get("secs"))
                .and_then(|secs| secs.as_u64()),
            Some(300),
            "the interval is the duration the caller typed"
        );
        assert_eq!(
            spec.session_id.as_deref(),
            Some("session-1"),
            "the schedule runs against the caller's own session"
        );
        assert_eq!(spec.workspace_id, "workspace-1");

        // Neither an absent session nor an unreadable interval is defaulted.
        let without_session = CommandContext {
            session_id: None,
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("loop", "", &without_session),
                Some(CommandEffect::NeedsSession)
            ),
            "loop acts on a session and must refuse when the caller names none"
        );
        let bad_interval = CommandContext {
            argument: "soon \"check status\"",
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("loop", "", &bad_interval),
                Some(CommandEffect::UnreadableArgument)
            ),
            "an interval the daemon cannot read must be its own outcome"
        );
    }

    /// The sandbox write carries the profile and the revision, so it stays checked.
    #[test]
    fn the_sandbox_row_carries_the_profile_and_the_revision() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace-1",
            session_id: Some("session-1"),
            argument: "read-only 4",
            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(inner)) = build_inner_request("sandbox", "", &ctx) else {
            panic!("sandbox must build a request");
        };
        assert!(
            matches!(
                inner.as_ref(),
                CoreRequest::SandboxProfileSet { sandbox_profile, expected_revision }
                    if sandbox_profile == "read-only" && *expected_revision == Some(4)
            ),
            "the sandbox row must set the named profile against the revision the caller holds"
        );
    }

    /// The cancel's authority is the **run's own** binding, not the caller's.
    #[test]
    fn the_cancel_is_authorized_against_the_runs_own_binding() {
        let ctx = CommandContext {
            project_id: "caller-project",
            workspace_id: "caller-workspace",
            session_id: Some("caller-session"),
            argument: "run-1",
            authority: Some(CommandAuthority {
                project_id: "run-project",
                workspace_id: "run-workspace",
                session_id: Some("run-session"),
            }),
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("shell", "kill", &ctx) else {
            panic!("shell_kill must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::HumanShellRunCancel { request }
                    if request.run_id == "run-1"
                        && request.project_id == "run-project"
                        && request.workspace_id == "run-workspace"
                        && request.session_id.as_deref() == Some("run-session")
            ),
            "the cancel must name the run's own binding, not the caller's scope"
        );
    }

    /// A run the daemon does not hold has no binding, so the row refuses.
    #[test]
    fn a_cancel_with_no_resolved_run_refuses_the_call_and_stays_served() {
        let ctx = CommandContext {
            project_id: "caller-project",
            workspace_id: "caller-workspace",
            session_id: Some("caller-session"),
            argument: "run-1",
            authority: None,
            turn_id: None,
        };
        assert!(
            matches!(
                build_inner_request("shell", "kill", &ctx),
                Some(CommandEffect::UnreadableArgument)
            ),
            "a cancel the daemon cannot resolve must refuse the call"
        );
        assert!(
            serves_form("shell", "kill"),
            "a cancel whose run is unknown is still a served form"
        );
        let ctx = CommandContext {
            argument: "",
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("shell", "kill", &ctx),
                Some(CommandEffect::UnreadableArgument)
            ),
            "a cancel that names no run must refuse the call"
        );
    }

    /// The presence panel's project travels in the argument.
    #[test]
    fn the_presence_row_carries_its_project_in_the_argument() {
        let ctx = CommandContext {
            project_id: "scope-project",
            workspace_id: "scope-workspace",
            session_id: Some("scope-session"),
            argument: "panel-project",
            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) =
            build_inner_request("collaborators", "presence", &ctx)
        else {
            panic!("the presence form must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::PresenceSnapshotGet { project_id } if project_id == "panel-project"
            ),
            "the presence row must read the project the argument names"
        );
        let ctx = CommandContext {
            argument: "",
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("collaborators", "presence", &ctx),
                Some(CommandEffect::UnreadableArgument)
            ),
            "a presence read with no project must refuse the call"
        );
        assert!(
            serves_form("collaborators", "presence"),
            "a presence read with no project is still a served form"
        );
    }

    /// The Collaboration rows carry their identifiers in the argument.
    ///
    /// The turn id and the channel are not in the scope, so the argument is
    /// where they travel. The test pins the encoding, because a frontend
    /// that encoded them differently would address the wrong turn or the
    /// wrong channel.
    #[test]
    fn the_collaboration_rows_carry_their_identifiers_in_the_argument() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "turn-1",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("stop", "", &ctx) else {
            panic!("stop must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::TurnCancel { session_id, turn_id }
                    if session_id == "session" && turn_id == "turn-1"
            ),
            "the stop row must cancel the named turn of the named session"
        );

        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "channel-1 message-1",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("chat", "actions", &ctx)
        else {
            panic!("chat_action_list must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ChatActionList { channel_id, message_id, limit }
                    if channel_id == "channel-1"
                        && message_id.as_deref() == Some("message-1")
                        && limit.is_none()
            ),
            "the action-list row must address the channel and the message"
        );

        // A channel with no message id lists the channel's own actions.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "channel-1",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("chat", "actions", &ctx)
        else {
            panic!("chat_action_list must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ChatActionList { channel_id, message_id, .. }
                    if channel_id == "channel-1" && message_id.is_none()
            ),
            "an action listing with no message id must list the channel's actions"
        );
    }

    /// The rows whose whole identifier travels as the argument.
    ///
    /// The projection subscription is named by an id the frontend holds, and
    /// nothing else. The test pins the encoding because a frontend that
    /// encoded it differently would unsubscribe the wrong subscription.
    #[test]
    fn the_identifier_rows_carry_their_identifier_in_the_argument() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "subscription-1",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("stop_observing", "", &ctx)
        else {
            panic!("stop_observing must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ProjectionUnsubscribe { subscription_id }
                    if subscription_id.as_str() == "subscription-1"
            ),
            "the unsubscribe row must name the subscription the daemon issued"
        );
    }

    /// The policy rows name no session, and the preference rows cannot.
    ///
    /// The effective runtime policy is a
    /// **global** reading, so the `policy` row names no session even when
    /// the scope carries one. `approval` and `reasoning` are unit variants:
    /// their requests carry no session field at all.
    #[test]
    fn the_policy_rows_name_no_session() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("policy", "", &ctx) else {
            panic!("policy must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ExecutionPolicyGet { session_id } if session_id.is_none()
            ),
            "the policy row must read the global effective policy, not a session's"
        );

        let Some(CommandEffect::Ready(request)) = build_inner_request("approval", "", &ctx) else {
            panic!("approval must build a request");
        };
        assert!(
            matches!(request.as_ref(), CoreRequest::ApprovalPreferenceGet),
            "the approval row must read the approval preference"
        );

        let Some(CommandEffect::Ready(request)) = build_inner_request("reasoning", "", &ctx) else {
            panic!("reasoning must build a request");
        };
        assert!(
            matches!(request.as_ref(), CoreRequest::ReasoningPreferenceGet),
            "the reasoning row must read the reasoning preference"
        );
    }

    /// The rows that act on a session the **caller** named carry that
    /// session in the argument.
    ///
    /// The scope's session is the *attached*
    /// session; the share surface and `/observe` name another one. So the
    /// session id travels as the argument, and a call that names none is
    /// refused with `no_session` rather than silently retargeted at the
    /// attached session.
    #[test]
    fn the_session_named_rows_carry_their_session_in_the_argument() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("attached-session"),
            argument: "named-session",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("share", "", &ctx) else {
            panic!("share must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::SessionShare { session_id } if session_id == "named-session"
            ),
            "the share row must act on the session the caller named"
        );

        let Some(CommandEffect::Ready(request)) = build_inner_request("unshare", "", &ctx) else {
            panic!("unshare must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::SessionUnshare { session_id } if session_id == "named-session"
            ),
            "the unshare row must act on the session the caller named"
        );

        let Some(CommandEffect::Ready(request)) = build_inner_request("export", "", &ctx) else {
            panic!("export must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::SessionExport { session_id } if session_id == "named-session"
            ),
            "the export row must act on the session the caller named"
        );

        let Some(CommandEffect::Ready(request)) = build_inner_request("observe", "", &ctx) else {
            panic!("observe must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ProjectionSubscribe { request }
                    if request.scope_id == "named-session"
            ),
            "the observe row must follow the session the caller named"
        );

        // A call that names no session is refused as such.
        let ctx = CommandContext {
            argument: "",
            ..ctx
        };
        for command_id in ["share", "unshare", "export", "observe"] {
            assert!(
                matches!(
                    build_inner_request(command_id, "", &ctx),
                    Some(CommandEffect::NeedsSession)
                ),
                "{command_id} acts on a session and must refuse when the caller names none"
            );
        }
    }

    /// The network row carries the intent and the revision the caller
    /// holds.
    ///
    /// The revision is the compare-and-swap the policy read published.
    /// Dropping it would turn a checked write into an unchecked one, so
    /// the encoding is pinned: the intent first, the revision second.
    #[test]
    fn the_network_row_carries_the_intent_and_the_revision() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "offline 7",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("network", "", &ctx) else {
            panic!("network must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::NetworkIntentSet { network_intent, expected_revision }
                    if network_intent == "offline" && *expected_revision == Some(7)
            ),
            "the network row must set the named intent against the revision the caller holds"
        );

        // An intent with no revision is still a write; it just carries no
        // compare-and-swap.
        let ctx = CommandContext {
            argument: "offline",
            ..ctx
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("network", "", &ctx) else {
            panic!("network must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::NetworkIntentSet { network_intent, expected_revision }
                    if network_intent == "offline" && expected_revision.is_none()
            ),
            "an intent with no revision must carry no compare-and-swap"
        );

        // A revision that is not a number is the argument's own refusal.
        let ctx = CommandContext {
            argument: "offline later",
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("network", "", &ctx),
                Some(CommandEffect::UnreadableArgument)
            ),
            "a revision the daemon cannot read must be its own outcome"
        );
    }

    /// The task rows carry the listing bound in the argument.
    ///
    /// The bound is how many work orders the caller wants to see, so it
    /// belongs to the caller; the daemon does not pick one for it.
    #[test]
    fn the_task_rows_carry_their_bound_in_the_argument() {
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "200",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("tasks", "", &ctx) else {
            panic!("tasks must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::WorkOrderList { limit, .. } if *limit == Some(200)
            ),
            "the tasks row must list as many work orders as the caller asked for"
        );

        // A bound that is not a number is the argument's own refusal.
        let ctx = CommandContext {
            argument: "many",
            ..ctx
        };
        assert!(
            matches!(
                build_inner_request("tasks", "", &ctx),
                Some(CommandEffect::UnreadableArgument)
            ),
            "a bound the daemon cannot read must be its own outcome"
        );
    }

    /// The rows whose argument carries an identifier and a cursor.
    ///
    /// Each encoding is pinned: a frontend that encoded the cursor
    /// differently would sync from the wrong place, mark the wrong sequence
    /// read, or resume the wrong attachment.
    #[test]
    fn the_cursor_rows_carry_their_identifier_and_cursor_in_the_argument() {
        // The newest window of one channel: the channel alone.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "channel-1",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("chat", "history", &ctx)
        else {
            panic!("chat_history must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ChatHistoryOlder { channel_id, before_seq, limit }
                    if channel_id == "channel-1" && before_seq.is_none() && limit.is_none()
            ),
            "the chat-history row must ask for the unanchored newest window of the channel"
        );

        // The incremental sync: the channel and the cursor.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "channel-1 42",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("chat", "sync", &ctx) else {
            panic!("chat_sync must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ChatSync { channel_id, from_seq, limit }
                    if channel_id == "channel-1" && *from_seq == 42 && limit.is_none()
            ),
            "the chat-sync row must sync the channel from the cursor the frontend holds"
        );

        // The read marker: the channel and the sequence.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "channel-1 42",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("chat", "read", &ctx) else {
            panic!("chat/read must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::ChatReadSet { channel_id, last_read_seq }
                    if channel_id == "channel-1" && *last_read_seq == 42
            ),
            "the chat-read row must mark the named sequence of the channel read"
        );

        // The attach: the handle, and the cursor when the frontend has one.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "handle-1 42",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("terminal", "attach", &ctx)
        else {
            panic!("terminal_attach must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::InteractiveProcessAttach { handle, from_seq, max_bytes }
                    if handle == "handle-1" && *from_seq == Some(42) && max_bytes.is_none()
            ),
            "the attach row must resume the handle from the cursor the frontend holds"
        );
        // The family the command executor must route through the pre-router.
        // Dispatching it straight to the family match is what returned
        // `unimplemented` for every attach.
        assert!(
            matches!(
                crate::core::daemon_family::DaemonRequestFamily::of(request.as_ref()),
                crate::core::daemon_family::DaemonRequestFamily::Interactive
            ),
            "the attach must reach the interactive pre-router, not the family match"
        );

        // An attach with no cursor starts at the oldest retained output.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "handle-1",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("terminal", "attach", &ctx)
        else {
            panic!("terminal_attach must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::InteractiveProcessAttach { handle, from_seq, .. }
                    if handle == "handle-1" && from_seq.is_none()
            ),
            "an attach with no cursor must start at the oldest retained output"
        );

        // The resume: the attachment and the cursor.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "attachment-1 42",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("terminal", "resume", &ctx)
        else {
            panic!("terminal_resume must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::InteractiveProcessResume { attachment_id, from_seq, max_bytes }
                    if attachment_id == "attachment-1" && *from_seq == 42 && max_bytes.is_none()
            ),
            "the resume row must resume the attachment from the cursor the frontend holds"
        );

        // The job wait: the job id, and the bound when the frontend asked
        // for one.
        let ctx = CommandContext {
            project_id: "project",
            workspace_id: "workspace",
            session_id: Some("session"),
            argument: "job-1",

            authority: None,
            turn_id: None,
        };
        let Some(CommandEffect::Ready(request)) = build_inner_request("test", "", &ctx) else {
            panic!("test must build a request");
        };
        assert!(
            matches!(
                request.as_ref(),
                CoreRequest::JobWait { job_id, timeout_ms }
                    if job_id == "job-1" && timeout_ms.is_none()
            ),
            "the job-wait row must wait for the named job"
        );
    }
}
