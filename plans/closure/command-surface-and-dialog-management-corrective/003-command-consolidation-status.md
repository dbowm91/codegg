# Command Surface and Dialog Management M003 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/command-surface-and-dialog-management-corrective/003-command-consolidation.md`
Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M003
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. Executive finding

Sixteen command spellings are gone, and the work that was behind them survives
as a **form** of one of two parents.

The catalog now carries **82** identities at version **20**. Ten identities
were replaced by two:

- `/edit` — a bare placeholder plus the forms `undo`, `reapply` and
  `checkpoints`;
- `/tool` — a bare placeholder plus the forms `backends` and `contracts`.

The **bare** form prints its verbs and performs no effect. A parent that
performed an effect would have to pick one, and the pick would be invisible to
the owner; a menu that says what it holds is the honest form. The catalog's
own test asserts that the parents authorize nothing themselves (`/tool`'s
capability is `None`; each `/edit` verb carries its own per-form
authorization).

The retired **spellings** are recorded, not merely deleted:
`docs/command-retirements.toml` carries one entry per spelling with the
milestone that retired it, and `docs/command-hyphen-allowlist.toml` lost the
rows that named the now-folded operations. The retired **identities** are the
catalog's business, and its test asserts that the ten are unreachable **by
any name** — so a spelling that returns under a new alias fails the build
rather than quietly restoring a command.

**A decided removal is recorded as a decided removal.** `/task-del` retired
outright, taking its only-producer plumbing (`TuiCommand::DeleteTask`,
`start_delete_task`) with it and removing the last surface path to
`CoreResponse::ScheduleDeleted`. The durable-schedule delete therefore leaves
the product. The plan's §14 records this as a decided loss under the owner's
D6 decision, not as a claim that nothing was lost.

**`/thinking` is the one retirement whose effect reaches a renderer.** It
toggled `ui_state.show_thinking`, which gates the rendering of **expanded**
reasoning bodies, and every reasoning block starts collapsed. The command is
gone; the display option is not, and it is now written as `true` at every
construction site, so the gate is open and the blocks still expand when the
owner expands them. What was retired is the **gesture**, not the rendering.

## 2. Requirement-to-evidence matrix

| Criterion | Evidence | Result |
|---|---|---|
| Ten identities are unreachable by any name | `the_ten_consolidated_identities_are_retired` (`crates/codegg-core/src/command_catalog.rs`) | met |
| The two parents authorize nothing themselves and each verb carries its own | the catalog's parent-authorization test (same file) | met |
| Every retired spelling is recorded with its milestone | `docs/command-retirements.toml` — 16 entries for `command-surface-and-dialog-management-corrective/M003` | met |
| The hyphen allowlist no longer names the folded operations | `git diff docs/command-hyphen-allowlist.toml` — 6 rows removed | met |
| The daemon catalog and the TUI command surface are the same set | `python3 scripts/check_command_catalog_ownership.py` — exit 0 | met |
| The catalog version moved once, and no other milestone is in flight with it | `crates/codegg-core/src/command_catalog.rs` — `version: 20` | met |
| The count is recorded where the count lives | `architecture/command.md` — 82 identities, 148 argument forms, 77 `BuiltinSlashAction` variants | met |

## 3. Production implementation evidence

- **One version, one bump.** M003 and M007 both needed a catalog bump and
  they serialised: M003 retired ten identities and added two parents, and
  M007 added `/statusline`, so the catalog moved 18 → 20 in one window rather
  than two conflicting bumps.
- **The retired set is recorded in the manifest the guard reads.** The
  manifest is the authority for *spellings*; the catalog test is the authority
  for *identities*. Neither alone would do: a manifest without a catalog test
  lets an alias restore the command, and a catalog test without a manifest
  makes the removal invisible to a reader.
- **The plan said five allowlist rows; six were removed.** The sixth was
  `/task-del`, whose recorded reason was *not one command family* rather than
  *no parent command* — the same retirement, described differently. The
  removal is correct and the plan's count was not.

## 4. Verification run

- `cargo test -q -p codegg-tui --lib` — 3471 passed, 0 failed, 1 ignored.
- `python3 scripts/check_command_catalog_ownership.py` — exit 0.
- `cargo test -q -p codegg-core` — green (the catalog's own retirement test).
- `scripts/verify.sh full` — exit 100. The guard phase, the clippy gate and the
  trusted sandbox-helper build passed. The whole-workspace nextest sweep under the
  `ci` profile ran `18294 tests: 18294 passed, 0 failed, 12 skipped`. The bounded feature pass ran `5503 tests: 5497 passed, 6 failed, 5 skipped` when it was
  re-run to completion, and every one of its `6` failures is the pre-existing
  `lsp_completion_trajectory` red that the baseline `0dd6274e0` reproduces exactly
  (the findings below carry the evidence). The exit code is stated as it is rather than
  rounded to a claim this line did not earn.
- `scripts/verify.sh quick` — exit 0.

## 5. Residuals

- The durable-schedule delete is **gone from the product** by decision D6. This
  record states the loss rather than claiming no capability was lost.
- `/agents` still **selects**. D5 decided that it should manage instead, but
  that change belongs to M004, which is blocked on ADR-0078. *(Resolved
  2026-12-02: the owner accepted ADR-0078 and M004 landed — `/agents` manages and
  no longer selects. See `004-agents-management-surface-status.md`.)*

### Findings the line's sweep named

The whole-workspace sweep reaches past this milestone's own surface, so it
names four findings that are not this line's to fix. They are classified
here rather than folded in; the measured counts and the raw logs are in
[`receipts/verification-evidence.md`](receipts/verification-evidence.md).

- **`codegg-client::gui_client child_exit_before_readiness_returns_a_typed_startup_error`
  — pre-existing and flaky.** It fails identically at the baseline `0dd6274e0`
  in a detached worktree with its own target directory — 9 tests run, 8
  passed, 1 failed, and the one is this test — and `crates/codegg-client`
  carries no diff in this line. It then passed **12 of 12** repeat runs with
  the variant the fixture wants (`ChildExited("exit status exit status: 17")`),
  and it passed in the final whole-workspace sweep, so the red is a
  load-sensitive race in that fixture rather than a change here. It belongs to
  the `codegg-client` line and is **not** folded in.
- **`codegg::lsp_test_support lsp_completion_trajectory` — six tests, pre-existing
  and local-only.** They fail in the bounded feature pass and nowhere else:
  the whole-workspace sweep under the `ci` profile is clean, because that
  target is `required-features = ["lsp-test-support"]` (`Cargo.toml:408`) and
  CI never builds it. The baseline `0dd6274e0`, run in a detached worktree
  with its own target directory, reproduces the **identical six** — 12 tests
  run, 6 passed, 6 failed — against this tree's feature pass re-run to
  completion: 5503 tests run, 5497 passed, 6 failed, 5 skipped. No file in the
  LSP path carries a diff in this line: `git diff 0dd6274e0 -- crates/egglsp/
  crates/egglsp-test-server/ src/core/daemon_lsp.rs src/core/daemon_lsp_completion.rs
  tests/lsp_test_support/` is empty. **Not** folded in.
- **`tui_render::nested_runtime_command_dispatch::worktree_command_routes_without_waiting_on_a_runtime_handle`
  — a stale assertion, repaired out of scope.** It asserted the retired
  `/worktree` deep link, which `0c247005d` removed under an owner decision on
  the worktree-picker line; the fixture was never updated and fails identically
  at the baseline — `test result: FAILED. 0 passed; 1 failed`, panicking at
  `nested_runtime_command_dispatch.inc:156` with "/worktree must open the
  Workspace dashboard". The fixture now asserts the **current** contract — bare
  `/worktree` opens its own picker, the Workspace dashboard is absent, the
  route is not `Route::Workspace`, the list read is issued as a task, no toast,
  command mode exited — which is six assertions against the two it had.
- **`/worktree <name>` typed at the prompt never reaches the switch path** —
  pre-existing and out of scope. `App::slash_candidate_nodes` keeps "the last
  valid menu visible" when the filter matches no child, so Enter completes the
  highlighted `new` child and rewrites the typed line to `/worktree new`; the
  typed name never reaches `commands::worktree_picker::dispatch`. Observed
  directly: the prompt reads `/worktree no-such-worktree` before Enter, and
  after Enter the prompt is cleared, `command_mode` is false, `dialog` is
  `None`, no toast is raised and `pending_selector` is `None`. The completion
  path carries no diff in this line and the argument-source contract belongs to
  the worktree-picker line and ADR-0077. This line neither fixes it nor
  enshrines it: the repaired fixture drives **bare** `/worktree`.
- **This milestone's own count assertion was wrong and is corrected.** The
  catalog's level-zero test was left at `81`; the catalog holds **82**
  identities. The arithmetic is the catalog's own: `89` at the baseline, less
  the **ten** command identities M003 retired (sixteen spellings), plus the two
  parents it added (`/edit`, `/tool`), plus `/statusline` from M007 — `89 - 10
  + 3 = 82`. The count and the history now live in the comment beside the
  assertion, so the count moves with the catalog instead of hiding behind a
  second source of truth.
