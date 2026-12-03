# TUI Surface Correctness and Usability Milestone M006 — Closure

Status: **complete — every §13 criterion is implemented and pinned by a search, a guard or a measured reduction**

Source roadmap: `plans/subsystems/tui-surface-correctness-and-usability-roadmap.md` §7
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/006-dead-code-and-allow-hygiene.md`
Repository baseline: `06c339673`

## Result

The crate's dead surface is gone rather than annotated, and the annotations that hid it went with it. No `#[allow(...)]` and no `#[expect(...)]` was added anywhere; the milestone only removed them.

Smallest statement of the win, and the one that justifies the milestone's existence: `App::handle_dialog_key_legacy` was **558 lines of an app-side dialog router compiled out behind `cfg(any())`**, documented in its own doc comment as intentionally unreachable. It was the *only* caller of `App::toggle_show_archived` and `App::fork_tree_session`, so the compiler could not report either of them — the item it would have reported on did not exist. A `#[allow(dead_code)]` on each of them completed the silence. Deleting the router and then the two callers is a chain the plan's §4.7 predicted.

## Requirement-to-evidence matrix (§13)

| §13 criterion | Evidence | Verdict |
|---|---|---|
| Every deleted item has a recorded workspace-wide search showing no caller | The searches below. Every item is either zero hits after its own caller went, or the hits are a *different*, live symbol of the same name, named explicitly. | **Met** |
| No redundant unused-import annotation remains in the crate | Thirteen `#[allow(unused_imports)]` attributes removed from `runtime/command_dispatch.rs`; the crate compiles with no unused-import warning, so every import they covered is used. `scripts/check_tui_unused_import_allowance.py` reports 255 sources clean. | **Met** |
| The genuinely unused import is gone | `use std::process::Command` and its attribute removed from `app/mod.rs`; the module's one real use is fully qualified (`std::process::Command::new`, `app/mod.rs:8306`). | **Met** |
| The feature-gated annotations remain, or are narrowed, with the reason recorded | Neither: they were **stale**, not load-bearing. The two fields live in a `#[cfg(feature = "image")]` struct, so the attributes could only ever fire in a build that compiles the struct — and that build is clean without them. Both were deleted and both feature builds verified (below). | **Met — by deletion, with the measurement that justified it** |
| The legibility baseline's dead-annotation ceiling has fallen, and no ceiling was raised | `dead_code_allows` 214 → 163. The full bank diff is in §The bank. | **Met** |
| The new guard is wired, self-testing, and fails on an injected annotation | `scripts/check_tui_unused_import_allowance.py`: seven self-test fixtures, wired into `run_guards()` and CI. Its non-vacuity receipt: run against the committed `command_dispatch.rs` it reported the 13 allowances that have since been removed. | **Met** |
| The crate's test suites and the quick gate pass unchanged | `cargo test -p codegg-tui --lib` 3552 passed / 0 failed / 1 ignored, and `--test tui_render` 1263 passed — both the same counts as before the deletions, so no test was lost. `scripts/verify.sh quick` green. | **Met** |

## The deletions and their searches

Each search is a workspace-wide `grep` over every `.rs` file, excluding `target/`. The count in the third column is what the search returns *now*, after the deletion; the fourth column says what it returned before and why the deletion was safe.

| Item | Search | Hits now | Callers before, and what happened |
|---|---|---|---|
| `App::handle_dialog_key_legacy` (558 lines) | `handle_dialog_key_legacy` | 0 | 0. Compiled out behind `cfg(any())`; its doc comment said so. |
| `App::active_dialog_type` | `active_dialog_type` | 32 | 0 for the `App` wrapper. All 32 remaining hits are `FocusManager::active_dialog_type`, which is live and is what every production caller already used. |
| `App::toggle_show_archived` | `toggle_show_archived` | 2 | 1, at `app/mod.rs:5194`, inside the deleted router. Both remaining hits are `SessionDialog::toggle_show_archived` (its definition and the component's own `h` arm at `components/dialogs/session.rs:1190`), which is the live path. |
| `App::fork_tree_session` | `fork_tree_session` | 0 | 1, at `app/mod.rs:5219`, inside the deleted router. |
| `App::delete_selected_session` | `delete_selected_session` | 0 | 0. The live delete is `enqueue_tui_command(TuiCommand::DeleteSession)` at `app/input.rs:281`. |
| `App::archive_selected_session` | `archive_selected_session` | 0 | 0. The live archive is `app/input.rs:291`. |
| `App::fork_selected_session` | `fork_selected_session` | 0 | 0. `TuiCommand::ForkSession` stays reachable from the session dialog (`components/dialogs/session.rs:1139`). |
| `TreeDialogState::fork_selected` | `fork_selected` | 0 | 1, its definition; its only caller was `App::fork_tree_session`. |
| `commands::workspace_dashboard::sync_dashboard_dialog` | `sync_dashboard_dialog` | 0 | 0. An empty compatibility shim whose body was `{}`. |
| `App::get_message_content_for_search` | `get_message_content_for_search` | 2 | 1 production definition + 1 test call. The definition moved **into the test module** beside its caller; the annotated production copy is gone and the assertion is unchanged. |
| `tests/.../invariants/baseline.rs::unbound_chat` | `unbound_chat` | 0 | 0, and nothing called it. Deleted with the `ChatState` import it alone used. |
| `RestoreDiagnostic::truncated_message` | `truncated_message` | 0 | 0. Deleted with the empty `impl RestoreDiagnostic {}` it left behind. |
| 13 × `#[allow(unused_imports)]` | `allow(unused_imports)` in `runtime/command_dispatch.rs` | 0 | Every covered symbol is a dispatch-match arm; the crate compiles clean without the attributes. |
| 4 × `#[allow(dead_code)]` on the image viewer's fields | `allow(dead_code)` in `components/image.rs` | 0 | The fields are read and mutated by the `image` build; both builds are clean without them. |
| 13 test-only handler blocks | the toast manifest's per-site counts | — | Each was `#[cfg(test)]` + `#[allow(dead_code)]` duplicating a live path. The toast guard proved independently that their toasts vanished, which is why the manifest lost the sites. |

## The guard

`scripts/check_tui_unused_import_allowance.py` refuses two attribute shapes over `crates/codegg-tui/{src,tests}`:

- an `allow`/`expect` for an unused item, in any of its spellings including `cfg_attr`;
- `cfg(any())`, which is never true and therefore compiles an item out.

It reads a Rust-aware mask, so the same text inside a comment or a string is not a finding, and `cfg(any(target_os = "linux"))` — a real platform condition — is not mistaken for a disabled item. Dead-code allowances are deliberately out of scope: the legibility ratchet counts them.

```
$ python3 scripts/check_tui_unused_import_allowance.py --self-test
PASS: suppression fixtures rejected, comment and platform fixtures accepted
$ python3 scripts/check_tui_unused_import_allowance.py
PASS: 255 TUI sources carry no unused-item allowance and no disabled item
```

Non-vacuity — the same check run against the committed `command_dispatch.rs` before the attributes were removed:

```
findings against HEAD: 13
HEAD:command_dispatch.rs:14: an allowance or expectation for an unused item: allow(unused_imports)
```

It is wired into `run_guards()` in `scripts/verify.sh` and into CI. The CI subset of quick invariant still holds: `diff` between the guard lists prints only quick-only lines and no line that is in CI but not in quick.

## The bank

`python3 scripts/audit_legibility.py --bank` is the only writer; it ran once over the finished deletions.

| Metric | Before | After |
|---|---|---|
| `dead_code_allows` (max) | 214 | **163** |
| `history_narration_lines` (max) | 1020 | **964** |
| `comment_artifact_lines` (max) | 197 | 197 |
| `rust_files_scanned` (min, a coverage floor) | 1581 | 1582 |
| `comment_lines` (recorded, not gated) | 143074 | 142636 |
| `skill_bytes` (recorded, not gated) | 312526 | 312444 |

No max-direction ceiling rose. `rust_files_scanned` is a **minimum**-direction floor and rose by one file, which is the coverage direction; the bank prints that as a warning for review rather than a failure, and the review accepts it. The 51 dead-annotation reductions are the annotations whose items were deleted, plus the stale ones the measurements above proved stale.

## Tests, and the gates that caught what the deletions broke

| Command | Result |
|---|---|
| `cargo test -p codegg-tui --lib --locked` | 3552 passed, 0 failed, 1 ignored |
| `cargo test -p codegg-tui --test tui_render --locked` | 1263 passed, 0 failed |
| `cargo check -p codegg-tui --lib --locked --features image` | clean |
| `cargo check -p codegg-tui --all-targets --locked` | clean, no unused warning |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `scripts/verify.sh quick` | green |

Deleting that much code exposed four defects that a plain `cargo check` does not report, and each was fixed rather than silenced:

- three files left unformatted by earlier milestones (`file_diff.rs`, `commands/plugins.rs`, `commands/project_picker.rs`) — `quick`'s rustfmt step refused them;
- `empty line after doc comment` on `App::is_ws_attach_transport`, where a deleted neighbour left a doc comment detached from its item;
- `items after a test module` twice, in `commands/goals.rs` and `commands/project_picker.rs`, where a `#[cfg(test)] mod` sat above live items. Both modules moved to end of file.

The comment budget also had to absorb the deletions: removing code raises a file's comment-to-code ratio, so nine files and the corpus were trimmed back under their banked ratios by removing restatements and history narration. No ceiling was raised to do it, and `docs/comment-budget.toml` was not edited by hand.

## Items left alone, and why

- **`GitSidebarState`'s impl-level `#[allow(dead_code)]`.** `begin_refresh` and `apply_refresh` have test callers only; `apply_refresh_error` has a production caller. Moving the annotation onto the two test-only methods would *add* an annotation to each, which §4 forbids outright, and deleting the methods would delete the tests that assert their behaviour. It stays, with this reason recorded, which is the outcome §4's test-only clause allows.
- **Argument-count allowances.** Load-bearing on functions that mirror a completion's shape; the plan puts them out of scope as a refactor.
- **Dead code outside the crate.** Out of scope.
- **`FocusManager::active_dialog_type` and `SessionDialog::toggle_show_archived`.** Live, and the reason the identically named `App` wrappers were redundant rather than load-bearing.

## Recorded risks

- **The tree-dialog's fork key has no live path.** The deleted router was its only caller. `TuiCommand::ForkSession` still reaches the daemon from the session dialog, and `docs/tui.md` never advertised a fork key in the tree box, so no documented capability was lost — but a user who expected `f` there will find nothing. Restoring it would be a new key binding, which is a capability change rather than hygiene, and this milestone changes no runtime behaviour by design.
- **The session dialog's `h` key survives** through the component, not through the app, which is why deleting the `App` duplicate changed nothing.
- **`get_message_content_for_search` is now test-only by construction.** It sits in a `#[cfg(test)]` module, so it cannot drift back into the production surface.

## Invariant review

- **No new annotation.** Zero added. Two existing ones were deleted rather than narrowed because the measurement proved they could never fire; the one retained suppression is named above with its reason.
- **The baseline moved downward only.** Every max-direction metric fell or stayed level; the one rise is a min-direction coverage floor.
- **A deleted item is proved dead first.** Each has a workspace-wide search recorded above, and where a same-named live symbol exists the record distinguishes them.
- **A test-only helper is not silently promoted.** The one helper a surviving test needed moved into the test module; nothing was made `pub`.
- **The guard list did not shrink.** One guard was added; none was removed, narrowed or ignored.
- **No runtime behaviour change.** Every deleted item was unreachable by definition or by configuration; the two feature builds and the two suites are the evidence.
- **No wire, storage, catalog, protocol or daemon change.**

## Roadmap and registry dispositions

`plans/registry.md` and the roadmap's M006 row move to **complete**, and the workstream's line records M001, M002, M004–M008 complete with M003 blocked on the research containment stop its own record holds.

## Source verification

Verified 2026-12-03 against M006 §§3–16, the working tree at the milestone's commits, `docs/legibility-baseline.toml` after its only writer ran, `docs/toast-disposition.toml` after the stale-site removal, and `scripts/check_tui_unused_import_allowance.py` with its self-test and its HEAD comparison. The counts in this record were measured on this tree: `cargo test`, `cargo check`, `cargo clippy`, `scripts/verify.sh quick`, `scripts/audit_legibility.py`, `scripts/check_comment_budget.py`, `scripts/check_toast_disposition.py`, `scripts/check_test_assertion_quality.py`, `scripts/check_test_duplication.py` and `scripts/check_writer_disposition.py`. No count that `architecture/overview.md` owns is restated here.
