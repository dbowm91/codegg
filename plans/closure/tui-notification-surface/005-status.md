# TUI Notification Surface — Milestone 005 — Closure Status

Status: **closed**

Source implementation plan:

- `plans/implementation/tui-notification-surface/005-toast-command-and-notification-history-view.md`

Source subsystem roadmap:

- `plans/subsystems/tui-notification-surface-roadmap.md`

Repository baseline: `a9a291e43`

Implementation: **working tree, uncommitted**. No commit hash is claimed.

## 1. Executive finding

`/toast` exists and shows the session's notifications **alone**. The capability was already there —
the Logs panel's body ended with the 50-record history — and what was missing was the name and a
view that did not require scrolling past up to 400 daemon log lines to reach the records. The
milestone adds a command, a view parameter and a one-shot hand-off. It adds no panel kind, no
`InfoType`, and no store.

The description the operator sees is the contract: *"Show the notification history without daemon
log lines"*. `/logs` is unchanged in behaviour, and the panel shows the same body it always did.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result |
|---|---|---|
| `/toast` is a registered builtin | `crates/codegg-tui/src/command.rs` `Command::new("/toast", CommandCategory::System, …)`, `BuiltinSlashAction::Toast` | pass |
| The daemon-owned catalog carries it | `crates/codegg-core/src/command_catalog.rs`, `command_id: "toast"`, description identical to the TUI's | pass |
| One panel, two views | `LogsView::{All, Notifications}`; `App::open_logs_window(view)`; `logs_window_lines(view)` skips the daemon tail for `Notifications` | pass |
| Opening `/toast` does not change what the panel shows to anyone else | `pending_logs_view` is a one-shot taken by the next `open_logs_window`; `/logs` and every `select_panel(Logs)` path pass `LogsView::All` | pass |
| No new panel kind, no new `InfoType`, no new store | `InfoType` unchanged (16 variants); `SidePanelId::Logs` reused; `ToastManager::history` unchanged | pass |
| The command's frontend effect is declared | `FrontendAction::ShowNotifications` (`show_notifications`), `NonMutating`, forms `[("toast", "")]`; `scripts/check_frontend_action_set.py` | pass |
| The action vocabulary is closed over the catalog | `scripts/check_command_catalog_ownership.py` | pass |
| An empty history says so | `logs_window_lines` keeps `(no notifications yet this session)` | pass |
| The history outlives the box | live drive: a warning toast expired; `/toast` still rendered `[warning · 9s ago] Unknown terminal nope; use /terminal-list` | pass |
| The view omits the daemon log tail | live drive: the body began at `== Notifications (newest last, at most 50 retained) ==`, with no log lines before it | pass |
| The shipped catalog counts are reconciled | `tests/core_daemon/command_catalog_m007d.inc`: 160 → 161 commands, 166 → 167 forms, 40 → 41 frontend-effect forms | pass (see §3) |

## 3. Deviations and the pre-existing red

**D-M5a — the recorded catalog counts moved with the shipped set.** The plan warned that adding a
command moves the shipped count again. The recorded counts in `command_catalog_m007d.inc` were
161/167/41 while the shipped set was 160/166/40; adding `/toast` closes that particular gap by
moving the shipped set to the recorded numbers, and the three assertion sites plus their doc
comment are now consistent in both directions.

**Pre-existing red, not claimed.** `command_catalog_m007d::command_execute_refuses_a_frontend_effect`
names `/projects`, a command that is absent at `a9a291e43` (it was retired by the TUI
workspace/panel corrective). It reproduces at the baseline and is **not** fixed or caused here.

## 4. Tests, guards and a live drive

| Command | Outcome |
|---|---|
| `python3 scripts/check_command_catalog_ownership.py` | pass |
| `python3 scripts/check_frontend_action_set.py` | pass |
| `python3 scripts/check_toast_disposition.py` | `ok: 512 site(s), 633 entr(ies)` — `/toast` changed no emitting site |
| `tui-test` drive, `/toast` as the first command of a fresh session | Logs panel: `== Notifications (newest last, at most 50 retained) ==` then `(no notifications yet this session)`, no daemon tail |
| `tui-test` drive, warning toast then `/toast` after it expired | `[warning · 9s ago] Unknown terminal nope; use /terminal-list` |

The drive ran `./target/debug/codegg --no-session` in a 130x44 terminal from the repository root.
Two receipts: `/tmp/toast-evidence/01-warning-toast.png` (the alert itself) and
`/tmp/toast-evidence/02-toast-view.png` (the same record in the notification view).

## 5. Migration and compatibility

None. No stored state, protocol or configuration changes. The history is process-local and starts
empty, as before; `ToastRecord`'s shape and `/logs`' line format are untouched, so a record written
before this milestone renders identically.

## 6. Documentation

- `docs/tui.md` — a **Notifications** section (what a toast is for, that an error is never only a
  toast, and what `/toast` and `/logs` each show), plus both commands in the command table.
- `architecture/tui.md` — "The notification surface": one body, two views, and the `LogsView`
  hand-off.

## 7. Known limitations

- The history is a 50-record ring in the running TUI and starts empty on every launch. Cross-restart
  durability would be a store, which the roadmap excludes (and would need an ADR).
- `/toast` switches an already-open Logs panel to the notification view; there is no separate
  notifications panel to open beside it. That is the milestone's stated shape ("one panel, two
  views"), not a gap.

## 8. Findings

None open. The catalog-count reconciliation closed a pre-existing mismatch in the recorded
assertions; the one remaining `command_catalog_m007d` failure is the `/projects` red named in §3.

## 9. Recommendation

**Closed.**

