# TUI toast surface — audit and minimalisation research

Date: 2026-11-29
Baseline: `a9a291e43` (branch `feat/auto-20261126-cae46b00`), working tree clean at that commit
Scope: read-only investigation. **No product code was changed.** The `/expand-all` pair the
owner named was deliberately **not** removed, because the same instruction that names it ends
`No code changes, just research`.

This artifact is the evidence behind `plans/subsystems/tui-notification-surface-roadmap.md`
and its six implementation plans. It is written for an implementation agent that has no access
to the git-ignored `agentfindings.md`.

## 1. What the owner asked for

Four rules, recorded here because every milestone is measured against them:

1. A toast carries information the operator **should be alerted to and may miss**.
2. A toast is **never the only place** a message is seen. Errors especially: a toast goes away
   too fast to debug from.
3. A toast **does not heavily duplicate** content the operator is already aware of.
4. A toast is **never generated from a direct user action** — "we do not need to be alerted
   that we pushed a button".

Plus one positive shape: *"Toasts should be minimal, more like alerts."*

## 2. Method, and what it does not cover

- Counted `\.toasts\.` references across `crates/codegg-tui/src/`, then separated emitting
  calls (`.info(`, `.error(`, `.warn(`, `.warning(`, `.success(`, `.add(`) from reads
  (`.len()`, `.is_empty()`, `.iter()`, `.history_len()`, mostly in tests).
- For every emitting site, extracted the call line with three lines of context on each side, so
  a multi-line `format!` argument resolves to its literal.
- Classified a site only after reading it, and for a dynamic message (`toasts.info(&text)`)
  traced the binding that produces `text` where it was in context.

**Measured:** 633 `.toasts.` references in 54 files; **501 emitting call sites in 50 files**;
the remainder are reads and assertions.

**Not covered:** of the 501 emitting sites, **166** are classified in §5. The other **335** are
dynamic messages whose producer lies outside the three-line context window. Their class counts
below are therefore a **floor, not a census**. That gap is the reason M001 exists: the manifest
is how the remaining 335 get a recorded disposition, one at a time, instead of an audit claiming
a number it did not measure.

## 3. The surface as it stands

`crates/codegg-tui/src/components/toast.rs`:

- Four levels — `Info`, `Success`, `Warning`, `Error` — with base display times of 3 s / 3 s /
  5 s / 5 s, plus 900 ms per wrapped line beyond the first, clamped to `[3 s, 30 s]`.
  `NOMINAL_INNER_WIDTH` is 58 columns and the renderer caps a toast at 60 columns.
- `MAX_TOAST_COUNT = 10` live toasts retained, but `render` paints `take(3)`: a burst silently
  hides the fourth onward while keeping them in the history.
- `MAX_TOAST_HISTORY = 50` `ToastRecord`s, appended on `add`, **never shrunk by `tick`**, and
  exposed by `history()` most-recent-first. The ring is **process-local and in memory**: it is
  lost when the TUI exits, and `open_logs_window`'s own doc comment records that the TUI writes
  no log of its own by default.

Three neighbouring surfaces already exist and are load-bearing for this workstream:

- `App::show_short_or_info` (`app/modal.rs:91`) — three lines or fewer become a toast, more
  become a scrollable `InfoDialog`. The codebase already knows some output is not a toast.
- `PlaceholderState::Cannot(reason)` (`panels/hosted.rs:272`) — a panel column renders
  *"«Panel» can't open here."* followed by the reason. A panel refusal therefore already has a
  home that persists; a toast beside it is duplication by construction.
- `EditorNotice` — a dedicated in-surface notice channel for the editor, separate from toasts.

## 4. The owner's three examples, checked

| Example | Verdict | Evidence |
|---|---|---|
| `/expand-all` → "all details expanded" / "all details collapsed" | **Real, still firing** | `app/mod.rs:8084`, `:8086`. The doc comment at `:8075-8077` justifies it — *"the user needs to know which way it went"* — in exactly the terms rule 4 rejects. |
| A NOR → INS mode toast | **Not present** | No toast in the TUI reports the input mode. The only "mode" toasts are `"Fullscreen mode enabled"` / `"Fullscreen mode disabled"` (`:8216`, `:8219`) — the same class, a different message. |
| A toast for sending a chat message | **Not present** | Nothing fires on send. Nearest neighbours are `"Chat action submitted"` (`commands/chat.rs:2270`) and `"Message redacted"` (`:1166`). |

The `/expand-all` toast is not an accident of implementation: it is **specified**.
`plans/implementation/tui-main-buffer-text-rendering/004-row-precise-disclosure-and-expand-all.md`
requires it in §5 ("A palette command that mirrors the chord, with the same toast"), in
work package C ("a toast reporting the outcome"), in §10 ("the toast names the outcome") and in
§13 acceptance criteria. Removing it therefore **supersedes a closed milestone's acceptance
criterion**, which is the owner's call and not an implementer's. M002 records it as such.

## 5. Six classes

| Class | Rule | ≈Sites | Disposition |
|---|---|---|---|
| A. Direct-action echo | 4 | 45 | delete |
| B. Duplicate of text the destination surface renders | 3 | 11 | delete the toast |
| C. The same sentence from many sites | 3 | 60 | collapse or drop |
| D. Genuine missable alert | *the allowed class* | 18 | keep |
| E. An instruction that must be read, in a 3-second box | 2 | 12 | move to a persistent surface |
| F. A whole report rendered into a toast | 2 | 20 | route to the info dialog |
| — | | 335 | unclassified at this baseline; M001 dispositions them |

### A. Direct-action echo (45)

`/expand-all` (`8084`, `8086`); panel placement `"X moved to the Y; the Z is now W"`
(`commands/panels.rs:135`, `:145`, `:977`, `:1075`, `:1109`); five loading announcements
(`panels.rs:479`, `:536`, `:620`; `commands/sessions.rs:2075`;
`commands/edit_history.rs` `"Loading checkpoints..."`); five TTS confirmations
(`app/mod.rs:8100`, `:8135`, `:8144`, `:8160`, `:8208`); fullscreen (2);
`"Theme: {}"` (`:7992`) and `"Theme registry reloaded"` (`:8017`); undo/redo (6);
session lifecycle (8: deleted, renamed, forked, imported, unshared, created-from-template);
chat (2); task (4); memory (2); `"Runtime policy unchanged."` (2); `"Preview is FRESH"`;
`"Task is already terminal"`.

### B. Duplicate of what the panel already renders (11)

`open_panel_box` returns `PanelFill::Cannot(reason)`; `select_panel` stores it as
`PlaceholderState::Cannot`; `panels/hosted.rs:272` renders the reason in the column. Eleven
arms emit a toast with the same words beside it — `commands/panels.rs:483` pairs
`warning("No active session")` with `Cannot("no active session")`, and `:492-494`,
`:502-504`, `:540-542`, `:548-550`, `:553-555`, `:563-566`, `:608-610`, `:621-623`,
`:632-634`, `:652-654` do the same. The operator reads the reason twice: once where it stays,
once where it vanishes.

Corroboration: `plans/registry.md` already records this shape as a finding for
`tui-panel-surface-convergence-corrective` M001 — *"`Goal`, `Doctor`, and `Plugins` toast
"Loading…" while rendering a placeholder asserting nothing was opened"*.

### C. The same sentence from many sites (60)

`"LSP not available"` ×23 (`commands/lsp.rs` ×20, `commands/diagnostics.rs` ×2,
`commands/change_review.rs` ×1); `"No task selected"` ×8 (`commands/work_orders.rs:1433`,
`:1459`, `:1645`, `:1816`, `:2613`, `:2763`, `:2984`, `:3156`);
`"Core client unavailable"` ×6; `"No active session"` ×4; and ten two-site pairs
(`"Remembered"`, `"Memory deleted"`, `"Nothing to undo"`, `"Nothing to redo"`,
`"Session unshared"`, `"No background tasks"`, `"No project selected"`,
`"URL copied to clipboard!"`, `"Failed to copy URL"`, `"No symbol at the cursor"`).

### D. Genuine missable alert (18) — the class that should survive

`"Events dropped ({})"` (`runtime/event_loop.rs`); `"Resyncing: …"` (`app/mod.rs:3711`) and
`"Resume seq {} ahead of current {}; resyncing"` (`:3737`); `"Rotating {label} credential
(probe in progress)…"` (`:9110`); `"Connecting to {} (probe in progress)…"` (`:9295`); the
staged-shell recovery family (`:3334`, `:3377`, `:3418`, `:3434`);
`"Session created but could not be activated: {error}"` (`:11439`);
`"Cannot deliver approval/answer: the core client is unavailable …"` (`:13263`, `:13309`);
`"Observer mode is read-only …"` ×3 (`:12974`, `:13200`, `:13225`).

Class D is not automatically "keep as a toast": several members also violate rule 2 today
because the ring is process-local. M003 owns the durable-home half for the error-shaped ones.

### E. Instruction in a 3-second surface (12)

The worst site in the tree: `"Press C again to delete {count} empty session(s); the active
session is kept"` (`commands/sessions.rs:528`). It is the instruction for a two-step
confirmation; miss it and the gesture is unrecoverable. Also
`"No active trigger to revoke (refresh with e to reconcile, or set one up with t)"`
(`commands/work_orders.rs:1655`), the `"… press T to rotate …"` family (`:1348`, `:1362`,
`:1440`), four `Usage:` lines (`app/mod.rs:7999`, `commands/lsp.rs:23`,
`commands/revert.rs`, `commands/transcript.rs`), `"No panel bound to ^-{digit} …"`
(`commands/panels.rs:177`) and `"{} is a plugin command; use the plugin panel to run it"`
(`app/mod.rs:5727`).

### F. Whole report rendered into a toast (20)

`toasts.info(&text)` where `text` is a rendered multi-line report: `commands/lsp.rs` ×14
(each `/lsp-*` command sends `render_workflow_display(…)` through a toast),
`commands/diagnostics.rs` (`rendered`), `commands/interactive_terminal.rs`
(`lines.join("\n")`), `commands/shell.rs` ×2, `app/mod.rs` (`lines.join("\n")`).

## 6. Why the surface grew to 501

The API invites it. `toasts.info(&str)` is one line, always in scope, and costs nothing at the
call site — it is the path of least resistance for "tell the operator something". Deleting sites
without changing the API regrows them, which is why the roadmap's last milestone constrains the
constructor set and its first one installs a guard.

The single place a toast was consciously justified in a comment (`app/mod.rs:8075-8077`)
justified an action echo. That is the clearest evidence that the failure is conceptual rather
than careless.

## 7. The `/toast` panel question

The requested capability already ships, under a name that hides it.

- `SidePanelId::Logs` is the 13th of 33 registered panels (`panels/mod.rs`), label `Logs`,
  title `LOGS`, `config_key "logs"` — so it already accepts a persisted `Ctrl+digit` hotkey.
- `commands/panels.rs:513` (`P::Logs`) calls `app.open_logs_window()` and returns
  `PanelFill::Filled`, so `select_panel` → `materialize_hosted_panel` adopts the resulting
  `InfoDialog` into the panel column. The docked panel and the `/logs` window show one body.
- That body (`app/modal.rs:113` onwards) is the daemon log tail (≤400 lines, ≤256 KiB) followed
  by `"== Notifications (newest last, at most 50 retained) =="` (`:151`) and one
  `[level · Ns ago] message` line per retained record.

Four gaps between that and what the owner asked for: the **name** (`/toast` does not exist and
nothing says "toast"); **mixed sources** (up to 400 log lines precede the notifications);
**noise** (the ring records every A/B/C echo, so 50 slots fill and the alert is evicted); and
**no durability** (process-local, no level filter, no repeat-collapsing, no absolute timestamps).

The noise gap is why pruning and the panel are one workstream rather than two: a notification
history is only useful once the notifications are worth reading.

## 8. Open questions for the owner

1. **Ratification of the `/expand-all` removal.** It reverses an accepted criterion of
   `tui-main-buffer-text-rendering` M004. The owner asked for it on 2026-11-29; the closure
   record is not reopened, and M002 records the supersession instead.
2. **Promotion of the invariants.** The canonical specification is silent on notification
   presentation, so the roadmap's I1–I6 are **interim** under
   `plans/003-planning-process.md`. Promoting them into `plans/000-` is an owner decision.
3. **Cross-restart durability.** If a notification must survive a TUI restart it needs a store,
   which is a new durable authority and therefore an ADR. It is a non-goal of this roadmap.

## 9. Correction, same day: the census was low by 2.3x

Before M001's manifest was written, the scan that produced §1's 501 was re-run against the same
tree and disagreed with it by more than a factor of two.

- 501 is the **single-line** count: `grep -o '\.toasts\.[a-z]\+(' | wc -l`.
- **641 further calls put `.toasts` and the level call on separate lines**, which rustfmt does
  whenever the receiver is long (`self.messages_state\n    .toasts\n    .warning(...)`). A
  line-oriented pattern cannot see them, and it reports success on a tree where it has missed
  more than half the surface.
- The measured surface is therefore **1,142 emitting calls in 55 files**, across 615
  `path` + `symbol` + constructor entries.

Per-file figures in §2 and in the implementation plans inherit the same error. The largest
corrections: `app/mod.rs` 58 → **126**, `commands/lsp.rs` 51 → **80**, `commands/sessions.rs`
25 → **71**, `commands/editor.rs` 23 → **68**, `commands/chat.rs` 14 → **64**,
`commands/work_orders.rs` 39 → **62**, `commands/shell.rs` 16 → **56**,
`commands/interactive_terminal.rs` 25 → **55**.

Two consequences are recorded rather than papered over:

1. **`docs/toast-disposition.toml` measures the tree, not this record.** Its 615 entries are the
   authority, and the guard's count is the metric the workstream is judged by.
2. **The 166 classified sites were a sample of a sample.** The audit's six classes remain valid
   categories, but the class totals in §5 are counts of the single-line subset only. M001
   therefore records every site the audit did not reach as `unclassified` with that reason,
   instead of assigning a plausible class — which is the failure §6 of this record criticised.

The lesson is the one the guard now enforces: a scanner that cannot see multi-line calls, or
cannot tell a string literal from a call, produces a number that is wrong in the direction that
looks like success.
