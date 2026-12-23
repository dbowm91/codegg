# Verification Evidence — Command Surface and Dialog Management Corrective

Baseline reviewed: `0dd6274e0` (2026-12-01)
Line status: M001–M007 **closed**. M004 and M005 were the last two, released
when the owner accepted ADR-0078 and ADR-0079 on 2026-12-02.

This receipt records the **measured counts** for the line's gate. The raw
nextest logs are local run artifacts under `/tmp` and are not part of this
repository, so every number a reviewer needs is written down here.

## 1. The gate

`scripts/verify.sh full` — **exit 100**.

| Phase | Measured |
|---|---|
| Guard phase (99 guard scripts, each with its `--self-test`) | passed |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| Trusted sandbox-helper build | exit 0 |
| Whole-workspace nextest sweep, profile `ci` | **18347 tests run: 18347 passed, 0 failed, 12 skipped** |
| Bounded feature pass (`-p codegg --features server,plugins,lsp-test-support --profile subset`) | aborted at 5395/5527 with 2 failures — nextest stops at the first failure — then re-run with `--no-fail-fast`: **5527 tests run: 5521 passed, 6 failed, 5 skipped** |

The exit code is **100**, stated as it is. The only failures anywhere in the
gate are the six `lsp_completion_trajectory` tests below, and the baseline
reproduces the identical six — so no test in this line is red.

The whole-workspace sweep is the number that carries the line: **18347 run,
18347 passed, 0 failed**. It grew from the 18294 measured earlier in the line
because W2's migration and preference tests and this line's regression tests
landed after that count was taken.

`scripts/verify.sh quick` — **exit 0**, re-run on the final tree after the
closure edits.

## 2. The six failures, and why they are not this line's

`codegg::lsp_test_support lsp_completion_trajectory` — the same six at the
baseline and in this tree:

| Test |
|---|
| `a_document_the_server_never_saw_is_unsynced_despite_a_warm_server` |
| `a_warmed_server_returns_typed_candidates_with_explicit_applicability` |
| `one_hundred_one_candidates_truncate_to_one_hundred` |
| `stale_revisions_cannot_become_applicable_and_drafts_resync` |
| `surrogate_split_ranges_are_out_of_range_at_the_daemon` |
| `the_result_byte_budget_truncates_before_the_count_cap` |

| Run | Measured |
|---|---|
| Baseline `0dd6274e0`, detached worktree, its own target directory | 12 tests run: 6 passed, **6 failed** |
| This tree, the feature pass re-run to completion | 5527 tests run: 5521 passed, **6 failed**, 5 skipped |

The sets are **identical**. Two facts close the question:

- The target is `required-features = ["lsp-test-support"]` (`Cargo.toml:408`),
  and CI runs only `cargo nextest run --workspace --locked --profile ci`
  without that feature — so **CI never builds this target**, and only
  `scripts/verify.sh full`'s bounded feature pass exercises it, locally.
- No file in the LSP path carries a diff in this line:
  `git diff 0dd6274e0 -- crates/egglsp/ crates/egglsp-test-server/
  src/core/daemon_lsp.rs src/core/daemon_lsp_completion.rs tests/lsp_test_support/`
  is empty.

## 3. The `codegg-client` fixture

`codegg-client::gui_client child_exit_before_readiness_returns_a_typed_startup_error`
failed in an earlier sweep of this line and is a **load-sensitive race**, not a
change here:

| Run | Measured |
|---|---|
| Baseline `0dd6274e0`, detached worktree, its own target directory | 9 tests run: 8 passed, **1 failed** — this test |
| This tree, 12 consecutive repeat runs of this test | **12 passed, 0 failed** |
| This tree, the final whole-workspace sweep | passed — the sweep is 18347 of 18347 |

The variant the fixture wants is present in the error it asserts:
`ChildExited("exit status exit status: 17")`. `crates/codegg-client` carries
no diff in this line, so the fixture is **not** folded in.

## 4. The stale `/worktree` fixture

`tui_render::nested_runtime_command_dispatch::worktree_command_routes_without_waiting_on_a_runtime_handle`
asserted the **retired** `/worktree` deep link, which `0c247005d` removed
under an owner decision on the worktree-picker line. At the baseline it fails
verbatim:

```
thread 'nested_runtime_command_dispatch::worktree_command_routes_without_waiting_on_a_runtime_handle'
  panicked at crates/codegg-tui/tests/tui_render/nested_runtime_command_dispatch.inc:156:9:
/worktree must open the Workspace dashboard
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1258 filtered out
```

The fixture now asserts the **current** contract — bare `/worktree` opens its
own picker, the Workspace dashboard is absent, the route is not
`Route::Workspace`, the list read is issued as a task, no toast, command mode
exited — six assertions against the two it had. The repair is out of this
addendum's scope and is recorded because the line's own sweep found it.

## 5. This line's own findings

Three assertions had pinned a truth that a legitimate change in this line
moved. Each failed in a **full** sweep and not in the focused run that covered
the change, which is the reason the gate is re-run to a clean sweep rather
than stopped at the first green result.

1. **The catalog's level-zero count.** It was left at `81` when the catalog
   holds **82** identities: `89` at the baseline, less the ten identities M003
   retired (sixteen spellings), plus the two parents it added (`/edit`,
   `/tool`), plus `/statusline` from M007 — `89 - 10 + 3 = 82`. Corrected in
   `crates/codegg-core/src/command_tree.rs`, with the arithmetic in the comment
   beside the assertion so the count moves with the catalog.
2. **The asset snapshot's roster.** Deleting `AgentRegistry::list()` left
   `src/agent/asset_snapshot_builder.rs` on `list_selectable()`, which drops
   every subagent and every `hidden` agent from the map the **model** is told
   about. The faithful replacement is `list_managed()` minus `disabled`.
   `changed_agent_file_changes_only_expected_fingerprint` caught it; the
   regression test is `the_snapshot_roster_carries_subagents_and_hidden_agents`,
   which fails with `list_selectable()` because `spawner` is missing from the
   roster. `architecture/agent.md` now names the three surfaces separately.
3. **Two migration markers.** `v95_workspace_rebuild_…` and
   `v98_populated_workstream_claim_…` in
   `session::schema::migration_upgrade_tests` asserted the upgraded marker was
   the literal `99`. Both build a database at their own origin version and then
   upgrade it, so the value they were pinning was the layout version that W2
   moved to **100**; three sibling tests in the module already read
   `STORAGE_LAYOUT_VERSION`. Both now do the same.

