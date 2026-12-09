# Test Suite Portfolio Milestone 003 — Closure Status

Status: **conditionally closed** — the merge landed, every test still executes, and
the linked-target count fell by 19; the plan's *link-time falls by at least five
minutes* criterion is **not measured** in this session and is the named open
condition. `scripts/verify.sh full` is owed and is run at the end of the line.

Source implementation plan:

- `plans/implementation/test-suite-portfolio/003-consolidate-low-yield-test-binaries.md`

Source subsystem roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M003)

Repository baseline reviewed: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Implementation commits or pull requests: none. The milestone landed as an
uncommitted working-tree change in this session.

## 1. Executive finding

Owner decision **D2** was implemented exactly as the plan's disposition table
fixed it. Twenty-six test targets were consolidated into seven families, no test
function was removed, and each moved member keeps its own module and its own
platform gate:

| Package | Before | After |
|---|---|---|
| `codegg-core` | 18 integration targets | 5 families (`core_fixtures` 1, `core_session` 22, `core_execution` 25, `core_context` 41, `core_queue_catalog` 121) |
| `codegg-cli` | 6 integration targets | 1 family (`cli_protocols` 17) + the untouched `bin/codegg` |
| `codegg-client` | 2 integration targets | 1 family (`client_surface` 25) |

**Nineteen linked targets were removed** (18 → 5 is 13, 6 → 1 is 5, 2 → 1 is 1),
which takes the workspace's test-target count from **81** to **62**. Every
keep-listed target in the plan's table is untouched: the exclusive-execution
binaries, the platform-gated files, the process-global-bus race family, the
bin-only targets and the protocol surfaces.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result |
|---|---|---|
| Binaries fall from 81 to at most 65 | 19 targets removed: **62** (counted from the target declarations the plan fixes; the workspace-wide `nextest list --list-type binaries-only` was not run by the worker) | pass (declared count) |
| The test-function total is unchanged | package inventory totals before and after: `codegg-core` 1,409, `codegg-cli` 59, `codegg-client` 79; `scripts/measure_test_portfolio.py` still reports **19389** | pass |
| Every moved test still runs | `cargo nextest run -p codegg-core -p codegg-cli -p codegg-client --profile ci`: **1,547 tests across 10 binaries, 1,547 passed, 0 skipped** | pass |
| Per-family counts equal the sum of the merged targets | families list 1 / 22 / 25 / 41 / 121 core, 17 CLI, 25 client — exactly the plan's §3 table | pass |
| No new `threads-required` override | `.config/nextest.toml` unchanged; every existing `binary(...)` filter still matches a real target | pass |
| The selection tool still selects | `python3 scripts/check_test_ownership.py` green after the family targets were added to the ownership groups | pass |
| No platform gate widened | each moved `.inc` keeps its own inner attribute (`#![cfg(unix)]` in the CLI `node` and both client members) | pass |
| Link time falls by at least five minutes | **not measured**; no before/after build pair was taken | owed |
| `scripts/verify.sh full` green | owed; run at the end of the line | owed |

## 3. Implementation detail

- `crates/codegg-core/Cargo.toml`, `crates/codegg-cli/Cargo.toml` and
  `crates/codegg-client/Cargo.toml` replace their `[[test]]` entries with the seven
  family declarations.
- Each family's `mod.rs` binds every member with its own `#[path = "<member>.inc"]
  mod <member>;`, so a moved test keeps its module path minus the family prefix and
  its runtime flavour.
- `docs/test-ownership.toml` maps the production-source groups to the new family
  targets.
- `docs/comment-budget.toml` was re-keyed by its only writer
  (`python3 scripts/check_comment_budget.py --bank`), because its per-file entries
  follow the moved files.
- `architecture/testing.md` carries a dated note recording the consolidation and
  the measured count delta.

## 4. Integration repairs made by the parent

Two references broke with the move and are repaired here rather than left as
guard failures:

- `tests/core_daemon/session_launch_service.inc`, `writer_fence_c003.inc` and
  `writer_permit_service.inc` named the old `crates/codegg-core/tests/*.rs` paths
  in their module docs; they now name
  `crates/codegg-core/tests/core_session/session_launch.inc` and
  `crates/codegg-core/tests/core_execution/writer_permit.inc`.
- `.opencode/skills/session-storage/SKILL.md` cited
  `crates/codegg-core/tests/user_prompt_queue.rs`; it now names
  `crates/codegg-core/tests/core_queue_catalog/user_prompt_queue.inc`, and the
  skill corpus stays inside its recorded byte ceiling.

With those repaired, `python3 scripts/check_comment_budget.py`,
`python3 scripts/check_first_party_skills.py` and
`python3 scripts/audit_legibility.py` all pass.

## 5. Verification executed

```bash
cargo nextest list -p codegg-core --list-type binaries-only   # 5 families
cargo nextest list -p codegg-cli  --list-type binaries-only   # cli_protocols + bin/codegg
cargo nextest list -p codegg-client --list-type binaries-only # client_surface
cargo nextest run -p codegg-core -p codegg-cli -p codegg-client --locked --profile ci --no-fail-fast
# 1,547 tests across 10 binaries: 1,547 passed, 0 skipped
python3 scripts/check_test_ownership.py          # passed
python3 scripts/check_test_target_references.py  # passed
python3 scripts/check_test_common_binding.py     # passed
python3 scripts/check_test_self_reexec_paths.py  # passed
python3 scripts/check_comment_budget.py          # passed (after the parent's repair)
python3 scripts/measure_test_portfolio.py --format toml | head -6   # total = 19389
cargo fmt --all -- --check                        # passed
```

## 6. Open condition

The plan's acceptance criterion 4 — *link time falls by at least five minutes on
a warm tree, measured in the same session* — is **not discharged**. Nineteen
linked targets were removed, and the M005 measurement record puts the median link
cost of a family near 24.7 s, which would put the saving near 7.8 minutes, but a
derived estimate is not the measured pair the criterion asks for. The next
session that needs this closed should time a cold `cargo nextest list` on this tree
and on a checkout of the pre-merge target set, and record both numbers.

