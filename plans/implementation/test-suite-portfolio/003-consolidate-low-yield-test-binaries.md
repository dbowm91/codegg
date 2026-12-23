# Test Suite Portfolio Milestone 003 — Consolidate Low-Yield Test Binaries

Status: ready for handoff

Repository baseline: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Source roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M003)

Long-term requirements:

- `plans/000-long-term-specification.md#29-system-invariants` — isolation boundaries are invariants,
  not build accidents.
- `plans/000-long-term-specification.md#30-completion-criteria` — the merge must leave every test
  executing.

Applicable ADRs:

- None. No production behaviour, storage, wire or authority change.

Primary class: infrastructure

## 1. Objective

Cut the linked test-binary count from **81** to at most **65** by merging the targets that exist
because of file layout rather than ownership, without losing a test, an isolation boundary or a
platform gate.

## 2. Why this milestone is ready

- The yield is measured: **52 of 81** sweep binaries carry fewer than 50 tests, together holding
  **543** of 18,871 executions (2.9%), and each costs a link — a median **~24.7 s** per family in
  the M005 measurement record.
- The repo has done this before: M004 of the CI/test-throughput line consolidated nine gated targets
  into two (`lsp_test_support`, `server_feature`), and M003/M004 consolidated root integration
  modules into family directories.
- Nextest runs every test in its own process, so merging binaries changes **link and compile units**,
  not cross-test isolation or environment safety. The one thing it can change is a
  `threads-required` override that matches a `binary(name)` filter.
- No hard dependency.

## 3. Current implementation evidence

Measured from the green gate log of `39cbe3708` and the manifests at this baseline.

### Merge candidates (`codegg-core`, 18 targets → 5)

| Target | Tests | Proposed family |
|---|---|---|
| `decision_runtime_fixtures` | 1 | `core_fixtures` |
| `identity` | 2 | `core_session` |
| `session_title_slug` | 2 | `core_session` |
| `session_working_directory` | 2 | `core_session` |
| `session_launch` | 11 | `core_session` |
| `cached_models_composite_key` | 4 | `core_session` |
| `human_shell_promotion` | 4 | `core_execution` |
| `writer_permit` | 21 | `core_execution` |
| `reasoning_overlay_narrowing` | 6 | `core_context` |
| `context` | 7 | `core_context` |
| `work_plan_projection_arbiter` | 7 | `core_context` |
| `work_plan_foundation` | 10 | `core_context` |
| `continuation_checkpoint` | 11 | `core_context` |
| `message_store_concurrency` | 1 | `core_session` |
| `project_catalog` | 26 | `core_queue_catalog` |
| `user_prompt_queue` | 22 | `core_queue_catalog` |
| `user_prompt_queue_mutation` | 34 | `core_queue_catalog` |
| `user_prompt_queue_delivery` | 39 | `core_queue_catalog` |

### Merge candidates (`codegg-cli`, 6 targets → 1 family, plus the bin)

| Target | Tests | Proposed family |
|---|---|---|
| `acp_stdio` | 1 | `cli_protocols` |
| `exec_workspace_path_policy` | 2 | `cli_protocols` |
| `node` | 2 | `cli_protocols` |
| `tool_program_m015_daemon_failpoints` | 8 | `cli_protocols` |
| `tool_program_m016_notification_replay` | 2 | `cli_protocols` |
| `tool_program_m017_notification_confirmation` | 2 | `cli_protocols` |
| `bin/codegg` | 42 | **keep** — a bin target's own unit tests |

### Merge candidates (client)

| Target | Tests | Proposed family |
|---|---|---|
| `codegg-client::gui_client` | 9 | `client_surface` |
| `codegg-client::session_projection_driver` | 16 | `client_surface` |

### Keep — isolation, platform or public-surface targets

| Target | Tests | Reason to keep |
|---|---|---|
| `codegg::scheduler_cancellation` | 10 | `threads-required = num-cpus`; real-`sleep` timing assertions |
| `codegg::causal_observe_replay` | 13 | `threads-required = num-cpus`; frozen p95 gate |
| `codegg::interactive_process_attach_resume` | 33 | Runs alone; PTY/subprocess timing |
| `codegg::composed_two_agent_race_m011` | 3 | Process-global bus; deliberately its own binary |
| `codegg::contained_worktree_c008` | 7 | Linux-gated whole-file `cfg` |
| `codegg::macos_native_shared_checkout_containment` | 2 | macOS-gated |
| `codegg::browser_surface` / `browser_review` | 3 / 12 | Gated on `browser-real-chrome-tests` |
| `codegg::remote_workspace` | 2 | Its own feature line's acceptance surface |
| `codegg::tool_catalog` / `codegg::session_replay` | 10 / 20 | Deliberately ungated (their own comments cite CI coverage) |
| `codegg::writer_fence_c009` | 7 | Writer-fence authority; keep separate until M004 audited it |
| `codegg-tui::interactive_process_attach_resume` | 6 | Runs alone |
| `codegg-tui::frontend_parity` | 6 | Golden-file family |
| `codegg-sandbox-helper::bin/...` | 4 | Bin unit tests |
| `codegg-sdk` | 6 | Public embedding surface |
| `codegg-host-protocol` / `codegg-node-protocol` | 20 / 5 | Protocol surface |
| `codegg-document::transactions` | 10 | Only target of that crate |
| `egglsp::lsp_cache_benchmark` / `phase6_regression` | 19 / 6 | Benchmark/perf targets; keep until M004's `#[ignore]` audit |

Merging the three candidate sets removes **19** binaries (81 → 62) with no test removed.

## 4. Invariants that must not regress

- **No test function is removed or edited.** The function total is identical before and after.
- **No exclusive-execution boundary is merged.** A binary with a `threads-required` override or a
  documented process-global requirement stays its own target.
- **No platform gate is widened.** A `#![cfg(linux)]` or macOS-gated file stays in a target whose
  gate matches.
- **The selection tool still selects.** `docs/test-ownership.toml` and
  `scripts/scoped_selection.py` must map every source file to the merged family.
- **No new `threads-required` override is introduced** to compensate for a merge.
- **`scripts/verify.sh` keeps working when a `--test` name changes**; a stale name is a cargo error,
  not a silent skip.

## 5. Scope

### In scope

- Moving `.rs`/`.inc` members into family directories and adding one `[[test]]` entry per family.
- Updating `docs/test-ownership.toml`, nextest overrides if a matched name changes, and the
  `verify.sh` feature-pass target list if a gated family is renamed.
- A measured before/after link-time pair.

### Explicitly out of scope

- Merging library unit tests (a lib target and an integration target are different targets).
- Merging any keep-listed target.
- Changing test bodies, pools or pools' sharing (a later, correctness-sensitive pass if wanted).

## 6. Required production changes

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

No production runtime change. The merge must preserve each moved test's runtime flavour and
serialization requirement as it stands.

### Frontend or operator surface

None.

### Security and authorization

None.

### Documentation and static guards

- `Cargo.toml` `[[test]]` blocks: add the merged families, remove the merged targets, keep
  `required-features` on whatever remains gated.
- `docs/test-ownership.toml`: one row per family covering every moved path.
- `.config/nextest.toml`: no change expected; verify the `binary(...)` filters still match a real
  target after renames.
- `scripts/verify.sh`: the feature-pass `--test` list only if `lsp_test_support` or `server_feature`
  is renamed (it should not be).
- A short `architecture/testing.md` note recording the consolidation and the new binary count, with
  the measured link delta.

## 7. Ordered work packages

### Work package A — Disposition table, confirmed by the owner

Intent: D2 is answered before any file moves.

Required changes: the §3 table becomes the implemented disposition, with any change to the keep list
recorded and reasoned.

Acceptance evidence: the owner's confirmation is quoted in the plan's status or the closure record.

### Work package B — `codegg-core` families

Intent: 18 targets → 5.

Required changes: create `tests/`-equivalent family modules inside `crates/codegg-core/tests/`,
move the member files (one test binary per family), add the `[[test]]` entries.

Acceptance evidence: `cargo nextest list -p codegg-core` shows 5 targets; the per-family test count
equals the sum of the merged targets.

### Work package C — `codegg-cli` and `codegg-client` families

Intent: 6 → 1 and 2 → 1.

Required changes: same pattern; keep `bin/codegg` and `bin/codegg-sandbox-helper` untouched.

Acceptance evidence: the same list check per package.

### Work package D — Selection and gate integrity

Intent: nothing stops being selected or run.

Required changes: `docs/test-ownership.toml`, nextest filters, `verify.sh` names.

Acceptance evidence: `python3 scripts/scoped_selection.py --base HEAD~1` selects the merged families
for a change in a moved file; `scripts/verify.sh guards plain` passes.

### Work package E — Measure

Intent: the link saving is recorded.

Required changes: a before/after pair of builds with timings, and the binary count from nextest's
own *Starting N tests across M binaries* line.

Acceptance evidence: binaries ≤65; link time down ≥5 minutes; `full` green.

## 8. Failure, cancellation, restart, and contention semantics

- A merged family must not change the scheduling of a test that depends on running alone. If a moved
  test needs exclusivity, it moves back out and the disposition records why.
- If two merged targets had different `required-features`, the family takes the union and the gate
  that builds it must enable all of them; if that widens a feature into the default sweep, stop.
- If a moved test's `#[path]`/`include!` resolution changes its module path, its name changes;
  any manifest keyed by name (`docs/test-duplication.toml`, `docs/test-assertion-quality.toml`) must
  be updated in the same change, or the guards fail.

## 9. Compatibility and migration

No data or wire compatibility. `docs/test-ownership.toml` is a selection contract and is migrated
with the move. Historical closure records that cite an old target name are not rewritten; the plan
records the rename map.

## 10. Required tests

### Focused unit tests

None added. The acceptance is that the existing functions all still run.

### Integration tests

`scripts/verify.sh full` is the evidence, with the binary count and per-family counts quoted.

### Restart and recovery tests

None.

### Contention and cancellation tests

The exclusive binaries' suites must still pass under their overrides; a change to a `binary(...)`
filter that silently stops matching would show as a timing flake, so the plan requires the nextest
config to be read against the new target list.

### Security and negative tests

None.

### Migration and compatibility tests

`scoped_selection.py` selection after the rename.

## 11. Required verification commands

```bash
cargo nextest list -p codegg-core --locked
cargo nextest list -p codegg-cli --locked
cargo nextest list -p codegg-client --locked
python3 scripts/check_test_ownership.py            # or the guard that consumes the manifest
python3 scripts/scoped_selection.py --base HEAD~1 --format text
scripts/verify.sh guards plain
scripts/verify.sh full
```

Quote the `full` log's binary count and the two `Summary` lines.

## 12. Documentation updates

- `architecture/testing.md` — record the consolidation, the new binary count and the measured link
  delta; the "families" section's examples stay valid.
- `docs/test-ownership.toml` — the selection rows.
- No user-facing `docs/` change.

## 13. Acceptance criteria

1. Linked test binaries fall from 81 to at most 65.
2. The test-function total is unchanged (the closure quotes both totals).
3. `scripts/verify.sh full` is green, with both family legs and every exclusive binary intact.
4. Link time falls by at least five minutes on a warm tree, measured in the same session.
5. No new `threads-required` override exists and every existing one still matches a real binary.
6. `scoped_selection.py` still selects every moved file's family.

## 14. Stop conditions

- A moved test needs exclusive execution or a different `required-features` set.
- A merge would put a platform-gated file in an ungated target.
- A manifest keyed by test name cannot be updated mechanically.
- A `binary(...)` nextest filter would stop matching after a rename and no replacement is exact.
- The owner's disposition differs from §3 in a way that removes the saving.

## 15. Closure evidence required

- The disposition table as implemented, including every keep decision's reason.
- `nextest list` output per affected package, before and after.
- The `full` log: binary count, both `Summary` lines, timing.
- The function total before and after (equal).
- The selection output for one moved file.

## 16. Handoff notes

- Nextest's process-per-test model is why this is a link-time change, not an isolation change. Do
  not describe it as improving test isolation.
- `codegg-core`'s 18 targets share one crate and several helpers; move helpers into the family's
  `mod.rs` rather than duplicating them, and keep `tests/common` bindings explicit.
- The 52-target list in §3 is the audit's measurement at this baseline. If the tree has moved, the
  implementer re-measures and records the difference rather than forcing the table.

## Source verification

**2026-12-08** — the per-target test counts and the 81/52/543 figures come from the recorded green
gate log of `39cbe3708`; the ~24.7 s median link figure is the M005 measurement record quoted by
`architecture/testing.md`; the target list and feature gates were read from the manifests at
`1a1023fe3a9b13dddeb0f7249cff788c15356f43`. No test was executed and `scripts/verify.sh` was not run
for this plan.