# Sessionless IDE Surface Milestone 008 — Audit corrective: toast corpus, cross-session delivery, and project vocabulary

Status: closed 2026-12-18 — WP-A–E implemented and receipted; closure `plans/closure/sessionless-ide-surface-corrective/008-status.md`
Repository baseline: `4155db565` on `feat/auto-20261217-8ab62ae2` (clean at plan time, 2026-12-17)

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md`, `plans/001-terminology-and-domain-model.md`
Applicable ADRs: `plans/adrs/ADR-0087-cross-session-notifications-are-attention-scoped.md` (accepted 2026-12-10)
Primary class: capability + invariant

Corrective provenance:
- Original plans: `plans/implementation/sessionless-ide-surface-corrective/003-toast-policy-and-cross-session-delivery.md` (unclosed; superseded by this plan — WP-A policy/skill and WP-B startup surfaces landed, WP-C, WP-D and WP-E unclosed), and `plans/implementation/sessionless-ide-surface-corrective/002-project-identity-and-agent-trust.md` with closure `plans/closure/sessionless-ide-surface-corrective/002-status.md` (WP-F inventory claim factually corrected).
- Originating work order: `/Users/davidbowman/projects/screenshots/noactivesession/work_order.md`.
- Work order 3 audit evidence: `/Users/davidbowman/projects/screenshots/workorder3/audit/audit-wo1.md`, `audit-wo2.md`, `audit-notes.md`.
- Work order 2 audit result: no corrective production finding; dispositions are recorded in §17.3.

## 1. Objective (one bounded outcome)

Finish the unclosed work of S003 — a toast corpus with machine-enforced class eligibility and a live, attention-scoped cross-session notification path carrying origin identity — and finish the unclosed project-vocabulary claim of S002, with the guards and tests that would have caught each finding and a live two-session receipt on the real event path.

## 2. Why this milestone is ready

- ADR-0087 is accepted and fixes the four classes, the default-on gate, the content-free payload shape and the verification requirement; no new ADR is needed.
- The toast policy (rules 1–9 and the closed class) is authoritative in `architecture/tui.md` § *The notification surface*; `.opencode/skills/toast/SKILL.md` points at it; `docs/toast-disposition.toml`, `scripts/check_toast_disposition.py` with its sanctioned writer and `--self-test` exist.
- The event substrate exists: `CoreEvent` (tagged serde enum in `crates/codegg-protocol/src/core.rs`), `EventLog::{publish, subscribe, replay_from}`, `core_event_type`/`core_event_metadata` in `src/core/mod.rs`, `safe_publication::classify` in `crates/codegg-core/src/projection_replay/safe_publication.rs`, raw socket filters and the live forwarder in `src/core/transport/daemon_socket.rs`, the client subscribe frames in `crates/codegg-client/src/local.rs`, and the TUI `App::apply_core_event`.
- Config precedent: `NotificationConfig` in `crates/codegg-config/src/schema.rs` (serde default), read at TUI construction (`App::with_config`) and refreshed by the config watcher in `crates/codegg-tui/src/runtime/event_loop.rs`.
- Daemon task precedent: `CoreDaemon::start_event_bridge` (`src/core/daemon_bootstrap.rs`) starts before recovery in the canonical hydrate → bridge → recover sequence; `spawn_turn_reaper` (`src/core/daemon_control.rs`) shows the synchronous-subscribe-before-spawn readiness rule.
- S001, S002, S004, S005, S006 and S007 are closed; baseline `4155db565` is clean.

## 3. Current implementation evidence (measured 2026-12-17 at `4155db565`)

**Toast corpus and guard.**
- `python3 scripts/check_toast_disposition.py --report` and the manifest: 649 entries = 317 `removed` tombstones, 310 `alert`, 10 `result`, 11 `repeated`, 1 `echo`; 332 live groups covering 565 live calls; no `test` entries. The 22 live non-alert production groups are listed in §18.1.
- Policy rules 5–9 and the closed class exist in `architecture/tui.md`; the guard enforces only that every observed site is recorded, counts match, and the disposition is in the vocabulary. A live `result`, `echo`, `repeated`, `duplicate` or `unclassified` entry passes the guard today, so the corpus the policy forbids still ships green.
- The sanctioned writer (`--write --decisions FILE`) preserves an existing entry's disposition, updates counts, drops stale non-tombstone entries, inserts new-site decisions, and refuses to create tombstones or change dispositions. The manifest preamble and `DISPOSITIONS` still list the non-policy classes as live.
- S003 plan §17.3 guidance-tail sites still ship: `app/mod.rs::open_subagent_tab`, `commands/project_session.rs::invalidate_pending_session_submit` (two literals), `commands/agent_editor.rs::apply_agent_selection` ("press `e` to write an override"), `commands/editor.rs::open_document_as_tab`, `commands/interactive_terminal.rs::focus_terminal_panel` ("press i for a new shell"), `commands/shell.rs::begin_shell_ask` (the whole prompting toast), `commands/work_orders.rs::apply_trigger_created` (two literals) and `commands/turn_control.rs::stop` ("Try again in a moment."). The audit found further guidance-shaped alert copy (e.g. `commands/agent_editor.rs` override hints, `commands/interactive_terminal.rs` `/terminal-*` hints, `commands/subagent_steer.rs::arm_addressee_from_focused_tab`, `commands/project_picker.rs::open_or_focus_project`, `commands/turn_control.rs::apply_retry_result`, `commands/policy.rs` "see /policy", `commands/team.rs`, `commands/editor.rs` "Select a project tab first" / "Restore the workspace...", observer-mode "Use /stop-observing to resume").
- Prompt affordances already exist for two echo sites: `App::llm_buffer_key_hints` renders `press {key} again to stop agent` when `stop_armed_at` is set, and the Sessions dialog renders `delete {count} empty session(s)? C again confirms` from `cleanup_arm`. `begin_shell_ask` sets `pending_shell_ask` but has no rendered affordance, so its toast is the only prompt-state signal.

**Cross-session notifications.**
- `CoreEvent` has no attention-notification variant and no four-class enum; `crates/codegg-config/src/schema.rs::NotificationConfig` has `enabled`, `on_task_complete`, `on_error`, `audio`, `quiet_hours` and no gate key; `codegg.example.jsonc` documents no `notifications` block.
- Live raw delivery filters by session: `event_matches_raw_filter` (`src/core/event_log.rs`) matches only the filtered session (plus sessionless allowlisted events when `include_global`), and `forward_events_with_observer` in `src/core/transport/daemon_socket.rs` writes only matching envelopes. `CoreFrame::Subscribe` appends a `Vec<EventFilter>`; a connection subscribed to session A never receives session B's events.
- `EventLog::replay_from` filters with `event_matches_filter` (session equality or global), and `should_persist` lists the persisted event types; no attention event exists to replay or persist.
- Source lifecycle events exist on the log: `TurnCompleted` / `TurnFailed` are published directly by `src/agent/turn_runtime.rs` (and recovery publishes `TurnFailed` for interrupted turns in `src/core/daemon_bootstrap.rs`); `QuestionPending`, `SubagentCompleted` and `SubagentFailed` are bridged from `GlobalEventBus` (`start_event_bridge` / `bridge_app_event`). `completion_notification` maps a stop reason `"error"` to failure.
- TUI `App::apply_core_event` handles `TurnCompleted`, `TurnFailed`, `QuestionPending`, subagent and other events for the active session; there is no foreign-session attention arm, no origin-identity toast, no gate field on `App`, and no dedupe case for crossing notifications.
- There is no closure record at `plans/closure/sessionless-ide-surface-corrective/003-status.md` and no two-session receipt under `/Users/davidbowman/projects/screenshots/workorder3/`.

**Project vocabulary and planning records.**
- Rendered TUI copy still calls the project "workspace" at sites the S002 closure did not inventory, including `app/prompt_turn.rs` (`select the workspace again` twice, `selected project and workspace`), `app/project_session.rs` (`session workspace is being resolved`), `app/state/execution_context.rs` (`select or restore the workspace`, `active project has an empty workspace root`), `app/mod.rs` (`Workspace registration must complete first`), `commands/agents.rs` (`/reload requires a registered project and workspace`), `commands/agent_editor.rs` (`Agent actions need a resolved project and workspace`), `commands/file_tree.rs` (`the selected project has no canonical workspace binding`), `commands/project_init.rs` (`/init requires a registered project and workspace`), `commands/editor.rs` (`the selected project has no bound workspace` and its `Restore the workspace before opening...` tail), `command.rs` (`Browse workspace files`, `Open a workspace document ...`), `runtime/command_dispatch.rs` (`Checkpoint belongs to another workspace`), `components/editor.rs` (`for this workspace`, `outside workspace; display only`), `components/dialogs/session.rs` (`this workspace`), `components/dialogs/task_schedule.rs` (`workspace: {}`), `state/work_orders.rs` (`workspace/worktree conflict`), `editor.rs` key hints (`one workspace root`, `workspace diagnostics`, `workspace symbol picker`, `workspace diagnostic picker`, `workspace-relative path`), `file_tree.rs` root diagnostics, and the `workspace_dashboard.rs` / `workspace_view.rs` copy. The terminology document defines a workspace as one concrete checkout/root/binding and forbids using `workspace` as a synonym for project; technical terms (`workspace_id`, `workspace-write`, `/test workspace`, a workspace root or binding where it truly names the checkout) are legitimate. The full baseline inventory is re-derived with the WP-B guard.
- `plans/closure/sessionless-ide-surface-corrective/002-status.md` §4.1 claims the remaining rendered "workspace" text is only identifiers, internal labels or S007 prompt-target refusals and that "No rendering surface calls the project 'workspace'"; the measured sites above contradict that claim.
- `plans/registry.md` is internally contradictory: the closed Sessionless row says S003 "remains a separate ready milestone" and that S001's LSP work has "its own receipt outstanding" while the S004 row records it closed with receipt `s004-sessionless-lsp-20261211T1626`; the active roadmap row still says "S002 unblocked and mid-milestone; S003 in progress"; the S003 row marks it **ready**.
- Two TUI comments still say "no active session" (`crates/codegg-tui/src/app/commands.rs:571`, `crates/codegg-tui/src/app/mod.rs:12735`).

## 4. Invariants that must not regress

- Every toast-emitting site remains recorded; `docs/toast-disposition.toml` is written only through the sanctioned writer; a removed site is a zero-count tombstone whose messages record what went and which persistent surface carries the information now.
- After WP-C, every live production toast disposition is `alert`; test sites carry `test`; no live production site is `echo`, `result`, `duplicate`, `repeated` or `unclassified`.
- Toast policy rules 1–9 and the closed class remain authoritative in `architecture/tui.md`; every site still has a persistent home (log record or persistent surface) when removed from the toast box.
- A crossing notification carries the publishing session id, project id, class and a short bounded label only — no transcript text, message content, tool arguments/output, provider text or credentials.
- Only the four ADR-0087 classes exist (`agent_question`, `agent_stopped`, `agent_failed`, `subagent_stopped`); informational, result and echo classes never cross.
- The gate is read at render time; off means no crossing toast and no queued/replayed delivery; the originating session uses its existing path and does not double-render; the receiving frontend never switches session.
- The publisher does not block on an absent or lagging receiver and retains nothing unbounded; the new event is not persisted to SQLite and is not replayed to unrelated sessions.
- Project vocabulary: rendered copy names the logical project "project" and the concrete checkout "workspace" only where the domain workspace/root is meant; durable identifiers, protocol fields, persisted keys, routes, sandbox profile `workspace-write`, `/test workspace` and the S002 one-way rename boundary are unchanged.
- No regression to S001–S007 capabilities; no storage migration; no push; `scripts/verify.sh full` is not run.

## 5. Scope

### In scope

- WP-A: planning-record reconciliation (S003 supersession, S002 closure factual correction, registry/roadmap rows).
- WP-B: project-vocabulary inventory, copy fixes in production TUI source, pinning tests, and a production-literal vocabulary guard with `--self-test` wired into `scripts/verify.sh` and CI.
- WP-C: toast corpus audit at HEAD; every live non-alert production group dispositioned to `alert` or a `removed` tombstone; every live alert reviewed against rules 5–9 and trimmed/retired; prompt-affordance moves; writer/guard enforcement of class eligibility with `--self-test`; policy docs and skill updated.
- WP-D: one additive `CoreEvent` attention-notification variant with a four-class enum, one daemon-owned forwarder deriving attention events from live source lifecycle events, the `notifications.cross_session` config key (default `true`), raw live cross-session delivery without foreign replay, TUI receiving render with origin identity, gate and dedupe, and the corresponding docs/example config.
- WP-E: live two-session receipt on the real event path in an isolated home, including gate-off suppression, with no development mock left in production code.

### Explicitly out of scope

- Audio, desktop, push or remote-node delivery; the desktop frontend's inline alerts; the `/tui` WebSocket remote feed beyond compiling/ignoring the additive variant.
- Any change to toast geometry, the painter, or the notification history format.
- Renaming durable/protocol identifiers (`workspace_id`, workspace keys, routes) or changing config schema beyond the additive `notifications.cross_session` key.
- Reopening closed S001–S007 production scope or workorder 4 work.

## 6. Required production changes

### Core/domain

- Add the attention class as a closed four-variant enum in `crates/codegg-protocol/src/core.rs` serialized `snake_case`: `agent_question`, `agent_stopped`, `agent_failed`, `subagent_stopped`.
- Add the additive `CoreEvent` variant carrying `session_id`, `project_id`, `class` and a bounded `label` (final field names may follow local style; the contract is identity + class + bounded label only).
- The daemon owns one attention forwarder that observes live `EventLog` publications and maps source lifecycle events to attention classes: `QuestionPending` → `agent_question`; `TurnFailed` → `agent_failed`; `TurnCompleted` → `agent_failed` only for the failure stop reason (`"error"`) and `agent_stopped` otherwise; `SubagentCompleted` and `SubagentFailed` → `subagent_stopped`. It ignores its own attention events (no recursion) and events it does not classify.
- Compose the label in the daemon from identity only: project display name (or bounded project id fallback) and session label (existing title resolver/`spoken_session_name` fallback to a short id prefix), whitespace-normalized, control-character-free, single-line and bounded (e.g. 80 chars). It must not copy turn error messages, question text, tool names/arguments, output or credentials.
- Register the new event in `core_event_type` (`attention_notification`), `core_event_metadata` (`(Some(session_id), None)`), `safe_publication::classify` (not projection-disclosable, no projection mapping), `has_safe_origin` (non-empty session id) and `should_persist` (absent, so no SQLite event-log persistence).

### Storage and migrations

- None. No schema version change, no new table, no migration, no projection-store mapping.

### Protocol and DTOs

- Additive `CoreEvent` variant and enum only; existing frames and request/response shapes are unchanged. Every exhaustive `CoreEvent` match (including `src/server/ws.rs` remote TUI mapping and other adapters) gains a harmless arm that ignores/does not render it; no adapter drops the connection on it.

### Runtime and concurrency

- Spawn the attention forwarder from the daemon construction/bridge path beside `start_event_bridge`, creating its `EventLog::subscribe()` receiver synchronously before spawn (same readiness rule as `spawn_turn_reaper`), so both live turns and the one-per-interrupted-turn recovery `TurnFailed` are classified and no event published after startup is lost to a subscribe race.
- The forwarder only reads new envelopes; it never replays historical events and never blocks the publisher. A broadcast lag skips missing envelopes rather than buffering unbounded.
- Raw live delivery: `event_matches_raw_filter` admits the attention event for any non-empty connection subscription filter regardless of subscribed session (including global-only), while `event_matches_filter` and `replay_from` keep session/global scoping so foreign-session attention events are never replayed on subscribe or on reconnect.
- Config: add `cross_session: Option<bool>` to `NotificationConfig` with `unwrap_or(true)` at every read; no other notification field changes meaning.

### Frontend or operator surface

- TUI `App` stores the cross-session gate initialized from config and refreshed on every config reload path (watcher and explicit reload). `apply_core_event` handles the attention event: skip when the event's session id equals the active session id; skip when the gate is off; otherwise emit a toast at one recorded crossing site whose message names the class and the origin label and never switches session. The toast manager's existing message+callsite dedupe collapses bursts; the notification history remains the audit trail.
- WP-C prompt-affordance moves: `begin_shell_ask` surfaces the pending shell-ask target (run id and Esc-to-cancel) on the composer's prompt/armed affordance and deletes its toast; `start_empty_cleanup` and `toggle_stop_or_resume` rely on the existing Sessions-dialog and key-hint affordances, each pinned by a render test; any other removed site that was the only signal gets a log record or persistent-surface home before removal.

### Security and authorization

- The crossing event payload is content-free (ids, class, bounded label); add a serialization test asserting no message/transcript/tool payload fields exist and the label is bounded, single-line and free of control characters.
- No foreign-session replay or persistence: replay tests prove a subscriber to session A reconnecting with `from_event_seq` receives no attention event from session B; the projection seam does not convert or store the event.
- The receiving render is gated at the frontend; turning the gate off prevents rendering with no stored queue to replay later.

### Documentation and static guards

- `architecture/tui.md`: update the notification-surface contract (policy enforcement: live production dispositions are `alert` or tombstones; guard/ writer transition behavior; cross-session attention event classes, origin label, gate read at render time, raw live-only delivery, no double render). Keep the single authoritative policy there.
- `docs/tui.md`: document cross-session notifications and `notifications.cross_session`; `codegg.example.jsonc` gains the documented `notifications.cross_session` key and validates with `codegg validate --config codegg.example.jsonc`.
- `.opencode/skills/toast/SKILL.md`: state the class-eligibility guard rule, the transition/tombstone writer path, and the crossing-toast site requirement; verify with `check_first_party_skills.py`.
- Extend `scripts/check_toast_disposition.py`: fail a live production disposition outside `alert` (test sites stay `test`, tombstones stay `removed`); extend the sanctioned writer/decisions schema to accept reviewed transitions for existing production sites — re-dispose to `alert` or retire to a `removed` tombstone with recorded `messages` (count zero) — while refusing to resurrect or mutate tombstones; add `--self-test` cases for both the class rejection and the transition/tombstone paths; update the manifest preamble/vocabulary via the writer.
- Add `scripts/check_project_vocabulary.py` and a recorded manifest (e.g. `docs/project-vocabulary.toml`) covering production string literals under `crates/codegg-tui/src` that contain the word `workspace`, scanned with `scripts/rust_test_scan.py` (excluding `#[cfg(test)]` regions and test-only module files). Every observed literal is recorded under path+symbol with disposition `technical` (names the domain workspace/root/binding, a command token, a path token or an identifier) or a `removed` tombstone (rewritten to project copy); an unrecorded literal, a stale entry, or a live `project`-copy disposition fails. Provide `--self-test` injecting both an unrecorded literal and a stale entry, a `--report` inventory mode, and wire `plain` + `self-test` lines into `scripts/verify.sh` `run_guards()` and `.github/workflows/ci.yml` (matching the existing guard-wiring pattern).

## 7. Ordered work packages

### Work package A — Audit record and planning-corpus reconciliation

Intent: make the audit findings and the supersession durable and remove contradictory status statements.

Required changes: supersede `003-toast-policy-and-cross-session-delivery.md` in place (status line only; history unchanged); register S008 in `plans/registry.md` and the roadmap addendum §12 with a dated entry; reconcile the closed Sessionless row, the active roadmap row and the S003 row (S004 receipt recorded, S003 superseded by S008); append a dated factual correction to `002-status.md` §4.1 after the false residual paragraph (do not rewrite the historical claim); keep the workorder provenance audit notes current.

Acceptance evidence: the registry rows agree with the roadmap table and plan statuses; `cargo fmt --all --check` and the repository doc/planning guards pass; no source code changes.

### Work package B — Project vocabulary completion and regression guard

Intent: finish the S002 WP-F inventory claim and make a regression impossible to ship quietly.

Required changes: derive the exhaustive production TUI literal inventory containing `workspace`; rewrite every literal that uses "workspace" for the logical project to "project" (updating every pinning test deliberately with old and new values recorded); for each remaining literal decide against the terminology document whether it names the domain workspace/root/binding, a command token, a path token or a persistent identifier, and record it in the vocabulary manifest as `technical` with a reason; alternatively rewrite it and record a `removed` tombstone. Add the guard and manifest described in §6, wire `--self-test` + plain check into `scripts/verify.sh` and CI, and prove a planted forbidden literal fails (self-test). Append the dated factual correction to `002-status.md` §4.1.

Acceptance evidence: `check_project_vocabulary.py --self-test` and plain check pass; `check_project_vocabulary.py --report` shows zero live literals with a `project` disposition; the old→new copy table is recorded in the closure; the TUI render/test suite is green for the updated pinning tests.

### Work package C — Toast corpus audit, class enforcement, and prompt-affordance moves

Intent: bring every live toast site into the codified policy and make class eligibility machine-enforced.

Required changes: execute §18.1's per-group verdicts — re-dispose genuine failures/refusals to `alert`; remove echo/result/guidance-only groups as `removed` tombstones (with a log record or persistent-surface home where information is not already visible); inspect `app/modal.rs::show_short_or_info` call sites before choosing `alert` vs tombstone; retire the `commands/memory.rs` usage toasts (usage belongs in the command surface/palette) and the `commands/chat.rs::show_chat` guidance toast; move `start_empty_cleanup` and `toggle_stop_or_resume` off toasts (existing affordances) and `begin_shell_ask` onto a composer prompt affordance with a focused render test. Review every remaining live `alert` against rules 5–9 (starting from §18.2's measured tails and the audit's extra candidates), trimming guidance/key/usage tails to the condition; keep the two value-enumeration sites (`commands/shell.rs::handle_shell_expand`, `commands/subagent_steer.rs::dispatch_addressee_command`); record every change in the corpus audit table. Extend the guard/writer and `--self-test` as described in §6; update the manifest exclusively through the writer (never hand-edit). Update `architecture/tui.md`, `docs/tui.md` (if it states the disposition vocabulary) and `.opencode/skills/toast/SKILL.md`.

Acceptance evidence: manifest disposition counts before/after (before: 649 entries — 317 removed, 310 alert, 10 result, 11 repeated, 1 echo; after: zero live `echo`/`result`/`duplicate`/`repeated`/`unclassified`, every live production entry `alert`, 22 non-alert groups converted to `alert` or tombstone); `check_toast_disposition.py --self-test` (with new cases) and plain check pass; the audit table (class → sites → disposition → persistent home) is in the closure; render tests for the three prompt-affordance sites pass; no new log-only toast copy remains.

### Work package D — Attention notification event, gate, and receiving render

Intent: deliver ADR-0087 on the real path.

Required changes: land the protocol variant/enum, daemon forwarder and label composition, raw live-only cross-session delivery, persistence/projection exclusions, config key, TUI gate/state/config reload wiring, TUI receive/render/dedupe/no-double-render, and the crossing toast disposition entry (via the manifest writer). Update `architecture/tui.md`, `docs/tui.md`, `codegg.example.jsonc` and any affected architecture doc that states the notification or event contract. Add the focused unit/integration tests from §10.

Acceptance evidence: unit tests for the four-class mapping/filter (only the four classes, no attention for other events), gate on/off at render time, dedupe, origin label bounds, no double render for the origin session, content-free serialization, no persistence/projection mapping, live transport two-subscription delivery and no foreign replay; `cargo check` across the affected crates; `codegg validate --config codegg.example.jsonc`; the crossing toast site recorded in the manifest and both guards passing.

### Work package E — Live two-session proof

Intent: produce the only acceptance evidence unit tests cannot substitute.

Required changes: in an isolated `HOME` and `CODEGG_DAEMON_HOME`, launch the TUI with two sessions in different projects/sessions; drive one session to a real `QuestionPending` state (real provider path, or a loopback OpenAI-compatible endpoint configured through normal provider settings — no mock in production code); attach the second frontend to the other session and capture its frame showing the crossing toast with origin identity (project/session label and class) without session switching; then turn `notifications.cross_session` off (config reload or restart) and capture the frame showing the toast suppressed. Remove any development-only mock and state in the closure that the same real path produced the receipt. Preserve frames, driver logs and config under `/Users/davidbowman/projects/screenshots/workorder3/receipts/s008-cross-session/`.

Acceptance evidence: the receipt exists with before/after frames and a clear statement that the real daemon/client event path produced it; no mock code remains in the tree (search/verify); the gate-off frame shows no crossing toast.

## 8. Failure, cancellation, restart, contention semantics

- No receiver attached: the daemon publish path never blocks (broadcast send with no subscribers is a no-op) and retains only the bounded event-log ring; the attention event is not persisted.
- Gate off when an event arrives, or on later: off skips rendering at receive time; nothing is queued or replayed, so turning it on later does not replay old attention events.
- Originating session gone or not attached: an attached other session still renders the toast from the event's project/session label; no lookup against the origin connection is required.
- Origin session attached: the receiving render compares the event session id with the active session id and does not render the crossing copy; the origin's existing local path (dialog/error/status/toast) handles it once.
- Burst from one session: the toast surface replaces the live toast for the same message+callsite and records each occurrence in the bounded history, so concurrent events collapse to one live toast per class and origin label.
- Daemon restart: the forwarder subscribes before `recover_state`, so each interrupted active turn's recovery `TurnFailed` emits one `agent_failed` attention event; because recovery marks the turn terminal, subsequent restarts do not re-emit it. Recovery never re-emits completed turns.
- Broadcast lag: the forwarder skips missed envelopes rather than buffering; the next event still processes, and no unbounded memory accrues.
- Cancellation: stopping a turn yields `TurnCompleted` with an interrupt/cancel stop reason → `agent_stopped`; a failed turn yields `TurnFailed` → `agent_failed`; a cancelled/stopped subagent yields `SubagentFailed`/`SubagentCompleted` → `subagent_stopped`.

## 9. Compatibility and migration

- One additive `CoreEvent` variant and one additive config key (`notifications.cross_session`, default `true`). No storage migration. Old frontends that do not know the event ignore/skip the frame and no request/response shape changes; the manifest gains tombstones for removed toasts and one new crossing site entry; removed toasts keep their entries as zero-count tombstones. Rollback: removing the frontend render leaves daemon events harmless; setting the key false restores today's behaviour immediately.

## 10. Required tests

### Focused unit tests

- Toast: class/`disposition` guard rejection of live non-alert production entries; writer transition re-disposition and tombstone creation (count zero, messages required); response to `echo`/`result`/`repeated`/`duplicate`/`unclassified`; `--self-test` cases.
- Vocabulary: guard scan of production literals, allowlist/technical disposition acceptance, unrecorded literal failure, stale entry failure, test-module exclusion; `--self-test` cases.
- Notification: source-event → class mapping table (question, completed stop, failed stop, error stop reason, subagent completed/failed, non-attention events produce none); class serialization names; label bounds/sanitization; gate on/off; origin-session no-double-render; dedupe of a burst; old/missing config defaults to true.
- Protocol/core: `core_event_type`/`core_event_metadata`/`has_safe_origin`; classification and no projection mapping; `should_persist` refusal (no row written); `event_matches_raw_filter` admits attention to a foreign-session filter and a global-only filter while `event_matches_filter`/replay does not; two subscribers on one daemon both receive one attention event and only one is emitted per source event.

### Integration tests

- Daemon transport test: client 1 subscribed to session A, client 2 subscribed to session B; session B publishes a `QuestionPending` (or a `TurnFailed`); client 1's event stream contains exactly one attention notification with B's project/session label and the correct class, and client 2 receives it for its own-session path; reconnecting client 1 with `from_event_seq` gets no foreign attention replay.
- Config integration: load `notifications.cross_session = false` from config; TUI gate is false at startup and after config reload; `notifications.cross_session = true` or absent gives true.
- TUI render: the crossing toast renders the class phrase and origin label and leaves the session unchanged; the removed/trimmed toasts no longer render; the stop-arm and session-cleanup dialogs render their affordances; the composer prompt affordance names a pending shell ask.
- Prompt-affordance/removal site behavior: deleting the toast does not remove the log record or persistent-surface home.

### Restart and recovery tests

- Restart with an interrupted active turn emits one failure attention event during recovery; restart again after the turn is terminal emits none; no replayed old attention events reach a newly attached client.

### Contention and cancellation tests

- Burst of source events collapses to one live toast per class+origin; cancelled turn maps to `agent_stopped`; failed turn maps to `agent_failed`; a removed subscription (`filters.is_empty()`) receives nothing.

### Security and negative tests

- Serialized attention payload has only identity/class/label fields; label never contains injected newlines/control chars and is length-bounded; a source error message/question text/tool output never appears in the label.
- Foreign-session replay returns no attention events; projection seam skips the event; no SQLite row is written for the attention type.

### Migration and compatibility tests

- `codegg validate --config codegg.example.jsonc` passes with the new key; config without the notifications block still starts with the gate on; config with `cross_session: false` suppresses rendering; old-frontend decode/ignore behavior is covered by compile-time exhaustive match updates and a serde round-trip test.

## 11. Required verification commands

```bash
cargo fmt --all --check
cargo check -p codegg-tui -p codegg-core -p codegg-protocol -p codegg-config -p codegg-client -p codegg-cli
cargo test -p codegg-tui --lib -- toast
cargo test -p codegg-tui --lib -- notification
cargo test -p codegg-tui --lib -- project_vocabulary
cargo test -p codegg-config --lib -- notification
cargo test -p codegg-core --lib -- safe_publication
cargo test -p codegg-protocol --lib -- attention
cargo test -p codegg --lib -- attention
cargo test -p codegg --lib -- event_log
python3 scripts/check_toast_disposition.py --self-test
python3 scripts/check_toast_disposition.py
python3 scripts/check_project_vocabulary.py --self-test
python3 scripts/check_project_vocabulary.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
python3 scripts/check_doc_budget.py
codegg validate --config codegg.example.jsonc
scripts/verify.sh quick
```

`scripts/verify.sh full` is **not** run in this milestone, on the owner's instruction. If a guard change is made, run that guard's `--self-test` explicitly; if the comment or test-portfolio banks move, re-bank only through the sanctioned commands. Do not claim any command in the closure that was not actually run.

## 12. Documentation updates

- `architecture/tui.md` — notification-surface policy enforcement and cross-session notification contract (classes, label, gate, live-only delivery, receiving render rules) with a dated Source verification entry.
- `docs/tui.md` — user-facing notification surface, cross-session behaviour and `notifications.cross_session`.
- `codegg.example.jsonc` — documented `notifications.cross_session` key, validated with `codegg validate`.
- `.opencode/skills/toast/SKILL.md` — class-eligibility guard, transition/tombstone writer procedure, crossing site recording.
- `plans/closure/sessionless-ide-surface-corrective/002-status.md` — dated factual correction of the §4.1 residual claim (historical text preserved).
- Planning records: S003 plan status superseded; S008 row/table/registry/changelog; roadmap addendum status table and dated entries.

## 13. Acceptance criteria (externally observable)

1. Every live production toast disposition is `alert` (or a `removed` tombstone) and the guard rejects a live `echo`, `result`, `repeated`, `duplicate` or `unclassified` entry with a passing `--self-test`; the manifest was updated only through the sanctioned writer.
2. Every live alert whose copy carried a guidance, key, usage or next-step tail is reduced to its condition (except the two recorded value-enumeration sites), with the audit table recorded in the closure; the three prompt-affordance sites no longer toast and still show their state.
3. The attention event exists additively with exactly four classes; a daemon-owned forwarder publishes it from live source events with a bounded, content-free origin label; no other event class produces a crossing notification.
4. The `notifications.cross_session` config key defaults to true, is read at render time, and turning it off suppresses the crossing toast with no replay later.
5. A frontend attached to a different session renders the crossing toast with origin identity and does not switch session; a frontend attached to the originating session does not double-render; a burst collapses to one live toast.
6. The live two-session `tui-test` receipt exists on the real event path (including a gate-off suppression frame), with no mock left in production code and a closure statement naming the path.
7. Rendered TUI copy no longer calls the project "workspace"; all retained technical `workspace` literals are recorded in the vocabulary manifest with a reason; the vocabulary guard passes with a passing `--self-test`; the S002 closure §4.1 claim is factually corrected.
8. Registry/roadmap rows agree (S003 superseded, S004 receipt recorded, S008 status current) and no unrelated S001–S007 capability regressed.

## 14. Stop conditions

Report rather than improvise if: a class the audit needs has no disposition vocabulary; a removed toast's information has no persistent home; the crossing event would have to carry message/transcript content; the gate cannot be read at render time; the live two-session path cannot be driven in this environment without leaving a production mock; adding the protocol variant breaks a compatibility surface the repository treats as immutable; or the vocabulary guard cannot distinguish project copy from technical workspace terms without an unbounded exception list.

## 15. Closure evidence required

- `plans/closure/sessionless-ide-surface-corrective/008-status.md` with the 12-section closure template.
- The WP-C audit table (disposition → sites → disposition → persistent home), manifest before/after counts, guard/writer self-test outputs and plain guard outputs.
- The WP-B copy inventory (old → new values quoted), technical-terminology justification table, vocabulary manifest summary, guard self-test/plain outputs, and the dated S002 closure factual correction.
- WP-D test evidence (named tests and results), `codegg validate` output, and the crossing-toast disposition entry.
- WP-E receipt package path, frames (crossing toast with origin identity; gate-off suppression), and the statement that the same real path produced it with no mock remaining.
- Commands actually run with counts/results (including `scripts/verify.sh quick`, with any failures named), and the registry/roadmap update list.

## 16. Handoff notes

- WP-A is bookkeeping and can land first. WP-B and WP-C both edit TUI copy but in different sites: run them serially or give each a disjoint file list; both must respect the comment budget (keep new comments minimal; bank only through `scripts/check_comment_budget.py --bank`). WP-D touches protocol/core/config/daemon/TUI-app; sequence its TUI-app edit after or disjoint from WP-B/C edits to `app/mod.rs`. WP-E is last and is the only acceptance evidence unit tests cannot replace.
- The toast manifest writer is the only writer of `docs/toast-disposition.toml`; the vocabulary manifest follows the same review discipline. Never weaken a guard; wire new guard self-test/plain lines into both `scripts/verify.sh` `run_guards()` and `.github/workflows/ci.yml` exactly as the existing guards are wired.
- The path from `turn_runtime` to `event_log.publish` is the real live event source; the forwarder must not be replaced by a development-only event injector for receipt capture.

## 17. Findings, why earlier verification missed them, and regression evidence (corrective record)

### 17.1 Workorder 1 findings carried by this plan

| Finding | Severity | Unclosed requirement | Why original verification did not catch it | Regression evidence in this plan |
|---|---|---|---|---|
| F1 Toast corpus audit and class enforcement incomplete | High | S003 WP-C | S003's plan stayed `ready` while workorder 1 closed; the toast guard checks record presence/count/vocabulary only, so 22 live `echo`/`result`/`repeated` groups and §17.3 guidance tails passed; the writer cannot re-dispose or tombstone, so the audit had no sanctioned path | WP-C guard rejects live non-alert production dispositions + `--self-test` cases; writer transition/tombstone self-tests; zero live non-alert manifest counts in closure; render tests for the moved prompt affordances |
| F2 Cross-session attention notification unimplemented | High | S003 WP-D / ADR-0087 | ADR acceptance was treated as delivery; no test or guard asserted a four-class attention event, a config gate, a second subscribed frontend receiving a foreign-session attention event, or no double render; workorder 1 close checked policy/skill presence only | WP-D unit tests for class mapping/filter, gate on/off, dedupe, origin label, no double render, content-free payload, no persistence/replay; transport integration test with two subscriptions; WP-E live frame receipt |
| F3 No live two-session receipt | High | S003 WP-E | No receipt was taken after the policy landed; unit/guard evidence cannot substitute | WP-E two-session receipt in an isolated home with crossing frame and gate-off frame; mock-absence statement |
| F4 Residual rendered project-meaning "workspace" copy and false S002 closure residual claim | Medium | S002 WP-F acceptance criterion 5 and closure truthfulness | S002's inventory was not exhaustive and was pinned by targeted copy tests rather than a check over production literals; the closure recorded "no rendering surface calls the project 'workspace'" without automatic re-derivation; registry/roadmap rows were not reconciled as milestones closed | WP-B production-literal vocabulary manifest + guard + `--self-test` (unrecorded and stale fail); corrected old→new inventory; S002 closure dated factual correction; registry/roadmap reconciliation |
| F5 Two comments say "no active session" | Minor | S001/WP-F leftover | Comments were not part of the refusal-string guard's sink scan | Patched directly in workorder 3 Goal 1 (comment text only); no production behavior change |

### 17.2 Direct minor patches applied in workorder 3 Goal 1

- `crates/codegg-tui/src/app/commands.rs:571` and `crates/codegg-tui/src/app/mod.rs:12735`: comment wording no longer says "no active session".
- `plans/registry.md`: reconciled Sessionless rows (S003 superseded by S008; S004 receipt recorded; active roadmap row current) as part of registering S008.

### 17.3 Workorder 2 audit dispositions

No corrective production plan is required from the workorder 2 audit: the tool-call foreign-key warnings in the WP B attempt-4 log are fixed by M016 (`65c9cddef`; iterations 3/4/5 logs contain zero FK warnings and M016 is closed); the WP A/WP D head qualification is recorded in `009-status.md` and the registry row (`4155db565`); Eggpass ChatGPT/x.ai interactive OAuth, live `continue` of a provider-failed child, the documented `Ctrl+p` legacy-terminal deviation and the >300 s first-event worst case remain documented limitations in `009-status.md` §10 / M004 closure; Plan 009 is closed under the documented 5-iteration stop; the WP D `verdict.txt` display-field mismatch is external receipt parsing, not a product defect. Minor stale-documentation items were fixed by the same closure commit (plan 009 status, registry row wording).

## 18. WP-C and WP-B worklists measured at baseline (2026-12-17)

### 18.1 Live non-alert production groups (22 groups) and verdicts

| Site | Current disposition | Verdict for WP-C |
|---|---|---|
| `app/mod.rs::cancel` ("Shell question cancelled") | echo | Tombstone: echoes the user's cancel; the dialog closing shows it. |
| `app/modal.rs::show_short_or_info` (`&joined`) | result | Inspect call sites; retire to tombstone if it only relays a result the short-info box already carries; otherwise `alert` only if it announces a missable event. |
| `commands/chat.rs::show_chat` ("No active project — open a project tab first") | repeated (2) | Tombstone: guidance; the chat surface names its own state or the refusal is logged. |
| `commands/control.rs::report_control_unavailable` | repeated | `alert`: real refusal, keep copy naming the data state. |
| `commands/lsp.rs::show_lsp_unavailable` | repeated | `alert`: capability absence reaches the reader once. |
| `commands/memory.rs::start_memory_forget` ("Usage: ...") | repeated | Tombstone: usage text belongs in the command surface, not a notification. |
| `commands/memory.rs::start_memory_remember` ("Usage: ...") | repeated | Tombstone: same. |
| `commands/memory.rs::start_memory_search` ("Usage: ...") | repeated | Tombstone: same. |
| `commands/observe.rs::report_observation_denied` | repeated | `alert`: authorization refusal. |
| `commands/panels.rs::report_hotkey_save_failure` | repeated | `alert`: write failed. |
| `commands/panels.rs::report_layout_save_failure` | repeated | `alert`: write failed. |
| `commands/queue.rs::report_queue_unavailable` | repeated | `alert`: real failure with cause. |
| `commands/research.rs::report_section_failure` | repeated | `alert`: real failure. |
| `commands/sessions.rs::start_empty_cleanup` ("Press C again ...") | result | Tombstone: prompt-affordance move — Sessions dialog already renders `delete {count} empty session(s)? C again confirms`; pin with a render test. |
| `commands/shell.rs::handle_shell_list` | result | `alert`: real failure. |
| `commands/turn_control.rs::toggle_stop_or_resume` ("press {key} again ...") | result | Tombstone: prompt-affordance move — `llm_buffer_key_hints` already renders the armed hint; pin with a render test. |
| `app/mod.rs::run_composer_claim` ("Undid/Redid...", "Nothing to undo/redo") | result (2 groups/calls) | Tombstone: echoes a keystroke the buffer already shows. |
| `commands/agent_editor.rs::apply_agent_selection` | result | Tombstone: echo; the row shows the new state. |
| `commands/agent_editor.rs::disable_or_delete_agent` | result | Tombstone: echo plus key reminder; the row shows the state. |
| `commands/agent_editor.rs::re_enable_agent` | result | Tombstone: echo. |
| `commands/agent_editor.rs::move_agent_file` | result | Tombstone: echo; the row shows the scope. |
| `commands/panels.rs::dock_open_box` | result | Tombstone: echo; panel geometry shows the state. |

Writers must convert these through reviewed transition decisions; no hand edit of `docs/toast-disposition.toml`.

### 18.2 Live alert guidance-tail worklist (measured in S003 §17.3, still live)

- `app/mod.rs::open_subagent_tab`: drop "— close a tab with Shift+X to open another".
- `commands/project_session.rs::invalidate_pending_session_submit` (two literals): drop "; review the prompt and press Enter to retry".
- `commands/agent_editor.rs::apply_agent_selection`: drop "— press `e` to write an override".
- `commands/editor.rs::open_document_as_tab`: drop "- close a tab with Shift+X".
- `commands/interactive_terminal.rs::focus_terminal_panel`: drop "— press i for a new shell".
- `commands/shell.rs::begin_shell_ask`: remove the toast itself; move the prompt state to the composer affordance.
- `commands/work_orders.rs::apply_trigger_created` (two literals): drop "; press t in the Task view to retry" and "press T to rotate".
- `commands/turn_control.rs::stop`: keep the condition, drop "Try again in a moment.".
- Keep as value enumeration: `commands/shell.rs::handle_shell_expand` ("Use stdout, stderr, or combined") and `commands/subagent_steer.rs::dispatch_addressee_command` ("Use the task id so the address is exact").
- Also review the extra guidance-shaped alert candidates recorded by the audit: `commands/agent_editor.rs` override hints ("press `e` to write an override", "override it with `e` instead", "edit the config to re-enable it"), `commands/interactive_terminal.rs` `/terminal-*` "use" hints, `commands/subagent_steer.rs::arm_addressee_from_focused_tab`, `commands/project_picker.rs::open_or_focus_project`, `commands/turn_control.rs::apply_retry_result` ("run /retry again..."), `commands/policy.rs` ("see /policy"), `commands/team.rs` ("reconcile with /team token..."), `commands/editor.rs` ("Select a project tab first", "Restore the workspace before opening..."), and observer-mode "Use /stop-observing to resume" warnings. Every live alert is reviewed; the closure lists every site changed or kept-and-why.

### 18.3 Workspace-literal inventory source

The WP-B guard's `--report` is the authoritative inventory at handoff. The audit's measured candidates are the project-meaning sites named in §3 (including `app/prompt_turn.rs`, `app/project_session.rs`, `app/state/execution_context.rs`, `app/mod.rs`, `commands/agents.rs`, `commands/agent_editor.rs`, `commands/file_tree.rs`, `commands/project_init.rs`, `commands/editor.rs`, `command.rs`, `runtime/command_dispatch.rs`, `components/editor.rs`, `components/dialogs/session.rs`, `components/dialogs/task_schedule.rs`, `state/work_orders.rs`, `editor.rs`, `file_tree.rs`, `workspace_dashboard.rs`, `workspace_view.rs`). Technical literals that legitimately keep the domain term (persisted ids, `workspace-write`, `/test workspace`, workspace root/binding where the checkout is meant, test fixtures) are recorded as `technical` with a reason rather than rewritten.
