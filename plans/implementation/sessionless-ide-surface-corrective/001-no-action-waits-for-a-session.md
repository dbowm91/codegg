# Sessionless IDE Surface Milestone 001 — No action waits for a session

Status: corrective pass required — closure record `plans/closure/sessionless-ide-surface-corrective/001-status.md` (receipt `s001-sessionless-actions-20261211T1745`); F1 (ADR-0085 §4 rule 4) is closed by S005; F2 and the seven residual refusal literals are scheduled as milestone 006 (`006-session-refusals-name-data.md`)
Repository baseline: `f930830ae` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md`, `plans/001-terminology-and-domain-model.md`
Applicable ADRs: `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md`
Primary class: capability + invariant

## 1. Objective (one bounded outcome)

No user-facing action in the TUI is refused, silently dropped, or rendered as unavailable because no
session is bound. A read that only needed a session by accident reads without one; a write that needs
session identity binds a session on demand and proceeds. The string "no active session" exists in no
production source, and a guard keeps it that way.

## 2. Why this milestone is ready

- ADR-0085 accepted the mechanism: reads sessionless, writes bound on demand, one seam.
- The sessionless read path already exists: `App::refresh_models` sends the unit
  `CoreRequest::ModelsRefresh`, whose daemon handler builds the provider registry from configuration.
- The project-scoped precedence exists: the closed `sessionless-workspace-authority-corrective` line
  established that panels resolve from the active project, and `scope_for` already permits a
  `session_id: None` scope for command execution.
- Session creation is daemon-owned and reachable without new protocol: the session-create request
  already exists and is used by `/new`.

## 3. Current implementation evidence

- `crates/codegg-tui/src/app/modal.rs` — `App::ensure_model_capabilities`: with a session it marks the
  catalog loading, queues `TuiCommand::SessionSelectionLoad`, and calls `refresh_models`; without one
  it calls `set_capabilities_without_session`, queues `ModelDialogConnectionsLoad`, and returns.
- `crates/codegg-tui/src/components/dialogs/model.rs` — `CapabilityCatalogState::NoSession` and the
  `ladder_spans` copy "reasoning capabilities unavailable: no active session".
- `crates/codegg-tui/src/app/mod.rs` — `dispatch_turn_submit_request` refuses with "No session is
  bound to this view; the prompt was not submitted"; connection selection refuses with "No active
  session. Open or create one before selecting a connection."
- `crates/codegg-tui/src/commands/prompt.rs` — **prompt submission already binds a session on demand**
  for the local TUI: `start_session_create_for_prompt` sends `CoreRequest::SessionCreate` for the
  captured workspace and `apply_session_create_for_prompt` applies one route-validated completion and
  submits the captured prompt exactly once. `app/prompt_turn.rs` decides
  `needs_session_create = !is_ws_attach_transport() && (session.is_none() || (workspace_active &&
  !session_matches_selection))`. The refusal above is therefore reachable only when that continuation
  was not armed — the WebSocket attach transport, a missing project tab, or a failed create — and it
  reports the wrong reason for all three.
- `crates/codegg-tui/src/commands/queue.rs` — "/queue" refuses with "No active session. Open one to
  use /queue." (`dispatch_queue_command` and one test-facing site).
- `crates/codegg-tui/src/commands/control.rs` — "No active session — open a session tab first".
- `crates/codegg-tui/src/commands/panels.rs` — the Goal and Control panel arms return
  `PanelFill::Cannot("no active session")`.
- `crates/codegg-tui/src/commands/sessions.rs` — three sites: "No active session to share",
  "No active session" for unshare and export.
- `crates/codegg-tui/src/commands/tasks.rs` — "Listing tasks requires an active session",
  "Scheduling a task requires an active session", "Spawning a subagent requires an active session".
- `crates/codegg-tui/src/commands/turn_control.rs` — "Cannot stop the agent: no session is bound".
- `crates/codegg-tui/src/commands/memory.rs` — "No session is attached, so there is nothing to
  consolidate".
- `crates/codegg-tui/src/commands/compaction.rs` — a silent no-op without a session.
- `crates/codegg-tui/src/commands/shell.rs` — two promotion refusals that describe private output
  until a session is selected.
- `crates/codegg-tui/src/commands/change_review.rs` — `ApplyRefusal::SessionUnavailable` with
  "applying this change requires an active session"; its rendered severity is UNCONFIRMED and must be
  established in WP-E.
- `crates/codegg-tui/tests/tui_render/tui_presentation_regressions.inc` and
  `crates/codegg-tui/tests/tui_render/narrow_terminal_surfaces.inc` assert two of the strings above.

## 4. Invariants that must not regress

- The daemon's `NeedsSession` answers stay: the frontend must always supply an identity, never send a
  session-scoped form without one.
- A session created on demand is daemon-minted; the frontend never fabricates an id.
- Session listing stays meaningful: a bound session with no content is not listed (ADR-0085 §4.4).
- No action becomes a silent no-op. Where a refusal is replaced, the user either sees the action
  happen or sees the true reason it cannot.
- Turning-off behaviour: an existing bound session must behave exactly as today.

## 5. Scope

In: the TUI action layer, the model picker's capability read, panel fills, and the production strings
listed in §3. A new static guard.

Out: any daemon request shape; the permission and approval system; session storage; the desktop
frontend's display copy (named as a follow-up in §12, not done here); making queue/stop/share effects
session-independent.

## 6. Required production changes

**Core / protocol / runtime:** none. This milestone changes which path the frontend takes, not what
the daemon accepts.

**Frontend (TUI):**

1. `App::ensure_model_capabilities` — the no-session branch calls the same `refresh_models` path and
   marks the catalog `Loading`; the `NoSession` variant and its copy are deleted.
2. A single binding seam on `App` — `ensure_action_session` — returning `Ok(session_id)` or a typed
   refusal whose variants never name a session (for example `AgentTrustDenied`, `ProjectUnavailable`,
   `CoreUnavailable`). The seam reuses an already-bound session, otherwise requests a session for the
   active project through the existing session-create request, and is idempotent under concurrent
   calls from the same project.
3. Prompt submission, connection and model selection, `/stop`, `/queue`, `/share`, `/unshare`,
   `/export`, `/memory consolidate`, `/compact`, the Goal panel and the Control panel call the seam
   and then execute their existing request unchanged.
4. Task listing prefers the project Task view and uses the seam only when a legacy session-scoped
   list is genuinely required; scheduling and subagent spawn call the seam.
5. Shell-output promotion keeps its privacy rule but states it as a data condition ("select a session
   to include this output") only where a session genuinely must be chosen; where one can be bound, it
   binds.
6. Change-review apply calls the seam and, on refusal, renders the typed reason.

**Documentation:** remove the session requirement from `architecture/tui.md` wherever it describes a
panel or action as session-gated; state the seam in the same document.

## 7. Ordered work packages

**WP-A — capability read is sessionless.** Delete `CapabilityCatalogState::NoSession`; route the
no-session branch through `refresh_models`; keep `Loading`, `Failed`, `Loaded`, `Unrequested`, and
the per-model "not published" copy. Acceptance: a unit test asserts that with no session the dialog
requests the catalog and never enters a session state; the render test for the model dialog shows a
capability label other than a session one.

**WP-B — the binding seam.** Implement `ensure_action_session` with an explicit idempotency guard and
a typed refusal enum. Acceptance: unit tests for reuse, single creation under two immediate calls,
and each refusal variant.

**WP-C — prompt submission.** Keep the existing on-demand continuation and correct its residual
refusal. This work package is **smaller than originally planned**: the local path already creates the
session and submits once, so the change is to make `dispatch_turn_submit_request`'s no-session branch
unreachable in the ordinary case and, where it is still reachable, report the true cause — the
transport does not support session creation, the project tab is missing, or the create failed with
the daemon's message. Acceptance: a unit test that the local no-session submit creates and submits
exactly once; a unit test that the refusal string after a failed create carries the daemon's reason;
no test asserts a session-named sentence.

**WP-D — selection.** Model and reasoning selection works with no session and persists as the
project default (ADR-0085 §4.5); with a session it remains a session selection. Acceptance: unit
tests for both branches and for the persisted default being read by a newly created session.

**WP-E — the remaining refusals.** For each site in §3 not covered above: bind through the seam, or
replace the copy with a data-state sentence. Establish and record the rendered severity of
`ApplyRefusal::SessionUnavailable` first, because the wrong surface there would hide a real refusal.
Acceptance: one test per site asserting the action either happens or reports a non-session reason.

**WP-F — string eradication and guard.** No production source contains a session-named refusal. Add
`scripts/check_no_session_named_refusals.py` with `--self-test` that injects a violation and proves
rejection, wire it into `scripts/verify.sh` `run_guards()`, and update the two render tests that pin
the removed strings. Acceptance: `--self-test` passes, the guard passes on the tree, and a
deliberate injection fails.

## 8. Failure, cancellation, restart, contention semantics

- Session creation fails (daemon unreachable): the action reports the *core* condition, not a session
  one, and does not queue a retry storm.
- Two actions bind at once: exactly one session is created; both actions address it.
- The bound session is archived or deleted between binding and use: the action reports that the
  session ended, which is a data condition, and does not create a replacement silently.
- A turn is already running when a second submission binds: the existing turn-admission rules apply
  unchanged.

## 9. Compatibility and migration

No storage or protocol migration. Sessions created by the seam are ordinary sessions. The project
default model is a new optional value; when absent, behaviour is as today.

## 10. Required tests

- Unit: capability request with no session; seam reuse/creation/refusals; prompt submission; selection
  with and without a session; one test per converted refusal site.
- Render: the model dialog's capability labels; the panel fills for Goal and Control; the two existing
  render assertions updated to the new copy.
- Guard: `check_no_session_named_refusals.py --self-test` and a clean tree run.
- Integration: the existing `tui_render` family stays green.

## 11. Required verification commands

```bash
cargo fmt
cargo check -p codegg-tui -p codegg-cli
cargo test -p codegg-tui --lib -- ensure_model_capabilities
cargo test -p codegg-tui --lib -- ensure_action_session
cargo test -p codegg-tui --lib -- model_dialog
cargo test -p codegg-tui --test tui_render -- tui_presentation_regressions
cargo test -p codegg-tui --test tui_render -- narrow_terminal_surfaces
python3 scripts/check_no_session_named_refusals.py --self-test
python3 scripts/check_no_session_named_refusals.py
python3 scripts/check_toast_disposition.py
```

`scripts/verify.sh full` is **not** run in this milestone, on the owner's instruction.

## 12. Documentation updates

- `architecture/tui.md`: the seam, and the removal of session-gated panels/actions.
- `docs/tui.md`: user-facing statement that everything works before a session exists.
- Follow-up recorded, not done: the desktop frontend's "No session attached" display copy.

## 13. Acceptance criteria (externally observable)

1. On a fresh install in a fresh directory, `/models` lists models with reasoning rows and no session
   sentence anywhere in the box.
2. Typing a prompt starts a turn; no refusal is shown.
3. `/queue`, `/stop`, `/share`, `/control` and the Goal panel either act or report a non-session
   reason.
4. No production source contains "no active session", proved by the guard.
5. A live `tui-test` receipt shows 1–3 in an isolated home.

## 14. Stop conditions

Report rather than improvise if: a converted site's daemon form genuinely cannot accept an identity
the seam can supply; the seam would have to mint an id or bypass the daemon; the guard cannot be
written without scanning Rust with a regex (it must use `scripts/rust_test_scan.py`-style awareness or
a token-aware scan); a converted action would become a silent no-op; or a change would weaken a
daemon-side refusal.

## 15. Closure evidence required

Per-site table of the §3 inventory with the disposition (seam / data-state copy / removed), the
guard's self-test output, the updated render assertions, the live receipt path, and a statement of
anything not converted with its reason.

## 16. Handoff notes

Work packages A and B are independent and can proceed in parallel; C–E depend on B; F depends on A–E.
The inventory in §3 is the checklist — do not consider the milestone complete while any row is
undispositioned.

## 17. WP-E disposition table (measured 2026-12-10)

Every §3 row the conversion touched, with what it said, what it does now, and where the action lands.
`seam` means the action is queued behind one coalesced `SessionCreate` and runs when the session binds,
in the order the user asked for it. The guard (`scripts/check_no_session_named_refusals.py`) reports
zero production sites and passes its own `--self-test`.

| Site | Said | Now |
|---|---|---|
| `change_review.rs::accept` | "applying this change requires an active session" | `seam` — defers with the preview generation; a review replaced meanwhile is not applied |
| `compaction.rs::handle_compact_session` | nothing at all (a bare `return`) | `seam` — `/compact` before a session now opens one and compacts |
| `control.rs::dispatch_control_command` | "No active session — open a session tab first" | `seam` — carries the command's own arguments |
| `memory.rs::start_memory_consolidate` | "No session is attached, so there is nothing to consolidate." | `seam` |
| `queue.rs::open_queue_box` | "No active session. Open one to use /queue." | `seam` |
| `tasks.rs::start_list_tasks` | "Listing tasks requires an active session." | project-scoped Task view when a project is in scope, else `seam` |
| `tasks.rs::start_task_schedule` | "Scheduling a task requires an active session." | `seam` — carries interval and message |
| `tasks.rs::handle_spawn_subagent` | "Spawning a subagent requires an active session." | `seam` — carries agent name and prompt |
| `turn_control.rs::stop` | "Cannot stop the agent: no session is bound" | `seam`; the idle case stays a silent no-op, as the recorded effect says it must |
| `shell.rs::submit_shell_ask` | "Select a session before asking about shell output" | `seam` — carries run id and question; the daemon check moved after it |
| `app/mod.rs::submit_prompt` | "No session is bound to this view; the prompt was not submitted" | prompt submission creates the session (WP-C) and carries the text |
| `app/prompt_turn.rs` | "No session bound to the daemon connection; prompt was not submitted" | the same path reports the project route it could not resolve |
| `sessions.rs::dispatch_share` | "No active session to share" | data state: names the session list, because the object shared must already hold content |
| `sessions.rs::dispatch_unshare` | "No active session" | data state, as above |
| `sessions.rs::dispatch_export` | "No active session" | data state, as above |
| `shell.rs::handle_shell_event` (auto-promotion) | "Shell output remains private because no session is bound…" | privacy fact, no missing-session sentence |
| `shell.rs::handle_shell_include` | "Select a session before promoting shell output…" | the same fact, stated as a choice the user has not made yet |
| `shell.rs::submit_shell_ask_standalone` | "Select a session before asking…" | the same, and the draft stays in the composer |

Two findings worth recording rather than burying in the diff:

1. `ApplyRefusal::SessionUnavailable` is not a toast. It is the change-review box's own refusal line,
   rendered inside the review beside the diff, and its severity is the review's verdict state. The
   toast policy therefore does not govern it; the session-named class does, which is why its message
   changed while the other three `ApplyRefusal` messages stayed.
2. `share`, `unshare` and `export` were deliberately **not** converted to the seam. Creating a session
   on demand and then sharing it would share an empty conversation, which is a worse answer than
   saying which list to pick from. The distinction is stable: `control`, `/queue`, `/stop`, `/compact`
   and task scheduling act on a project's own state, while these three act on a conversation's
   content, and content is what a new session does not have.

`ApplyRefusal::WorkspaceUnavailable` still says "requires an active workspace"; it is rendered copy and
belongs to S002 WP-F, not to this milestone's conversion.

## 18. The LSP gate (measured 2026-12-11)

§3 missed one class, and the guard cannot see it: LSP reads and completion are `ViaSession`, so
hover, definition, references, symbols, semantic tokens and completion all refuse before a session.

| Site | Says, before any session |
|---|---|
| `commands/editor.rs:1444` (`start_editor_lsp_read`) | "LSP is unavailable: select a session-bound workspace document first" |
| `commands/editor.rs:2119` (`start_editor_completion`) | "Completion needs a session-bound workspace document — open a file first" |
| `commands/editor.rs:981` (`current_lsp_scope`) | nothing: `context.session_id?` returns `None`, so every read above is gated |

Neither literal matches the guard's seven fragments, which is why `check_no_session_named_refusals.py`
reports zero sites while these actions cannot run. The class is the same one Goal 1 names: an action
that is impossible before a session.

The shape is settled by **ADR-0088**: an LSP read is a project fact, so the DTO carries `project_id`
and `workspace_id`, authorization resolves the direct project, and the daemon resolves the exact
workspace root. The session locator is retained for turn-scoped callers (the model-facing `lsp` tool)
and is an empty string when absent. Reads stay warm-only; a server already warms with no session
because `DocumentOpen` publishes `didOpen` through the daemon-owned managed publication.

### Work packages

**WP-G — protocol and authority.** `LspReadRequestDto` and `LspCompletionRequestDto` gain optional
`project_id` and `workspace_id`; `session_id` becomes `#[serde(default)]`; `validate()` accepts
exactly one locator. `resolve_authorization_project` reads the direct locator, and
`session_id_for_request` returns `None` for an empty id instead of `Some("")`. Acceptance: a
team-principal test denies for the missing grant rather than for a missing scope, and the
`LspReadGet` `ViaSession` comment is replaced by the direct-project rule it now states.

**WP-H — daemon root and warm reads.** One resolution order — exact `workspace_id`, else the
project's bound root, else the session row — shared by the read and the completion paths. Acceptance:
a read with a workspace locator and no session answers from the warm client; a project locator alone
names the catalogue fallback it used.

**WP-I — editor scope and copy.** `EditorLspScope` keeps an optional session and still requires the
attached document, project and workspace; `current_lsp_scope` stops returning `None` for a missing
session; both warnings are rewritten without a session precondition. Acceptance: a unit test builds a
scope with no session, and `check_no_session_named_refusals.py` gains the `session-bound` fragment
with its self-test — plus the sibling shape `session has no bound`, because the editor's document
open carried it while the scope it needed came from the active tab.

**WP-J — live receipt.** One launch in a never-seen directory: open a file, ask for hover and for
completion, and capture the frame. Acceptance: no frame says `session-bound`, and the status row
reports the server's state — a warm result, or the typed not-ready answer — rather than a refusal
for want of a session.

### What WP-J measured, and the two defects it closed

The receipt answered, and it also showed why the answer was blank before. The server does warm with no
session — the key is `{workspace root}:rust-analyzer` — but two defects stood between the warm
client and its answer, and neither reported itself as an error:

- **The root fallback returned the file.** `find_project_root` walked up from the file, so a
  marker-free tree handed back the file and not its directory; `{file}:rust-analyzer` is a key no
  read resolves. It now starts the walk at the file's directory, and it returns `None` for a path
  that does not exist, so `/nonexistent.rs` no longer resolves to `/` and spawns a server there.
  Two `evidence_adapter` tests were failing on exactly that (`diagnostics_with_no_clients_returns_error`,
  `adapter_records_provenance_after_diagnostics_failure`) and are green with the guard;
  `test_find_project_root_never_returns_the_file` pins the other half.
- **A configured command was spawned unqualified.** The launcher clears the child's environment, so a
  bare `rust-analyzer` in a user config was not found on the daemon's PATH; the failure surfaced as
  "server not found" with nothing naming the command. `resolve_configured_command` now resolves a
  name on PATH before the spawn and refuses an unresolvable one with the command and the fix named.
  Three `configured_command_tests` cover a path as written, a name resolved through PATH, and the
  refusal's message.

**WP-K — the publication keys on the root it was resolved from.** The publication and the read must
agree on one root, and only the workspace row can provide it. `ManagedPublisher::publish`,
`schedule_managed_change_publication` and the save path now pass
`workspace.canonical_root` to root-explicit service entry points
(`get_or_create_client_at_root`, `set_managed_document_at_root`,
`set_managed_document_interactive_at_root`, `schedule_managed_document_change(root, …)`); the
path-only forms stay for callers that hold a file and no workspace. A failed publication is logged —
`warn!` for launch and protocol failures, `debug!` when no server claims the document — so a warm
client that never published is no longer silent. Acceptance: a `Cargo.toml` above a nested project
root must not own the client (`an_interactive_publication_keys_on_the_root_it_is_given`), and the
live receipt shows the situational row reading `synced` / `[project]` with no session while the
result panel shows rust-analyzer's own `let value: i32` (`lsp-project6-20261211T093922`).

**WP-L — the command family is project-scoped.** The `/lsp` commands were the last LSP
surface that needed a session: `("lsp","status"|"servers"|"capabilities"|"errors")`, `restart`/`stop`,
`cache status`/`cache clear` and the eight workflow forms each answered `CommandEffect::NeedsSession`
with no session bound, though the command context already carried `project_id` and `workspace_id`.
The three DTOs gained the read's optional locators, `resolve_authorization_project` resolves their
direct project, and the daemon resolves their root through `lsp_read_root`, so a command and a read
cannot disagree about which clients exist. The 21 `crates/codegg-tui/tests/lsp_test_support`
tests still need `lsp-real-server-tests` to run, and three `LspReadRequestDto` literals there had
never compiled — fixed here so the family builds again.

### What this milestone does not change

Preview apply stays ADR-0008's `via_session` + `file.modify` write, and its frontend path already
uses the S001 seam. Diagnostics stay project-authorized and unchanged. A constrained Linux turn
keeps its session and its M004 scope; a project locator never routes a turn around it.
