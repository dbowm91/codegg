# TUI Notification Surface Milestone M005 — The `/toast` Command and the Notification-History View

Status: ready for handoff

Repository baseline: `a9a291e43` (branch `feat/auto-20261126-cae46b00`)

Source roadmap:

- `plans/subsystems/tui-notification-surface-roadmap.md#7-milestones`

Research record: `research/tui-toast-surface-audit-2026-11-29.md#7-the-toast-panel-question`

Long-term requirements:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- **ADR-0052** (accepted) — the daemon owns the command catalogue, so a new command is registered in
  the catalogue and the TUI surface together.

Primary class: capability

## 1. Objective

Make the retained notification history reachable as what it is: `/toast` opens the existing
notification body — the same records `/logs` already shows at its tail — with the notifications as
the view rather than as a footnote under 400 log lines.

**This milestone adds no store and no panel kind.** The records already exist
(`ToastManager::history()`, 50 retained, most-recent-first) and the panel already exists
(`SidePanelId::Logs`).

## 2. Why this milestone is ready

- No hard dependency: it changes no emitting site, so it neither needs nor advances M001–M004.
- The data source exists and is bounded: `MAX_TOAST_HISTORY = 50`, never shrunk by `tick`.
- The panel exists: `SidePanelId::Logs` is one of 33 registered panels, with `label()` "Logs",
  `title()` "LOGS" and `config_key()` "logs" (so it already accepts a persisted hotkey).
- The body builder exists: `App::open_logs_window` (`app/modal.rs:113`) already assembles
  "notifications only" as its final section (`logs_window_lines`, with the header at `:151`).

## 3. Current implementation evidence

At `a9a291e43`:

- `crates/codegg-tui/src/command.rs:787` declares `/logs` as
  `Command::new("/logs", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Logs))`;
  `command.rs:1604` carries the `B::Logs` arm of the catalogue's own match.
- Dispatch: `app/mod.rs:5901` — `B::Logs => diagnostics::dispatch_logs(self)`.
- `commands/panels.rs` (`P::Logs`, around `:513`) calls `app.open_logs_window()` and returns
  `PanelFill::Filled`, so `select_panel` → `materialize_hosted_panel` adopts the resulting
  `InfoDialog` into the panel column. **The docked panel and the `/logs` window show one body.**
- `open_logs_window` builds: a daemon-log path header, a bounded tail (≤400 lines, ≤256 KiB,
  `LOG_TAIL_MAX_BYTES`/`LOG_TAIL_MAX_LINES`), then
  `"== Notifications (newest last, at most 50 retained) =="` and one
  `[level · Ns ago] message` line per record, then `scroll_to_end()`.
- `/toast` does not exist.

The four gaps the roadmap names are name, mixed sources, noise, and durability. This milestone owns
**name and mixed sources**. Noise is M002–M004's; durability is a non-goal (roadmap §3).

## 4. Invariants that must not regress

- **Roadmap I6** — one notification vocabulary, one history store, no second panel kind. A 34th
  `SidePanelId` is prohibited.
- **`/logs` keeps its current behaviour**, including the daemon-log tail. This milestone adds a
  view; it does not move one.
- **One body builder.** `logs_window_lines` remains the single place that formats retained records,
  so the two views cannot disagree about a record's shape.
- **The ring's bounds are unchanged**: 50 records, most-recent-first, never shrunk by `tick`.
- **No new command authority.** `/toast` reads frontend state; it sends no `CoreRequest`.

## 5. Scope

### In scope

- `/toast` as a `BuiltinSlashAction`, registered in the command catalogue and the TUI surface.
- A view parameter on the notification body: `All` (today) and `Notifications` (new).
- `/toast` shows the notification view; `/logs` and `SidePanelId::Logs` keep `All`.
- `/help` and `docs/tui.md` entries for the new command.

### Explicitly out of scope

- A new `SidePanelId` variant, a new `InfoType`, or a new store.
- Level filtering, repeat-collapsing, absolute timestamps (roadmap §7 M005 deferred work).
- Persisting the ring across a TUI restart (roadmap §3, §10 D2).
- Changing `/logs`'s content, order, or scroll behaviour.
- Renaming `SidePanelId::Logs`.

## 6. Required production changes

### Frontend or operator surface

**The view parameter.** `open_logs_window` gains one argument:
`open_logs_window(&mut self, view: LogsView)` with `enum LogsView { All, Notifications }`, and
`logs_window_lines(view)` builds either the full body (today's) or the notifications section alone.
The existing callers pass `LogsView::All`.

**The command.** Add `BuiltinSlashAction::Toast` and its `Command::new("/toast", …)` entry beside
`/logs`; dispatch it to a handler that presents the notification view and lands the scroll at the
newest record.

**Where it appears.** The owner asked for a surface "loaded as a side panel". Two shapes satisfy
that, and the operator must get a deterministic one:

1. **Preferred:** `/toast` selects `SidePanelId::Logs` so the body docks into the column. The panel's
   box is built by `open_panel_box`, which passes `LogsView::All` today; to carry the view, the
   command sets a `pending_logs_view: Option<LogsView>` that `open_panel_box` **takes and clears**
   on read. A stale value must never leak into a later panel selection — that is the contract, and it
   gets its own test.
2. **Fallback, allowed:** if driving `select_panel` from a command would disturb unrelated panel
   state (a dock target already occupied, a bespoke panel focused), open the same body as the window
   via `open_info_dialog` with `InfoType::Logs`. The operator docks it with the existing gesture.

Whichever shape is implemented, the contract under test is the same: **after `/toast`, the retained
notifications are on screen, and the daemon-log tail is not.** Record which shape shipped.

### Documentation and static guards

- `check_command_catalog_ownership.py` requires the command in the daemon catalogue and the TUI
  surface with **identical description text**. `command.rs` and `command_catalog.rs` change together.
- `check_frontend_action_set.py` — the new action must be in the declared frontend set with no
  mutating disposition.
- `docs/toast-disposition.toml` — unchanged: this milestone emits no toast.

## 7. Ordered work packages

### Work package A — The view parameter

Intent: one body builder, two views, no behavioural change to `/logs`.

Required changes: `LogsView`; `logs_window_lines(view)`; the existing callers pass `All`.

Acceptance evidence: `/logs` produces a byte-identical body to the baseline (assert the section
headers and the record count); the `Notifications` view contains no daemon-log lines and the same
records in the same order.

### Work package B — The command and its dispatch

Intent: `/toast` exists, is discoverable, and shows the notifications.

Required changes: the action, the command entry, the catalogue arm, the dispatch arm, and the
presentation path per §6.

Acceptance evidence: `/toast` shows the notifications; `/logs` is unchanged; `/help` lists `/toast`;
the two catalogue guards pass.

### Work package C — No stale view across selections

Intent: the filtered view is a property of one command, not of the panel.

Required changes: the `pending_logs_view` field is taken and cleared on read (or, in the fallback
shape, the field does not exist and the window is built directly).

Acceptance evidence: `/toast`, then selecting the Logs panel by any other route, shows `All`; two
`/toast` invocations in a row both show notifications.

### Work package D — Documentation

Intent: the operator can find it.

Required changes: `docs/tui.md`, `/help` text, `architecture/tui.md`'s notification section.

Acceptance evidence: the docs describe what actually shipped, including the docking gesture if the
fallback shape was taken.

## 8. Failure, cancellation, restart, and contention semantics

- An empty history is a real state: the view says `"(no notifications yet this session)"` — the same
  sentence `logs_window_lines` already uses — and must not render an empty box.
- The history is process-local: after a restart the view is empty, and that is correct and documented,
  not a defect to paper over.
- `/toast` while a modal is open: follow whatever `/logs` does today rather than inventing a queue.

## 9. Compatibility and migration

- Additive: a new command and a new view parameter. `/logs` and the panel are unchanged.
- No stored state, protocol, migration or configuration. The `logs` config key still names the panel.
- The catalogue's recorded counts move by one command; see the hazard in §16.

## 10. Required tests

### Focused unit tests

- `logs_window_lines(All)` equals the baseline body's headers and record count.
- `logs_window_lines(Notifications)` contains no daemon-log line and every retained record, newest
  last.
- `/toast` dispatch presents the notification view exactly once.
- The `pending_logs_view` contract (if that shape is used): set, then read, then absent; a later
  panel selection shows `All`.

### Integration tests

- A rendered `/toast` surface contains a toast message emitted earlier in the same app.
- `/logs` after `/toast` still shows the daemon-log header.

### Restart and recovery tests

- A fresh `App` with no notifications shows the empty-state sentence, not a blank body.

### Contention and cancellation tests

None.

### Security and negative tests

- `/toast` sends no `CoreRequest` (assert the send channel is untouched).

### Migration and compatibility tests

- The `logs` config key still resolves to the panel; `from_config_key("logs")` is unchanged.

### Non-vacuity

The "notifications only" assertion must fail on the baseline, where the only body contains the
daemon-log section.

## 11. Required verification commands

```bash
# the body builder and the command
cargo test -p codegg-tui --lib logs
cargo test -p codegg-tui --lib command

# the rendered surface
cargo test -p codegg-tui --test tui_render

# the two catalogue guards
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py

# the routine gate
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

**Known pre-existing red:** `command_catalog_m007d::command_execute_refuses_a_frontend_effect` fails
at `a9a291e43` and names `/projects`, which is absent at HEAD. This milestone **moves the catalogue's
recorded counts**, so read §16 before touching them. The eight `tui_render` failures are likewise
pre-existing.

## 12. Documentation updates

- `docs/tui.md` — the `/toast` command, what it shows, and how to dock it if the fallback shape
  shipped.
- `/help` — the command's entry.
- `architecture/tui.md` — the notification surface's two views.
- `plans/registry.md` — at closure.

## 13. Acceptance criteria

- `/toast` shows the retained notifications and no daemon-log tail.
- `/logs` and `SidePanelId::Logs` are behaviourally unchanged.
- No new `SidePanelId`, no new `InfoType`, no new store.
- The view does not leak: a later panel selection shows `All`.
- `check_command_catalog_ownership.py` and `check_frontend_action_set.py` pass with the new command
  registered in both catalogues.
- `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- driving `select_panel` from a command disturbs unrelated panel state, and the fallback shape would
  change what `/logs` does (take the fallback, record it; do not change `/logs`);
- the catalogue's recorded counts cannot be reconciled without deciding another command's status —
  report them and name their owner rather than adjusting unrelated numbers;
- the view would require a second body builder or a new `InfoType`;
- satisfying the request would need the history to survive a restart (roadmap §10 D2 — an ADR).

## 15. Closure evidence required

- Which presentation shape shipped (panel via `select_panel`, or window with the docking gesture).
- The body-builder tests for both views, with the baseline comparison for `All`.
- The rendered `/toast` assertion and the `/logs` regression assertion.
- The two catalogue guards' output, and the new command's count in each.
- `verify.sh quick` exit code, with the pre-existing reds named.
- The unblock audit: nothing in the registry depended on this milestone.

## 16. Handoff notes

- **Read the catalogue counts before editing.** `tests/core_daemon/command_catalog_m007d.inc` records
  161 commands / 42 frontend forms while the shipped surface is 159 / 40 at this baseline, and that
  mismatch is **pre-existing**. Adding `/toast` moves the shipped number again. Reconcile the
  recorded counts to the **shipped** surface, or stop and name their owner — do not silently edit a
  number you did not verify, and do not claim you fixed the pre-existing red unless the whole family
  passes.
- `command.rs` and `command_catalog.rs` must carry **identical** description text; the guard compares
  it exactly.
- Do not rename the `Logs` panel to "Toasts". The panel is a log viewer that includes notifications;
  `/toast` is the view that shows only the notifications.
- The history is 50 records and process-local. Do not add a filter or a collapse here — roadmap §7
  defers them to a follow-up once the retention set is worth reading.
