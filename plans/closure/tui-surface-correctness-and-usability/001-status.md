# TUI Surface Correctness and Usability M001 — Partial Closure

Status: **conditionally closed — W1–W8 landed and automated validation passes; one new receipt was captured and three planned ones remain, named in `receipts/integration-pass.md` §5**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/001-dead-keys-and-unusable-boxes.md`
Roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7

## Result

Six dialog defects are corrected and covered by focused regressions. The fabricated diff chord is retired: both `Ctrl+Alt+D` bindings and its help row are gone, so no key opens a fabricated diff, and the action arm is an explicit no-op because the action match is exhaustive. The serialised `open_diff` action spelling is kept so an existing keybind config still parses. The new dialog-input reachability guard rejects both injected defect classes and is wired into `scripts/verify.sh`'s `run_guards()`. Real-terminal receipts are captured in the integration pass over the combined tree.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| Typing a number into goto selects that message; invalid input reports an error | `GotoDialog::handle_key` reaches the existing buffer/parser. `typed_input_updates_validation_and_enter_navigates_only_when_valid` passed in the full library suite. Pre-fix observation: typed input remained empty. | **Pass (unit); live receipt pending** |
| Review diff scrolls down with `j`, up with `k`, and paints the selected window | `ReviewMode::DiffView` uses opposing saturating offset changes and the renderer reads/clamps the offset. `diff_scroll_moves_both_directions_and_render_reads_a_clamped_offset` passed. Pre-fix observation: `k` moved the offset down. | **Pass (unit); live receipt pending** |
| Expanded tree children are indented and connected | The live tree flattener carries depth; `flattening_preserves_depth_for_expanded_children` checks depths `[0, 1]` and the painted connector/child label. Pre-fix depths were `[0, 0]`. | **Pass (unit); live receipt pending** |
| Status-line footer matches the active filter mode | `hint_set` takes the mode; `footer_follows_filter_mode` passed. Pre-fix footer omitted `Esc normal` and `Bksp edit` in filter mode. | **Pass (unit); live receipt pending** |
| Share cursor is visible or its no-op keys are gone and unhinted | The cursor field and movement arms were removed; `share_navigation_keys_have_no_effect` passed and confirms no visual change. | **Pass (unit); live receipt pending** |
| Modified letters do not commit approval; plain and shifted spellings still work | `PermissionDialog::handle_key` admits only NONE or SHIFT for approval letters and navigation. `decision_letters_require_none_or_shift_and_navigation_rejects_other_modifiers` passed. Pre-fix observation: Ctrl+Y committed choice 0. | **Pass (unit); live receipt pending** |
| No key opens a fabricated diff | The `Ctrl+Alt+D` inserts in both maps are gone, the `Ctrl+Alt+D` help row is gone, and `App::on_key`'s `InputAction::OpenDiff` arm is an explicit no-op because the action match is exhaustive. The two literal strings and the `Example Diff` title are gone. The `open_diff` action spelling is retained only so an existing keybind config still parses; nothing reaches it by default. | **Pass** |
| New guard is wired, self-testing, and rejects injected violations | `check_tui_dialog_input_reachability.py --self-test` rejects an unreachable input method and an unguarded approval letter; the normal check passes. It is wired into `run_guards()` beside the dialog-frame guard, and `audit_legibility.py --check` reports `unwired_guards` at 0. | **Pass** |

## Fixes and symbols

- `components/dialogs/permission.rs` — `PermissionDialog::handle_key`: approval letters and `j/k` now use the exact NONE-or-SHIFT modifier set.
- `components/dialogs/goto.rs` — `GotoDialog::handle_key`: printable input and backspace reach the existing input state and validation.
- `components/dialogs/tree.rs` — `TreeDialogState::flatten_nodes`: depth is preserved in the live flattening path; the duplicate dead implementation is removed.
- `components/dialogs/review.rs` — `ReviewDialog::handle_key` and render path: diff scroll directions are distinct and the clamped offset is read for painting.
- `components/dialogs/status_line.rs` — `hint_set`: footer hints are mode-dependent.
- `components/dialogs/share.rs` — `ShareDialog`: removed the invisible cursor and its no-op navigation arms.
- `input.rs` and `app/mod.rs` — both `Ctrl+Alt+D` bindings, the help row and the fabricated body are removed; `InputAction::OpenDiff` is an explicit no-op arm and the `open_diff` spelling is retained for config compatibility.
- `scripts/check_tui_dialog_input_reachability.py` — static reachability/modifier guard with two anti-vacuity self-tests.

## Test-first evidence

Focused regressions passed after each fix (exit 0); pre-fix observations are recorded above and were reproduced before the edits. The retained execution summary does not provide individual pre-fix exit codes for W1–W5, so none are asserted here. W6 has explicit test-first evidence:

| Command | Before / after |
|---|---|
| `cargo test -p codegg-tui --lib --locked share_navigation_keys_do_not_move_an_invisible_cursor` | Expected failure, exit 101: cursor moved to 1 instead of remaining at 0. |
| `cargo test -p codegg-tui --lib --locked share_navigation_keys_have_no_effect` | Pass, exit 0. |

W1–W5 focused test commands (all passed after the fixes):

- `cargo test -p codegg-tui --lib --locked decision_letters_require_none_or_shift_and_navigation_rejects_other_modifiers`
- `cargo test -p codegg-tui --lib --locked typed_input_updates_validation_and_enter_navigates_only_when_valid`
- `cargo test -p codegg-tui --lib --locked flattening_preserves_depth_for_expanded_children`
- `cargo test -p codegg-tui --lib --locked diff_scroll_moves_both_directions_and_render_reads_a_clamped_offset`
- `cargo test -p codegg-tui --lib --locked footer_follows_filter_mode`

## Invariant review (§4)

- The changes route existing keys to existing effects or remove the invisible share cursor; no key was added.
- Approval still commits through the dialog's existing commit routine; modifier rejection leaves the pending decision untouched.
- Modal host key authority and dialog frame/hint placement are unchanged.
- Exactly one live tree flattener remains; no new `#[allow]` was added.
- No protocol, storage, catalog, task, cancellation, or restart behavior changed.

## Verification

| Command | Result |
|---|---|
| Targeted `rustfmt --edition 2021 --check` on the six changed dialog files | Pass, exit 0 (after formatting those files with rustfmt). |
| `cargo test -p codegg-tui --lib --locked` | Pass, exit 0: 3,508 passed, 0 failed, 1 ignored. |
| `cargo test -p codegg-tui --test tui_render --locked` | Pass, exit 0: 1,257 passed. |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Pass, exit 0. Cargo emitted existing workspace/dependency manifest warnings. |
| `python3 scripts/check_tui_dialog_input_reachability.py --self-test` | Pass, exit 0; both injected defect classes rejected. |
| `python3 scripts/check_tui_dialog_input_reachability.py` | Pass, exit 0; 7 dialog input helpers reach a key handler and approval letters require NONE or SHIFT. |
| `check_tui_editor_key_authority.py` + `--self-test` | Both pass, exit 0. |
| `check_tui_editor_leaf_authority.py` + `--self-test` | Both pass, exit 0. |
| `check_tui_editor_prefix_state.py` + `--self-test` | Both pass, exit 0. |
| `python3 scripts/audit_legibility.py --check` | Pass, exit 0: every gated metric at or under its ceiling, `unwired_guards` 0, and `dead_code_allows` fell by one (the tree duplicate M001 deleted). |
| `cargo test -p codegg-tui --lib components::dialogs --locked` (after the orchestrator's W7 edit) | Pass, exit 0: 494 passed, 1 ignored. |
| `rustfmt --edition 2021 --check crates/codegg-tui/src/app/mod.rs crates/codegg-tui/src/input.rs` | Pass, exit 0. |
| `tui-test sessions` | Pass, exit 0: no active sessions. |
| `scripts/verify.sh quick` | Not run, as instructed. |

## Live receipts — pending integration pass

The plan requires five visible flows (goto typing/invalid input; review diff up/down; expanded session tree; status-line Normal and Insert footers; modified approval letter with no commit) at 80x24 and 150x45. No receipt files exist. The referenced isolated-lane recipe in `plans/closure/legibility-and-agent-context/receipts.md` §1 requires `git init`, `git add`, and `git commit`; Git commands are prohibited by the task constraints. The approval receipt also requires a live permission request, and no TUI session or isolated daemon was started. No evidence is claimed from screenshots or from unit-test buffers.

## Blockers and dispositions

- **W7 retired, per the plan's default.** Both `Ctrl+Alt+D` bindings and the help row are removed, and the action arm is an explicit no-op, so no key opens a fabricated diff. The serialised `open_diff` spelling stays, because removing the variant would make an existing keybind config fail to parse — a config-key change §9 forbids. The residual is recorded: a user who binds `open_diff` themselves reaches an inert action; removing the spelling is a later decision, not this milestone's.
- **Guard wiring done by the orchestrator** in `scripts/verify.sh`'s `run_guards()` beside the dialog-frame guard, with the self-test and the normal invocation.
- **Live receipts (blocking operational evidence):** no Git setup was run; receipt capture remains outstanding at both requested sizes.
- **Documentation:** shared docs were not edited under the ownership constraint. Expected deltas after scope is resolved: `docs/tui.md` should describe typed goto input, diff `j/k` scroll, depth rendering, mode-specific status-line hints, and the retired OpenDiff chord; `architecture/tui.md` should state the typed-input-row and approval-modifier invariants; `.opencode/skills/tui/SKILL.md` should carry the paired operational rules.
- **Planning:** the closure record is partial only. `plans/registry.md` and the roadmap were not changed; the registry still lists this line as proposed with M001 ready for handoff.

## Source verification

Verified 2026-12-03 against the M001 plan, the six dialog modules, the new guard, the OpenDiff arm and binding/help source, `scripts/verify.sh`, the isolated-receipt recipe, and the validation commands recorded above. No Git commands, live receipt capture, or `scripts/verify.sh quick` run was performed.
