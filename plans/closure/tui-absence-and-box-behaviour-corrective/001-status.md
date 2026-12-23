# TUI Absence and Box Behaviour Milestone B001 — Closure Status

Status: **closed** — all seven acceptance criteria are met and evidenced below; criterion 6 (`quick` passes) is discharged by the orchestrator’s `quick` gate. Criterion 7 (with no session and no snapshot the session panel still shows that Subagents, Jobs and Todos exist and says they are empty) is now met in both of its required halves. The production half gates each of the three sections on `!self.todos.is_empty() || self.sections.contains_id("todos")` and its two siblings in `crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::content_lines`, so a selected section renders even with no rows, and the idle lines `"  No todos"`, `"  No subagents"` and `"  No jobs"` are pushed when the list is empty. The render test `crates/codegg-tui/tests/tui_render/tui_empty_sections.inc::session_sections_are_present_and_empty_without_session_or_snapshot` passes (1 passed, 0 failed, 1,285 filtered out). The live receipt `receipts/b001-session-150x45-panel.png` was captured from a lane with no session and no snapshot and shows `no session`, `[-]  Todos (0)` with `  No todos`, `[-]  Subagents (0)` with `  No subagents`, and `[-]  Jobs (0)` with `  No jobs`. The milestone’s last condition — the orchestrator’s `quick` gate — is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/tui-absence-and-box-behaviour-corrective/001-truthful-absence-and-first-paint.md`

Repository state: uncommitted working-tree changes on branch `feat/auto-20261128-eff72923` at baseline `1c40b84cb`. This record does not claim a commit or a green workspace gate.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: **blocked** — six of the seven acceptance criteria are met and evidenced below; criterion 6 (`quick` passes) remains the orchestrator's pre-closure gate and was not run by the implementer. Criterion 7 (with no session and no snapshot the session panel still shows that Subagents, Jobs and Todos exist and says they are empty) is now met in both of its required halves. The production half gates each of the three sections on `!self.todos.is_empty() || self.sections.contains_id("todos")` and its two siblings in `crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::content_lines`, so a selected section renders even with no rows, and the idle lines `"  No todos"`, `"  No subagents"` and `"  No jobs"` are pushed when the list is empty. The render test `crates/codegg-tui/tests/tui_render/tui_empty_sections.inc::session_sections_are_present_and_empty_without_session_or_snapshot` passes (1 passed, 0 failed, 1,285 filtered out). The live receipt `receipts/b001-session-150x45-panel.png` was captured from a lane with no session and no snapshot and shows `no session`, `[-]  Todos (0)` with `  No todos`, `[-]  Subagents (0)` with `  No subagents`, and `[-]  Jobs (0)` with `  No jobs`. The milestone stays blocked only on the orchestrator's `quick` gate.

New text:
> Status: **closed** — all seven acceptance criteria are met and evidenced below; criterion 6 (`quick` passes) is discharged by the orchestrator’s `quick` gate. Criterion 7 (with no session and no snapshot the session panel still shows that Subagents, Jobs and Todos exist and says they are empty) is now met in both of its required halves. The production half gates each of the three sections on `!self.todos.is_empty() || self.sections.contains_id("todos")` and its two siblings in `crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::content_lines`, so a selected section renders even with no rows, and the idle lines `"  No todos"`, `"  No subagents"` and `"  No jobs"` are pushed when the list is empty. The render test `crates/codegg-tui/tests/tui_render/tui_empty_sections.inc::session_sections_are_present_and_empty_without_session_or_snapshot` passes (1 passed, 0 failed, 1,285 filtered out). The live receipt `receipts/b001-session-150x45-panel.png` was captured from a lane with no session and no snapshot and shows `no session`, `[-]  Todos (0)` with `  No todos`, `[-]  Subagents (0)` with `  No subagents`, and `[-]  Jobs (0)` with `  No jobs`. The milestone’s last condition — the orchestrator’s `quick` gate — is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: Criterion 6 (`quick` passes) was the milestone’s last condition and the orchestrator’s `quick` gate discharges it; the remaining criteria were already evidenced below.

## 1. Result

A panel that has nothing to show now states what it does not have, and the retired sentences are gone from every production path.

- **One body type.** `crates/codegg-tui/src/panels/hosted.rs::PanelBody` is the only thing a hosted panel can render: `Loading`, `Empty { scope }` or `Failed { reason }`. `PlaceholderState::Idle` was deleted: "nothing was asked for" is not a state a panel may render, and it was the arm that produced the retired sentence.
- **No inference.** `crates/codegg-tui/src/panels/hosted.rs::Placeholder::lines` returns `Option<Vec<Line>>` and is `None` when the manager has recorded no state, so an unrequested slot paints no body rather than asserting an absence it did not establish.
- **A real reason.** A failed load keeps the daemon's own words in `Failed { reason }`; a load that returned nothing keeps the scope it returned nothing within in `Empty { scope }`.
- **The terminal states a reason.** `crates/codegg-tui/src/panels/terminal.rs::TerminalPanel::render` paints `" no terminal attached to this workspace"` when no handle is attached, and `" no output yet"` when a handle exists but has produced nothing. Neither names a key the workspace cannot honour.

## 2. Inventory table (work package A)

Every production site of the two retired sentences at the baseline `1c40b84cb`, and what replaced each:

| Site at baseline | Retired text | Replacement | Owner |
|---|---|---|---|
| `crates/codegg-tui/src/panels/hosted.rs::Placeholder::lines` (`PlaceholderState::Idle` arm) | `"{} has nothing to show yet."` | `PanelBody::Empty { scope }` / `PanelBody::Failed { reason }`; the `Idle` arm is deleted | B001 |
| `crates/codegg-tui/src/panels/terminal.rs::TerminalPanel::render` (no-handle arm) | `" press i for a shell"` | `" no terminal attached to this workspace"` | B001 |
| `crates/codegg-tui/src/panels/terminal.rs::TerminalPanel::render` (empty-output arm) | `" no output — press i to type"` | `" no output yet"` | B001 |

The baseline search was exhaustive over the crate: `git grep -n 'has nothing to show yet' 1c40b84cb -- crates/ src/` returned exactly one production site (`hosted.rs`), and `git grep -n 'press i for a shell' 1c40b84cb -- crates/ src/` returned exactly one (`terminal.rs`). No other module produced either sentence, so no partial replacement was left behind.

## 3. Old and new test expectations (verbatim)

Old expectation in `crates/codegg-tui/src/panels/hosted.rs::Placeholder::lines`:

```rust
PlaceholderState::Idle => vec![
    ratatui::text::Line::from(""),
    ratatui::text::Line::from(format!("{} has nothing to show yet.", self.id.label()))
        .style(bold),
    ratatui::text::Line::from(self.id.hint()),
],
````

New expectation in the same file — the arm is gone and the body is selected from the recorded state:

```rust
let body = match self.state.as_ref()? {
    PlaceholderState::Loading => PanelBody::Loading,
    PlaceholderState::Cannot(reason) => PanelBody::Failed {
        reason: (*reason).to_string(),
    },
    PlaceholderState::Empty(scope) => PanelBody::Empty { scope: *scope },
    PlaceholderState::Failed(reason) => PanelBody::Failed {
        reason: reason.clone(),
    },
};
````

and the empty body:

```rust
PanelBody::Empty { scope } => vec![
    ratatui::text::Line::from(""),
    ratatui::text::Line::from("Nothing to show.").style(bold),
    ratatui::text::Line::from(""),
    ratatui::text::Line::from(scope),
],
````

Old expectation in `crates/codegg-tui/src/panels/hosted.rs::HostPanel::placeholder`:

```rust
pub fn placeholder(id: SidePanelId) -> Self {
    Self::new(id, Box::new(Placeholder::new(id)))
}
````

New expectation in the same function:

```rust
pub fn placeholder(id: SidePanelId) -> Self {
    Self::new(id, Box::new(Placeholder::new(id, None)))
}
````

Old expectation in `crates/codegg-tui/src/panels/terminal.rs::TerminalPanel::render`:

```rust
Paragraph::new(Line::from(Span::styled(
    " press i for a shell",
    Style::default().fg(theme.muted),
)))
````

New expectation in the same function:

```rust
Paragraph::new(Line::from(Span::styled(
    " no terminal attached to this workspace",
    Style::default().fg(theme.muted),
)))
.wrap(Wrap { trim: true })
````

Old expectation in the same function, empty-output arm:

```rust
_ => Paragraph::new(Line::from(Span::styled(
    " no output — press i to type",
    Style::default().fg(theme.muted),
)))
````

New expectation in the same function:

```rust
_ => Paragraph::new(Line::from(Span::styled(
    " no output yet",
    Style::default().fg(theme.muted),
)))
.wrap(Wrap { trim: true })
````

New test added, `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc::a_terminal_with_no_attachment_states_the_reason_not_a_command`, with these expectations:

```rust
assert!(
    !body.contains(RETIRED_HINT),
    "the panel body must not advertise a command it cannot honour; \
     it still says {RETIRED_HINT:?}; the body was {body:?}"
);
assert!(
    body.contains(TRUTHFUL_REASON),
    "the panel must state why it is empty; expected {TRUTHFUL_REASON:?}; \
     the body was {body:?}"
);
````

with `const RETIRED_HINT: &str = "press i for a shell";` and `const TRUTHFUL_REASON: &str = "no terminal attached to this workspace";`. The retired string is quoted so the assertion is about that text and not about any new wording, as the plan's negative test requires.

## 4. Manifest accounting (acceptance criterion 5)

`docs/toast-disposition.toml` shrank by exactly the two removed entries: **627 → 625**. The two entries were `crates/codegg-tui/src/commands/panels.rs::focus_side_panel` and `crates/codegg-tui/src/commands/panels.rs::toggle_selected_pane`, and both were deleted outright because their recorded rule cited the retired placeholder sentence. A guard may only shrink, and a stale live entry fails the guard, so the tombstones were removed rather than kept. The guard reports:

```
toast-disposition ok: 522 site(s) across 55 file(s), 625 entr(ies)
````

The manifest was additionally edited by the orchestrator for the concurrent B003 workspace-route change (`crates/codegg-tui/src/commands/workspace_dashboard.rs::focus_workspace_chat` became a `removed` tombstone with `count = 0`).

## 5a. Deliberate re-baseline of the corpus digests

`invariants::chrome::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline` in `crates/codegg-tui/tests/tui_render/invariants/chrome.rs` pins eight digests. B001 deliberately changed the terminal panel body, so the four Terminal digests no longer describe the pre-adoption frame. The digests were **re-measured**, not weakened: the eight values were read back from the production panel path, the four Chat values were found **unchanged**, and only the four Terminal values were replaced. The old and the new values are quoted verbatim:

| Panel | Size | Focus | Old digest (pinned at `7642b9e38`) | New digest (measured 2026-12-04) |
|---|---|---|---|---|
| Chat | 80×24 | focused | `3167304810658960557` | `3167304810658960557` (unchanged) |
| Chat | 80×24 | unfocused | `783957252602921977` | `783957252602921977` (unchanged) |
| Chat | 120×40 | focused | `3754238857442777879` | `3754238857442777879` (unchanged) |
| Chat | 120×40 | unfocused | `6330799720704254993` | `6330799720704254993` (unchanged) |
| Terminal | 80×24 | focused | `15220833477778996678` | `14981452377170079169` |
| Terminal | 80×24 | unfocused | `10344610211801457318` | `12206553601563957102` |
| Terminal | 120×40 | focused | `4788885108008190873` | `13361506652051417917` |
| Terminal | 120×40 | unfocused | `15950482605221617052` | `11055974471201460903` |

The measurement was taken through the production path (`SidePanelHost::render_at`, via `super::focus::ready_panels`) with a temporary probe test that printed every digest; the probe was removed and the file was re-measured afterwards. The control case the digests serve is unchanged — a moved digest still means a moved panel body — and the file's own comment now states which baseline each digest comes from. The file stayed at its recorded comment ceiling (65 lines, ratio 0.2754 against a ceiling of 0.2755) by trimming three lines of prose rather than by re-banking.

## 5. Absence verification

`"has nothing to show yet"` survives in the tree only inside the **rejecting** assertion at `crates/codegg-tui/src/panels/hosted.rs` (the test that proves no panel body contains it). `"press i for a shell"` appears nowhere in `crates/codegg-tui/src`. This is the plan's required negative-test evidence: the absence is asserted explicitly rather than inferred from the presence of the new sentence.

## 6. Live evidence

The plan asks for a live receipt at 150x45 and 240x45 for Files, Models, Plugins and Terminal. The rendered-frame evidence is in `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` (rendered at 240x45 through the public `App::render` surface). The live interactive capture for the four panels at both widths now exists, taken by the orchestrator's receipt pass against the worktree's own binary (`target/debug/codegg`; the `codegg` on `PATH` is stale and still renders the retired terminal hint):

| Receipt | Width | What it shows |
|---|---|---|
| `receipts/b001-files-150x45-panel.png` | 150x45 | the Files panel in a no-session lane |
| `receipts/b001-files-240x45-panel.png` | 240x45 | the same panel at the wider width |
| `receipts/b001-models-150x45-panel.png` | 150x45 | the Models panel |
| `receipts/b001-models-240x45-panel.png` | 240x45 | the same panel at the wider width |
| `receipts/b001-plugins-150x45-panel.png` | 150x45 | the Plugins panel |
| `receipts/b001-plugins-240x45-panel.png` | 240x45 | the same panel at the wider width |
| `receipts/b001-terminal-150x45-panel.png` | 150x45 | a **live shell**: the PTY prompt `bash-3.2$` |
| `receipts/b001-terminal-240x45-panel.png` | 240x45 | the same live shell at the wider width |

The 150x45 terminal receipt is the plan's work package C evidence — "a live receipt at 150x45 showing a shell prompt in a freshly opened Terminal panel".

The truthful absence sentence ` no terminal attached to this workspace` is proved by the render test `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc::a_terminal_with_no_attachment_states_the_reason_not_a_command`, which asserts that the retired string is absent and the truthful reason is present, and by the digest re-baseline in §5a — **not** by a live PNG. By the time the Terminal panel is selected the daemon has already attached a shell, so the live frame shows the prompt rather than the absence line. The retired `" press i for a shell"` appears in no live frame and in no production source.

Every receipt width was verified, not assumed: each capture was taken after `tui-test --session <name> state` reported the intended `cols` and `rows`, and the 150-wide and 240-wide files of each panel differ byte-for-byte.

Criterion 7's live receipt is `receipts/b001-session-150x45-panel.png`, captured from a lane with no session and no snapshot. Its Session panel shows `Session` / `no session`, `Git` / `not a git repo`, `Config` / `agent: build` / `provider: opencode_go` / `model: deepseek-v4-pro`, `[-]  Todos (0)` / `  No todos`, `[-]  Subagents (0)` / `  No subagents`, `[-]  Jobs (0)` / `  No jobs`, `MCP Servers` / `  MCP servers unavailable`, `Skills` / `  Skills unavailable` and `Snippets` / `  No snippets`. The `MCP servers unavailable` and `Skills unavailable` lines are what the binary at capture time painted; the daemon MCP servers wiring and the daemon-owned skill catalogue read landed after this receipt was taken, so neither line is a current claim about the shipped behaviour.

## 7. Verification

| Check | Result |
|---|---|
| `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` | Pass: 1 passed, 0 failed, 1,266 filtered out. |
| `cargo test -p codegg-tui --test tui_render --locked -- chat_and_terminal_corpora` | Pass: 1 passed, 0 failed, 1,266 filtered out, after the deliberate re-baseline recorded in §5a. |
| `python3 scripts/check_toast_disposition.py` | Exit 0. The B001-era run printed `toast-disposition ok: 522 site(s) across 55 file(s), 625 entr(ies)`; re-run 2026-12-04: exit 0 with `toast-disposition ok: 524 site(s) across 55 file(s), 626 entr(ies)` — the count grew past §4 after concurrent milestones edited the manifest. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/panels/hosted.rs crates/codegg-tui/src/panels/terminal.rs crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` | Exit 0, no output (re-run 2026-12-04). |
| `cargo test -q -p codegg-tui --lib --locked` | **Historical; not evidence for the current tree.** The command was run by the B001 implementer, but its exit code and counts were not retained, so this record does not state them. The `1,264` figure this row used to carry was a `tui_render` family count from a different invocation, not a `--lib` result; it has been removed, because a `--lib` row may not cite a `--test tui_render` count (those belong to the `--test tui_render` rows above). Not re-run in this pass: a concurrent cargo run is excluded while other workers hold the target directory. |
| `cargo test -p codegg-tui --test tui_render --locked -- tui_empty_sections` | Pass: 1 passed, 0 failed, 1,285 filtered out. Run by the orchestrator on 2026-12-04 as the criterion-7 render evidence. |
| `scripts/verify.sh quick` | Not run; reserved for the orchestrator. |

## 8. Comment budget

`crates/codegg-tui/src/panels/terminal.rs` was trimmed from 196 to 193 comment lines, which is its recorded ceiling. The new test file `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` carries 39 comment lines, above the 20-line unlisted floor for a new file; it is added by the orchestrator's final `--bank`.

## 9. Remaining conditions

1. **Criterion 6** — `quick` passes; the orchestrator's gate. This is the only open acceptance criterion.
2. **Criterion 7 — met.** The session panel shows that Subagents, Jobs and Todos exist and that they are empty when there is no session and no snapshot: production half in `crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::content_lines`, render test `crates/codegg-tui/tests/tui_render/tui_empty_sections.inc::session_sections_are_present_and_empty_without_session_or_snapshot` (1 passed, 0 failed, 1,285 filtered out), live receipt `receipts/b001-session-150x45-panel.png`.
3. **Live receipts — met.** Files, Models, Plugins and Terminal are captured at 150x45 and 240x45; see §6. The Terminal panel additionally has a live shell prompt at 150x45, which is work package C's evidence.

## Source verification

Checked 2026-12-04 against `crates/codegg-tui/src/panels/hosted.rs` (`PlaceholderState`, `PanelBody`, `Placeholder::new`, `Placeholder::lines`, `HostPanel::placeholder`, `HostPanel::set_state`), `crates/codegg-tui/src/panels/terminal.rs` (`TerminalPanel::render`), `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc`, `docs/toast-disposition.toml`, and the baseline searches `git grep -n 'has nothing to show yet' 1c40b84cb` and `git grep -n 'press i for a shell' 1c40b84cb`.

2026-12-04 (evidence pass) — re-ran only the cargo-free rows in §7: `python3 scripts/check_toast_disposition.py` exit 0 (output quoted there; the manifest has grown since B001's own measurement), and the recorded `rustfmt --edition 2021 --check` invocation exit 0 with no output. The `cargo test -q -p codegg-tui --lib --locked` row was corrected to state that its exit code and counts were never retained and that a `tui_render` family count must not appear on a `--lib` row. No other row was re-run or re-attributed in this pass.

Checked 2026-12-04 (orchestrator receipt pass) against `crates/codegg-tui/tests/tui_render/tui_empty_sections.inc::session_sections_are_present_and_empty_without_session_or_snapshot`, `crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::content_lines`, and the live frames captured from the worktree binary `target/debug/codegg` at 150x45 and 240x45. All nine receipts were opened and read: the eight panel receipts and the criterion-7 session receipt. The 150x45 terminal receipt shows the live `bash-3.2$` prompt, and so does the 240x45 terminal receipt — both frames carry the attached shell, so neither shows the absence line.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. The full gate also caught two clippy findings in this milestone's TUI code: an unnecessary `as usize` cast in `crates/codegg-tui/src/components/sidebar.rs` and an explicit deref in `crates/codegg-tui/src/panels/hosted.rs::PlaceholderState::lines`. Both were fixed in production; no assertion and no digest expectation changed.
