# TUI Notification Surface Milestone M003 — Route Non-Alert Output to Persistent Surfaces

Status: blocked — depends on M001 (hard, policy)

Repository baseline: `a9a291e43` (branch `feat/auto-20261126-cae46b00`)

Source roadmap:

- `plans/subsystems/tui-notification-surface-roadmap.md#7-milestones`

Research record: `research/tui-toast-surface-audit-2026-11-29.md#5-six-classes`

Long-term requirements:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`

Applicable ADRs:

- None. The milestone reuses `show_short_or_info`, the panel placeholder states and the existing
  `InfoDialog` family. It adds no store, no protocol and no authority.

Primary class: capability

## 1. Objective

Stop putting instructions and reports into a three-second box: give the ~32 class-E and class-F
sites a home that persists for the session, and make sure an error that is worth debugging is never
only in a toast.

## 2. Why this milestone is ready

- **M001 (hard, policy)** records each site's disposition before it changes.
- The routing primitives already exist and are exercised: `App::show_short_or_info`
  (`app/modal.rs:91`) chooses between a toast (≤3 lines) and a scrollable `InfoDialog`; the
  `InfoType` family already covers the dialogs these reports resemble.
- The panel placeholder states are a second existing home, already rendered in the column.

## 3. Current implementation evidence

At `a9a291e43`:

**Class F, 20 sites — a rendered report in a toast.** `commands/lsp.rs` ×14: every `/lsp-*` command
computes `render_workflow_display(…) (or `lsp_root_diagnose`, `lsp_cache_status`) and passes the whole
rendering to `toasts.info(&text)`. Also `commands/diagnostics.rs` (`rendered`),
`commands/interactive_terminal.rs` (`lines.join("\n")`), `commands/shell.rs` ×2,
`app/mod.rs` (`lines.join("\n")`).

The toast caps at 60 columns and self-erases in at most 30 seconds. A multi-line report in that
surface is unreadable by construction.

**Class E, 12 sites — an instruction that must be read.** The worst is
`"Press C again to delete {count} empty session(s); the active session is kept"`
(`commands/sessions.rs:528`): the instruction for a two-step confirmation, delivered in a surface
that expires. Miss it and the gesture is unrecoverable. Also `"No active trigger to revoke (refresh
with e to reconcile, or set one up with t)"` (`commands/work_orders.rs:1655`), the
`"… press T to rotate …"` family (`:1348`, `:1362`, `:1440`), four `Usage:` lines
(`app/mod.rs:7999`, `commands/lsp.rs:23`, `commands/revert.rs`, `commands/transcript.rs`),
`"No panel bound to ^-{digit} …"` (`commands/panels.rs:177`), and `"{} is a plugin command; use the
plugin panel to run it"` (`app/mod.rs:5727`).

**Error-only-in-a-toast paths.** `runtime/command_dispatch.rs:91`
(`TuiCommand::ProjectInitDraftFinished { draft, error }`) emits `toasts.error(&error)` and nothing else.
The adjacent `EditUndoFinished` error arm has the same shape. The TUI writes no log of its own by
default (`app/modal.rs:105` records this), so such an error lives five seconds, then in a 50-record
process-local ring, then nowhere.

## 4. Invariants that must not regress

- **Roadmap I2** — a toast is never the only place a message is seen; this milestone is its
  enforcement for classes E and F.
- **Roadmap I4** — a toast carries one line of prose.
- **Ergonomics R4 (roadmap §10)** — a result routed to a dialog is better than a toast, but a dialog
  nobody asked for is still noise. Each site must name the surface that **owns** the verb; routing a
  refusal into a dialog the operator did not open is prohibited.
- **One dialog family.** No new `InfoType` unless an existing one cannot carry the content; a new
  dialog type is a new surface and must be justified in the closure.
- **No new row, no new overlay.** The composer's situational row above the input is the buffer's one
  situational surface; extending it is preferred over adding a second one.

## 5. Scope

### In scope

- Class F: reports to the info dialog (`show_short_or_info` or a direct `open_info_dialog`).
- Class E: instructions to the surface that owns the verb — the panel placeholder, the help surface,
  or the composer's situational row where it already carries an armed confirmation.
- The error-shaped sites that are toast-only: give each a persistent home.

### Explicitly out of scope

- Class A, B, C, D.
- A general "command output" surface or an output router. The primitives exist; this milestone uses
  them.
- Any change to `/logs` (M005).
- Any change to the toast widget's size or duration.

## 6. Required production changes

### Frontend or operator surface

**Reports (class F).** Every `toasts.info(&rendered_text)` becomes a dialog presentation. For
`commands/lsp.rs` this is **one helper**, because all fourteen sites call the same rendering path
and then differ only in the `InfoType`/title: route them through `show_short_or_info` with the
appropriate `InfoType`, or open the dialog directly when the content is known to be multi-line. The
same applies to `shell.rs` and `interactive_terminal.rs`, which both `lines.join("\n")`.

**Instructions (class E).**

- `Usage:` lines are a command refusal, not an alert. Render them where the command's own output
  goes — the `InfoDialog` for a command that opens one, the placeholder for a panel, or the
  composer's situational row if the command is composer-scoped. They must be readable for longer
  than the toast would have lasted.
- The `Press C again…` confirmation is the one site that **must** land on a surface designed for
  armed state. The composer's situational row already carries an armed exit confirmation
  (`AGENTS.md`, "The main buffer has no status row of its own"); extend that row to carry this
  armed delete, rather than inventing a second row. If the row's contract cannot carry a second
  armed gesture without ambiguity, stop (§14) and report the conflict.
- The `"… press T to rotate …"` and `"refresh with e …"` families name a key that performs the
  fix. Their home is the panel's placeholder or its own hint line, which persists while the panel is
  open.

**Errors that are toast-only.** Each such site gains a second surface *before* its toast is
reconsidered: the message goes to the transcript (where the turn's other errors land) or to the
`InfoDialog` the command opens. The toast may then stay as the announcement, or be deleted — the
requirement is that the error remains reachable after five seconds.

### Documentation and static guards

- `docs/toast-disposition.toml` — dispositions move from `result`/`unclassified` to `result`, with
  the surface named.
- `architecture/tui.md` — a sentence on where command output goes.
- `docs/tui.md` — the outward behaviour for the commands whose presentation changed.

## 7. Ordered work packages

### Work package A — One helper for the LSP report family

Intent: fourteen sites, one decision.

Required changes: route `commands/lsp.rs`'s rendered text through the dialog path; keep the message
text byte-identical so no test on the string changes.

Acceptance evidence: a `/lsp-*` command with multi-line output opens a scrollable dialog and emits
no toast; the rendered body contains the same text the toast carried.

### Work package B — The remaining reports

Intent: the same treatment for the four other files.

Required changes: `commands/diagnostics.rs`, `commands/interactive_terminal.rs`,
`commands/shell.rs`, `app/mod.rs`.

Acceptance evidence: each site's output is reachable after the toast's former lifetime; no site
opens a dialog the operator did not ask for.

### Work package C — Instructions and key hints

Intent: a usage line and a "press T" hint are readable for as long as the operator needs.

Required changes: the twelve class-E sites per §6.

Acceptance evidence: the `Press C again…` requirement is visible in an armed-state surface until it
is cancelled or its window expires; a `Usage:` line survives longer than three seconds; the rotate
hints live in the panel that offers the rotation.

### Work package D — Errors get a persistent home

Intent: no error that is worth debugging dies with the toast.

Required changes: `runtime/command_dispatch.rs:91` and the `EditUndoFinished` error arm, plus any
other toast-only error the manifest records as `alert` with no second surface.

Acceptance evidence: after each error path, the message is retrievable from a surface that persists
for the session — asserted, not assumed.

## 8. Failure, cancellation, restart, and contention semantics

- A dialog opened for a report must belong to the command that produced it and must not steal the
  column from a panel the operator is using. Prefer the existing
  "a box is already open → leave it alone" behaviour in `materialize_hosted_panel` over a forced
  mount.
- The armed-delete state must clear on any other key, exactly as the armed exit confirmation does,
  and must not survive a turn boundary.
- If a report arrives while its dialog is already open, the existing `open_info_dialog` updates the
  live dialog rather than stacking a second; preserve that.

## 9. Compatibility and migration

- Presentation only. No stored state, no protocol, no configuration.
- Commands whose output moved from a toast to a dialog change where the operator reads the result;
  that is the milestone. Record it in `docs/tui.md`.
- The retained history loses nothing it needs: these messages were never useful in a 50-record ring.

## 10. Required tests

### Focused unit tests

- Each routed report: the call opens/updates a dialog and leaves the toast manager empty.
- Each `Usage:` site: the message is present on the chosen surface.
- The armed-delete confirmation: arming sets the situational row; a second press performs the
  delete; another key clears the armed state.

### Integration tests

- A rendered `/lsp-*` report is scrollable and its text matches the pre-change message body
  (regression protection for "the text got lost in the move").
- The armed-delete row is visible in a rendered frame at the row above the composer.

### Restart and recovery tests

None.

### Contention and cancellation tests

- A report arriving while a panel box is open does not displace it.

### Security and negative tests

- A `Usage:` refusal must not become an approval affordance.
- The armed delete must not fire on a single press, and must not leave a stale armed state that a
  later keystroke completes.

### Migration and compatibility tests

None.

### Non-vacuity

Every routing assertion must fail on the baseline, where the message was a toast. The
"reachable-after-expiry" assertions are the important ones: a test that only checks a dialog opened
does not prove I2.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib lsp
cargo test -p codegg-tui --lib command_dispatch
cargo test -p codegg-tui --lib panels
cargo test -p codegg-tui --test tui_render
python3 scripts/check_toast_disposition.py --self-test
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

**Known pre-existing reds:** the eight `tui_render` failures and the `command_catalog_m007d`
failure both reproduce at `a9a291e43`. Name them as pre-existing; do not claim them.

## 12. Documentation updates

- `docs/tui.md` — where each moved message now appears.
- `architecture/tui.md` — command output's home.
- `docs/toast-disposition.toml` — dispositions and the named surface per entry.
- `plans/registry.md` — at closure.

## 13. Acceptance criteria

- No `/lsp-*` command, diagnostic or shell report is delivered only as a toast.
- A `Usage:` line and a "press T to rotate" hint remain readable after the toast's former lifetime.
- The `Press C again…` delete confirmation is armed through a surface that persists until cancelled.
- No error path that was toast-only remains without a second surface.
- No new dialog family was added unless the closure justifies it, and no new row or overlay exists.
- `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- the composer's situational row cannot carry a second armed gesture without ambiguity, or extending
  it would change what an existing key means;
- an existing `InfoType` cannot carry a report's content, so a new dialog family would be required;
- routing a report would displace a panel the operator is using;
- an "error is toast-only" site turns out to also be written to the daemon log (then it is already
  covered and the site is reclassified, not rebuilt);
- the change would require a new persistent store (that is roadmap §10 D2 and needs an ADR).

## 15. Closure evidence required

- Per work package, the sites changed and the surface each message now uses.
- The falsification evidence for the reachability assertions.
- A statement of whether any new `InfoType` was added, and why.
- The guard's output and the manifest count.
- `verify.sh quick` exit code, with the pre-existing reds named.
- The unblock audit: M006's partial condition is one third discharged.

## 16. Handoff notes

- `commands/lsp.rs` is 51 emitting sites in 636 lines; the fourteen report sites share one rendering
  path, so look for the helper before editing fourteen call sites by hand.
- Do not route a refusal to a dialog. "Usage: /lsp-preview <id>" belongs where the operator asked for
  the command, not in a modal they must dismiss.
- The situational row above the composer is the only sanctioned place for armed state. A second row
  is a second truth about what is armed.
- `verify.sh quick` green does not imply CI green and vice versa (they differ by a known guard set);
  report what you actually ran.
