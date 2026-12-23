# Sessionless IDE Surface Milestone 003 — Toast policy and cross-session delivery

Status: superseded by `plans/implementation/sessionless-ide-surface-corrective/008-audit-corrective-toast-corpus-cross-session-and-project-vocabulary.md` (2026-12-17) — WP-A policy/skill and WP-B startup surfaces landed; WP-C, WP-D and WP-E are carried by S008. This document is left otherwise unchanged; it is history, not an amendment target.
Repository baseline: `f930830ae` on `feat/auto-20261128-eff72923`; the §17 worklist is re-measured at `58a98df44` in §17.5

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md`, `plans/001-terminology-and-domain-model.md`
Applicable ADRs: `plans/adrs/ADR-0087-cross-session-notifications-are-attention-scoped.md`
Primary class: capability + invariant

## 1. Objective (one bounded outcome)

The toast surface has a codified, agent-visible policy; its corpus is compliant with that policy; and
attention-worthy notifications from other sessions and projects reach the user by default, on the real
event path, without leaking content.

## 2. Why this milestone is ready

- The surface and its lifecycle exist: `ToastManager` (`crates/codegg-tui/src/components/toast.rs`),
  four levels, at most ten live, three painted, a 50-record history.
- A disposition contract exists: `docs/toast-disposition.toml` (626 entries; 314 live groups covering
  521 calls) and `scripts/check_toast_disposition.py`, which fails on an unrecorded site and on a stale
  entry and has a `--self-test`.
- A four-rule policy exists in `architecture/tui.md` § *The notification surface*.
- The event substrate exists: `GlobalEventBus`/`AppEvent`, `CoreEvent`, `EventLog::publish`,
  `CoreDaemon::publish_idle_completion_hint`, and a config precedent in `HumanShellConfig.enabled`.
- ADR-0087 fixed the class and the default.

## 3. Current implementation evidence

- `crates/codegg-tui/src/app/mod.rs` — `App::refresh_models` warns "Core client or command channel not
  available for refresh" when `core_client` or `tui_cmd_tx` is absent. Reproduced at `f930830ae` on
  every launch in an isolated home, including a second launch, so it is an ordering artifact rather
  than a real failure.
- `crates/codegg-tui/src/commands/manifest_restore.rs` — `record_launch_override` warns "restored tabs
  did not include the directory you launched in (...); kept the launch workspace instead" after
  `app/state/restore.rs` has already preserved the launch tab.
- `crates/codegg-tui/src/commands/policy.rs` — `apply_policy_snapshot` emits a formatted
  "Restored runtime policy: approval=... sandbox=..." summary, which is a log record.
- Live dispositions: 289 `alert`, 11 `result`, 13 `repeated`, 1 `echo`. The last three classes are
  exactly what the owner's criteria forbid.
- Socket delivery filters events by connection and session; the TUI suppresses the job-completion toast
  for a foreign session; `ProjectionEvent` has question state but no notification variant.

## 4. Invariants that must not regress

- Every toast site remains recorded; the manifest may only shrink, and a removal is a tombstone whose
  message records what went and which surface carries the information now.
- No removal leaves the user without the information: it moves to a log record or the notification
  history.
- The toast surface stays the only toast surface.
- A crossing notification carries identity and class only — no transcript, no project content, no
  credentials.
- The gate is read at render time; off means no crossing delivery.

## 5. Scope

In: policy text, a loadable skill that points at it, the disposition vocabulary if a class is missing,
the corpus audit, the three named startup surfaces, one notification event, one config key, and the
receiving path.

Out: audio, desktop, push delivery; the desktop frontend's inline alert surfaces; any change to the
toast geometry or painter.

## 6. Required production changes

**Policy (authoritative).** `architecture/tui.md` § *The notification surface* gains the owner's
criteria as rules 5–9 beside the existing four: a toast is not a log line; it never echoes an action
the user just performed; it never carries usage or key-mapping hints; it never reminds the user how to
do another action; it never guides the user to use the software. The class list states what toasts are
for — errors, warnings, agent and subagent stops, an agent question, and comparable things a user
should know about.

**Agent-visible codification.** A skill at `.opencode/skills/toast/SKILL.md` that links the
architecture section and the manifest, states the checklist, and states the procedure for adding a
toast (add the site, add the disposition, prove the class, or convert to a log record). It must pass
`python3 scripts/check_first_party_skills.py`, which means an `AGENTS.md` skills-index row.

**Corpus audit.** Disposition every `echo`, `result` and `repeated` site: convert to a log record,
fold into a persistent surface, or delete, each as a tombstone. Review the `alert` class for the new
criteria — specifically any site whose copy is second-person guidance or a key reminder.

**The three startup surfaces.** `refresh_models` must not run before its prerequisites exist, so the
warning never fires (defer the refresh, do not suppress the toast). `record_launch_override` becomes a
log record because the launch tab is already preserved. `apply_policy_snapshot` becomes a log record.

**Cross-session delivery.** A daemon-published attention notification carrying session id, project id,
class and a bounded label; four classes only (`agent_question`, `agent_stopped`, `agent_failed`,
`subagent_stopped`); a boolean config key under notifications, default `true`; a receiving path that
renders the crossing toast with origin identity and does not double-render for the originating
session.

## 7. Ordered work packages

**WP-A — policy and skill.** Rewrite the architecture section; add the skill and its index row.
Acceptance: `check_first_party_skills.py` passes; the section names all nine rules.

**WP-B — startup surfaces.** Defer the refresh; demote the two log-shaped toasts. Acceptance: a
startup in an isolated home shows no WARNING on a clean launch; the two records appear in the daemon
log or the TUI log file instead.

**WP-C — corpus audit.** Disposition every non-alert-class site and review the alert class. Acceptance:
the manifest's live `echo` and `result` counts are zero with tombstones recording each removal;
`check_toast_disposition.py` passes including `--self-test`.

**WP-D — notification event and gate.** The event, the class filter, the config key, and the receiving
render. Acceptance: unit tests for the class filter, the gate, dedupe, and the origin label.

**WP-E — live proof.** Two sessions in an isolated home; one asks a question; the other's frame shows
the crossing toast with origin identity. The mock used during development is removed and the receipt
is taken on the real path. Acceptance: the receipt and a statement that the same path produced it.

## 8. Failure, cancellation, restart, contention semantics

- No receiver attached: the publisher does not block and retains nothing unbounded.
- The gate is off at publish time but on at render time: nothing crosses; the event is not replayed.
- The originating session is gone: the crossing toast still renders with its identity.
- A burst of events from one session collapses to one live toast per class and callsite, as the
  surface already does.

## 9. Compatibility and migration

One additive config key with a default of `true`. Frontends that predate the event ignore it. No
storage migration. Removed toasts keep their manifest entries as tombstones.

## 10. Required tests

- Unit: class filter; gate on/off; dedupe; origin label; startup ordering (no refresh before
  prerequisites).
- Render: the crossing toast; the absence of the three removed startup toasts.
- Guard: `check_toast_disposition.py` and `--self-test`; `check_first_party_skills.py`.
- Live: the two-session receipt.

## 11. Required verification commands

```bash
cargo fmt
cargo check -p codegg-tui -p codegg-core -p codegg-cli
cargo test -p codegg-tui --lib -- toast
cargo test -p codegg-tui --lib -- notification
cargo test -p codegg-core --lib -- notification
python3 scripts/check_toast_disposition.py --self-test
python3 scripts/check_toast_disposition.py
python3 scripts/check_first_party_skills.py
```

`scripts/verify.sh full` is **not** run in this milestone, on the owner's instruction.

## 12. Documentation updates

`architecture/tui.md` (policy), `docs/tui.md` (the notification surface and the gate),
`codegg.example.jsonc` (the new key, validated with `codegg validate`).

## 13. Acceptance criteria (externally observable)

1. The policy states all nine rules in one authoritative place, and a skill points at it.
2. The live manifest has no `echo` or `result` sites.
3. A clean launch shows no startup WARNING toast.
4. A session in one project shows another session's question as a toast carrying origin identity.
5. Turning the gate off suppresses it.
6. The live receipt exists and was produced on the real path.

## 14. Stop conditions

Report rather than improvise if: a required class has no disposition vocabulary; a removed toast's
information has no persistent home; the crossing event would have to carry message content; the gate
cannot be read at render time; or the mock cannot be removed because the real path cannot be driven in
this environment.

## 15. Closure evidence required

The audit table (class → sites → disposition), the manifest before/after counts, the guard outputs, the
startup receipt showing no warning, and the two-session receipt.

## 16. Handoff notes

WP-A and WP-B are independent and can start in parallel. WP-C must precede WP-D's render work because
the manifest is the audit's record. WP-E is last and is the only acceptance evidence that cannot be
substituted by unit tests.

## 17. WP-C audit worklist (measured, 2026-12-10)

Measured against the tree, not estimated: `docs/toast-disposition.toml` holds 521 live calls in 314
groups — 288 `alert`, 11 `result`, 13 `repeated`, 1 `echo` — plus 312 tombstones. The
`record_launch_override` site was retired before this measurement (an operator diagnostic already
recorded the same fact), so the live call count is 520.

The audit rule this worklist established: **a toast may state a condition and must not append a key,
a next step, or a reminder of another action.** Nearly every non-compliant site in both classes breaks
the same way — a legitimate condition with a guidance tail welded onto it — so most rows are a
truncation, not a deletion.

### 17.1 `echo` and `result` sites

| Site | Copy | Verdict |
|---|---|---|
| `app/mod.rs::cancel` | "Shell question cancelled" | Retire: echoes the user's own cancel. |
| `components/dialogs/modal.rs::show_short_or_info` | `&joined` | Inspect at implementation; a short-info box already carries it. |
| `commands/presence.rs::report_missing_project` | "No active project — open a project tab first" | Retire: guidance, and S002 makes the state unreachable. |
| `commands/chat.rs::show_chat` | "No active project — open a project tab first" | Retire: the same copy in a second surface. |
| `commands/sessions.rs::start_empty_cleanup` | "Press C again to delete N empty session(s)" | Move to the destructive-confirm affordance: the arm belongs where the key is read. |
| `commands/turn_control.rs::toggle_stop_or_resume` | "press {key} again to stop agent" | Move to the prompt affordance, same reason. |
| `commands/shell.rs::handle_shell_list` | "The daemon's shell command list is unavailable" | Keep as an `alert`: a real failure. |
| `app/mod.rs::run_composer_claim` | "Undid/Redid the composer's last edit", "Nothing to undo/redo" | Retire: four echoes of a keystroke, and the buffer shows the result. |
| `commands/agent_editor.rs::apply_agent_selection` | "Removed the {} override for `{}`…" | Retire: echo; the row states the new state. |
| `commands/agent_editor.rs::disable_or_delete_agent` | "Disabled the default … press `d` again to re-enable" | Retire: echo plus a key reminder. |
| `commands/agent_editor.rs::re_enable_agent` | "Re-enabled `{}` — removed the {} disable override" | Retire: echo. |
| `commands/agent_editor.rs::move_agent_file` | "`{}` already lives at {} scope — nothing to move" | Retire: the result of the user's own command, already visible in the row. |
| `commands/panels.rs::dock_open_box` | "{} moved to the {}; the {} is now {}" | Retire: echo of a dock change the panel geometry already shows. |

### 17.2 `repeated` sites

| Site | Copy | Verdict |
|---|---|---|
| `commands/lsp.rs::show_lsp_unavailable` | "LSP not available" | Keep, re-dispose `alert`: capability absence reaches the reader once; the `repeated` class is what made it a log line. |
| `commands/control.rs::report_control_unavailable` | "Session control is unavailable for this session (not found or not authorized)" | Keep as `alert`; S001 converts the session condition, the copy then names the data state. |
| `commands/observe.rs::report_observation_denied` | "Session not found or not authorized for observation" | Keep as `alert`: an authorization refusal. |
| `commands/panels.rs::report_hotkey_save_failure` | "Hotkey not saved: {error}" | Keep as `alert`: a write failed. |
| `commands/panels.rs::report_layout_save_failure` | "Layout not saved: {error}" | Keep as `alert`: a write failed. |
| `commands/queue.rs::report_queue_unavailable` | "Prompt queue unavailable: no core connection" | Keep as `alert`: a real failure with its cause. |
| `commands/research.rs::report_section_failure` | `message` | Keep as `alert`. |
| `commands/memory.rs::start_memory_forget` | "Usage: /memory-forget <id>" | Retire: usage text is not a notification; the composer already shows the command. |
| `commands/memory.rs::start_memory_remember` | "Usage: /memory-remember <text>" | Retire: same. |
| `commands/memory.rs::start_memory_search` | "Usage: /memory-search <query>" | Retire: same. |
| `commands/sessions.rs::dispatch_export` | "No active session" | S001 retires the condition; the site goes with it. |
| `commands/sessions.rs::dispatch_unshare` | "No active session" | S001 retires the condition; the site goes with it. |

### 17.3 `alert` sites carrying a guidance tail (the review §6 asks for)

Twelve sites match a key-mapping or next-step shape inside the `alert` class. All twelve keep their
condition and lose their tail:

| Site | Tail to remove |
|---|---|
| `app/mod.rs::open_subagent_tab` | "— close a tab with Shift+X to open another" |
| `commands/project_session.rs::invalidate_pending_session_submit` (two literals) | "; review the prompt and press Enter to retry" |
| `commands/agent_editor.rs::apply_agent_selection` | "— press `e` to write an override" |
| `commands/editor.rs::open_document_as_tab` | "- close a tab with Shift+X" |
| `interactive_terminal.rs::focus_terminal_panel` | "— press i for a new shell" |
| `commands/shell.rs::begin_shell_ask` | The whole toast: a prompting state belongs to the prompt affordance. |
| `commands/work_orders.rs::apply_trigger_created` (two literals) | "; press t in the Task view to retry", "press T to rotate" |

Two sites match the shape but are kept, because the "use" enumerates the valid values of the user's
own input rather than a keystroke: `commands/shell.rs::handle_shell_expand` ("Use stdout, stderr, or
combined") and `commands/subagent_steer.rs::dispatch_addressee_command` ("Use the task id so the
address is exact"). `commands/turn_control.rs::stop` keeps its condition and drops "Try again in a
moment."

### 17.4 What this worklist does not settle

`components/dialogs/modal.rs::show_short_or_info` needs its call sites read before a verdict, because
the literal is a parameter rather than a sentence. The destructive-confirmation rows (§17.1) are a
surface move, not a deletion, and are the only rows where removing the toast would remove an
affordance — they are the reason WP-C must not be executed as a pure deletion pass.

### 17.5 Re-measurement at `58a98df44` (2026-12-11)

This worklist was measured at `f930830ae`. Re-measured at the current baseline with
`python3 scripts/check_toast_disposition.py --report`:

- 312 production groups (was 314), disposed as 287 `alert` (was 288), 11 `result`, 13 `repeated`
  and 1 `echo`; 317 tombstones; 629 entries in total.
- The non-compliant classes are unchanged in kind: 25 live groups still carry `result`, `repeated`
  or `echo`, and §17.1–17.2's rows are still the worklist.
- The §17.3 tails still ship at this baseline: `app/mod.rs` (close a tab with Shift+X),
  `commands/editor.rs`, `commands/interactive_terminal.rs`, `commands/agent_editor.rs`,
  `commands/project_session.rs` (two literals), `commands/work_orders.rs` (two literals,
  `apply_trigger_created`), `commands/turn_control.rs` ("Try again in a moment.") and
  `commands/shell.rs::begin_shell_ask` (the whole guidance toast).
- §17.1's `app/mod.rs::cancel` ("Shell question cancelled") still echoes, and the two project-tab
  guidance sites in `commands/presence.rs` and `commands/chat.rs` are now joined by
  `commands/observe.rs`.

Re-derive the row set with `--report` at handoff; this note records the drift, it does not replace
the worklist.
