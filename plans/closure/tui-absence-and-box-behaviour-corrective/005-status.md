# TUI Absence and Box Behaviour Milestone B005 — Closure Status

Status: **closed** — the render-lane condition is discharged. On current source both previously red assertions pass: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` exits 0 with 1 passed, and `cargo test -p codegg-tui --test tui_render --locked -- invariants` exits 0 with 41 passed, the chrome digest control case included. Neither failure reproduces, and no digest or body expectation was changed to get there. The one remaining condition — `scripts/verify.sh quick` (§13 criterion 5), the orchestrator’s gate — is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/tui-absence-and-box-behaviour-corrective/005-help-pager-keys.md`

Repository state: uncommitted working-tree changes. This record does not claim a commit or a green workspace gate.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: **conditionally closed** — the render-lane condition is discharged. On current source both previously red assertions pass: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` exits 0 with 1 passed, and `cargo test -p codegg-tui --test tui_render --locked -- invariants` exits 0 with 41 passed, the chrome digest control case included. Neither failure reproduces, and no digest or body expectation was changed to get there. The one remaining condition is `scripts/verify.sh quick` (§13 criterion 5), the orchestrator's gate, which was not run.

New text:
> Status: **closed** — the render-lane condition is discharged. On current source both previously red assertions pass: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` exits 0 with 1 passed, and `cargo test -p codegg-tui --test tui_render --locked -- invariants` exits 0 with 41 passed, the chrome digest control case included. Neither failure reproduces, and no digest or body expectation was changed to get there. The one remaining condition — `scripts/verify.sh quick` (§13 criterion 5), the orchestrator’s gate — is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: §13 criterion 5 was the one remaining condition and the orchestrator’s `quick` gate discharges it.

### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: **conditionally closed** — the render-lane condition is discharged. On current source both previously red assertions pass: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` exits 0 with 1 passed, and `cargo test -p codegg-tui --test tui_render --locked -- invariants` exits 0 with 41 passed, the chrome digest control case included. Neither failure reproduces, and no digest or body expectation was changed to get there. The one remaining condition is `scripts/verify.sh quick` (§13 criterion 5), the orchestrator's gate, which was not run.

New text:
> Status: **closed** — the render-lane condition is discharged. On current source both previously red assertions pass: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` exits 0 with 1 passed, and `cargo test -p codegg-tui --test tui_render --locked -- invariants` exits 0 with 41 passed, the chrome digest control case included. Neither failure reproduces, and no digest or body expectation was changed to get there. The one remaining condition — `scripts/verify.sh quick` (§13 criterion 5), the orchestrator’s gate — is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The gate uses `scripts/verify.sh::run_quick`, and `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc::tui_terminal_absence` records the render assertion passing.

## 1. Result

`HelpDialog` now maps exact Ctrl+U and Ctrl+D key events to the existing `scroll_by` helper with the existing `PAGE_STEP` (10 rows), matching PageUp/PageDown. Both keys remain paging actions while filtering; neither enters a query. No shared pager was extracted.

The previous test pinned only that Ctrl+D did not type into the query. It now also asserts paging for both control keys, endpoint clamping, and rendered top/bottom rows.

## 2. Old and new test expectations (verbatim)

Old expectation retained from `control_modified_keys_do_not_pollute_the_query`:

```rust
assert_eq!(d.query(), "", "Ctrl+D must not be typed into the filter");
```

New paging expectations added to that test:

```rust
assert_eq!(
    d.scroll_offset(),
    PAGE_STEP as usize,
    "Ctrl+D must page forward"
);
assert_eq!(d.query(), "", "Ctrl+D must not be typed into the filter");

assert_eq!(d.scroll_offset(), 0, "Ctrl+U must page backward");
assert_eq!(d.query(), "", "Ctrl+U must not be typed into the filter");
```

The clamp test additionally expects `"repeated Ctrl+U clamps at the first row"` and `"repeated Ctrl+D clamps at the last row"`. The render test checks that the initial frame includes the first row and repeated Ctrl+D reaches the last row.

## 3. Live evidence

A standalone CodeGG TUI was exercised at 150×45 with `/help` open and its longer-than-page key list visible:

- `plans/closure/tui-absence-and-box-behaviour-corrective/receipts/b005-150x45-ctrl-d.png` — later help rows are visible after Ctrl+D.
- `plans/closure/tui-absence-and-box-behaviour-corrective/receipts/b005-150x45-ctrl-u.png` — the initial rows are visible again after Ctrl+U.

The fixed `PAGE_STEP = 10` is row-based, not derived from terminal height; a short terminal therefore still advances by the same ten rows.

## 4. Verification

| Check | Result |
|---|---|
| `cargo test -q -p codegg-tui --lib --locked` | Pass: 3,579 passed, 0 failed, 1 ignored. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/components/dialogs/help.rs` | Pass. |
| `python3 scripts/check_tui_composer_key_authority.py` | Pass. |
| `cargo test -p codegg-tui --test tui_render --locked` (previous recorded run) | Ran 1,264 tests; two failures outside the help pager: `invariants::chrome::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline` (Terminal 80×24 hash mismatch, `crates/codegg-tui/tests/tui_render/invariants/chrome.rs:208`) and `tui_terminal_absence::a_terminal_with_no_attachment_states_the_reason_not_a_command` (`crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc:162`). The failure’s complete rendered buffer was not captured in this pass. |
| `cargo test --quiet -p codegg-tui --test tui_render --locked invariants::chrome::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline -- --exact` | Failed before test execution (exit 101). Output included `error[E0616]` for private `NodeId.0` at `src/browser/tools.rs:289` and `src/tool/../browser/tools.rs:289`; `error[E0063]` for missing `browser` at `src/tool/mod.rs:1721,1782`; summary: `error: could not compile codegg (lib) due to 4 previous errors`. |
| `cargo test --quiet -p codegg-tui --test tui_render --locked tui_terminal_absence::a_terminal_with_no_attachment_states_the_reason_not_a_command -- --exact` | Earlier attempt: failed before test execution (exit 101) with the compiler diagnostics above; no rendered body was observed. |
| Fresh current-source `cargo test --quiet -p codegg-tui --test tui_render --locked tui_terminal_absence::a_terminal_with_no_attachment_states_the_reason_not_a_command -- --exact` | Failed before test execution (exit 101): `E0616` for private `NodeId.0` at `src/browser/tools.rs:390` and `src/tool/../browser/tools.rs:390`; `E0063` for missing `browser` at `src/tool/mod.rs:1725,1786`. |
| `scripts/verify.sh quick` | Not run; reserved for the orchestrator. |

### Render-lane re-run on current source (2026-12-04)

| Command | Exit | Output |
|---|---|---|
| `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` | 0 | `1 passed; 0 failed; 0 ignored; 0 measured; 1273 filtered out`. The assertion that reads the rightmost panel column now finds the reason and not the retired hint. |
| `cargo test -p codegg-tui --test tui_render --locked -- invariants` | 0 | `41 passed; 0 failed; 0 ignored; 0 measured; 1235 filtered out`, including `invariants::chrome::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline`. |
| `python3 scripts/check_comment_budget.py` | 1 | Findings remain in files this pass did not touch; `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` is no longer among them. |

Final re-run after further concurrent landings, same tree: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` exit 0 with `1 passed … 1275 filtered out`; `cargo test -p codegg-tui --test tui_render --locked -- invariants` exit 0 with `41 passed … 1235 filtered out`; and `python3 scripts/check_comment_budget.py` exit 0 with no findings, because the concurrent files that were red earlier were trimmed by their owners in the meantime. No file this pass owns was changed between the two runs except comment trimming.

Neither recorded failure reproduces on the current tree. The only change this pass made to `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` was comment trimming — 39 comment lines to 13, below the 20-line unlisted floor — with both assertion strings (`RETIRED_HINT`, `TRUTHFUL_REASON`) and both assertion bodies kept verbatim; `rustfmt --edition 2021 --check` on the file exits 0.

## 5. Remaining condition

B005 is **conditionally closed**. The render lane is green: both previously red assertions pass on current source (§4), so neither was a stale expectation that needed re-baselining and neither is a production regression that survives. The absence assertion reads `crates/codegg-tui/src/panels/terminal.rs::TerminalPanel::render`, whose no-attachment arm still paints `" no terminal attached to this workspace"`, and the digest control case in `crates/codegg-tui/tests/tui_render/invariants/chrome.rs::chat_and_terminal_corpora_stay_byte_identical_to_the_pre_adoption_baseline` matches all eight recorded frames. No assertion, digest or production file was changed to reach that state.

The one open condition is `scripts/verify.sh quick` (§13 criterion 5). Not run here; the orchestrator owns it.

## Source verification

Checked 2026-12-04 against `crates/codegg-tui/src/components/dialogs/help.rs` (`PAGE_STEP`, `scroll_by`, `HelpDialog::handle_key`, and the control-key/clamp/render tests), the two 150×45 receipts listed above, and the recorded validation results for this worktree. This pass also inspected the current terminal absence literal and attempted the focused render tests; the fresh Terminal-absence rerun failed before execution on concurrent root-crate compile errors at `src/browser/tools.rs:390` and `src/tool/mod.rs:1725,1786`. No hash or absence expectation was changed.

2026-12-04 (render-lane pass) — re-ran both previously red assertions on current source: `cargo test -p codegg-tui --test tui_render --locked -- tui_terminal_absence` (exit 0, 1 passed) and `cargo test -p codegg-tui --test tui_render --locked -- invariants` (exit 0, 41 passed). Trimmed only the comments in `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc` (39 to 13 comment lines) and kept both assertion strings and bodies verbatim; `rustfmt --edition 2021 --check` on that file exits 0. `python3 scripts/check_comment_budget.py` exits 1 on files this pass did not touch. No production file, digest or expectation was changed.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. 
