# Test Suite Portfolio Milestone 002 — Closure Status

Status: **closed** — implementation and inventory evidence are recorded, and the
line's single `scripts/verify.sh full` run is green on the closing tree: 262 guards
passed, clippy clean, the sweep at 18,543 tests, and the two feature-pass legs at
107 and 137. The gate was run once at the end of the line's session, after M005,
so §2's *inventory* row is left as it was measured at this milestone's own
checkpoint and the closing run is cited in
`plans/closure/test-suite-portfolio/005-status.md` §4a.

Source implementation plan:

- `plans/implementation/test-suite-portfolio/002-scope-the-feature-enabled-pass.md`

Source subsystem roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M002)

Repository baseline reviewed: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Implementation commits or pull requests: none. The milestone landed as an
uncommitted working-tree change in this session.

## 1. Executive finding

The bounded feature pass is now a **configuration-compile gate**: it runs the
root library tests whose behaviour the extra feature set can change, and the two
feature-gated integration families whole. The 5,481 root-library tests that no
`cfg` can reach under the feature set are no longer executed a second time.

Owner decision **D1(a)** is implemented. D1(b) — running the library once under
the widest feature set — was rejected by the plan and remains rejected: eight
`cfg(not(feature` sites in five production files make the negative configuration a
real code path, and the default sweep still executes it.

The plan's stated **56** gated inline tests is an audit error. The measured value
is **55**: the feature-enabled `--lib` inventory differs from the default one by
exactly 55 names, and the source-derived map reproduces that delta exactly. The
56th row the plan attributed to `tool::git` is measurably ungated at this
baseline (all 15 `tool::git` tests list under both configurations). The map was
not widened to reach the prose; the prose is corrected here.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result |
|---|---|---|
| A source-derived map reports gated / near-gated / ungated | `python3 scripts/test_feature_gates.py --format toml`: 5,588 functions, **55 gated**, **52 near-gated**, 5,481 ungated | pass |
| The map equals the machine-measured configuration delta | default library inventory 5,478, feature-enabled 5,533, delta **55**; the map's 55 gated names match it exactly | pass |
| A rendered nextest selector, printed in the log, drives `--lib` | `scripts/test_feature_pass_filter.py --format nextest-expr` renders **107** `test(=...)` terms; `run_full` passes it as `--filterset` and echoes it | pass |
| The two gated families stay whole and unconditional | separate invocation with `--test lsp_test_support --test server_feature`, no filterset: **137** tests listed (49 + 88) | pass |
| A guard fails on a dropped gated test, an over-broad entry and a dropped family leg | `scripts/check_feature_pass_coverage.py --self-test` injects all three and requires rejection | pass |
| The guard is in the `plain` tier with its self-test | `scripts/verify.sh`: `plain` and `self-test` rows beside the portfolio guard | pass |
| The stale hand count is gone from the script comment | `verify.sh`'s feature-pass block names the map producer, the selector renderer and the guard instead of a number | pass |
| No test function added, removed or edited | `scripts/measure_test_portfolio.py`: **19389**, unchanged | pass |
| At least 4,000 fewer processes in the feature pass | 5,670 → 107 + 137 = **244**; a reduction of **5,426** | pass (inventory) |
| `scripts/verify.sh full` green | passed at the line's close: guards 262/0, clippy clean, sweep `18543 tests run: 18543 passed (2 leaky), 12 skipped`, feature-pass legs `107 passed` and `137 passed` | pass |
| `full` executes at most 19,100 processes | this milestone's own scoped measurement: sweep 18,872 + 107 + 137 = **19,116**, which is **16 above** the interim bound; the line's closing `full` executes **18,787** (18,543 + 107 + 137) | 16 over at the checkpoint, met at the close |

## 3. What the pass now does

```text
cargo nextest run -p codegg --locked --features server,plugins,lsp-test-support \
  --profile subset --lib --filterset "<107 exact test terms>"
cargo nextest run -p codegg --locked --features server,plugins,lsp-test-support \
  --profile subset --test lsp_test_support --test server_feature
```

The selector is generated, never typed. `scripts/test_feature_gates.py` builds
the module tree from scanner-produced masks (no regex over Rust), marks a
function `gated` when a `cfg(feature)` attribute governs it at function or module
level, and `near-gated` when its module's production code carries a feature
`#[cfg]`/`cfg!` mention that cannot be attributed to a specific function. The
near-gated allowance is **52**, well under the plan's 1,500 stop threshold.

## 4. Accepted loss

**The feature-enabled configuration no longer re-executes the 5,481 root-library
tests that the map classifies as ungated.** Those tests still run under default
features in the workspace sweep, which is their behavioural configuration. What
is no longer run is their second execution under `server,plugins,lsp-test-support`,
a configuration whose `cfg` surface they cannot observe. Every test whose
behaviour that configuration *can* change still runs under it: the 55 gated
functions, the 52 near-gated allowances, and both integration families whole.

## 5. A coverage finding this milestone did not create

`src/plugin/loader.rs` carries feature-gated production paths and **no**
scanner-inventoried test exercises them in either configuration. The plan's stop
condition is about removing the only execution of a production `cfg` path; this
change removes none, because none existed. The gap is recorded as follow-up work
on the registry row rather than treated as a blocker, and it is a pre-existing
condition of the tree at `1a1023fe3`.

## 6. Verification executed

```bash
python3 scripts/rust_test_scan.py --validate      # residual 0 in all three trees
python3 scripts/test_feature_gates.py --self-test # passed
python3 scripts/test_feature_gates.py --format toml | head
#   55 gated, 52 near-gated, 5,481 ungated
python3 scripts/test_feature_pass_filter.py --format nextest-expr | wc -c
python3 scripts/check_feature_pass_coverage.py --self-test   # passed
python3 scripts/check_feature_pass_coverage.py               # passed: 55 gated, 52 allowances, 107 selected
cargo nextest list ... --lib                               # 107 filtered names
cargo nextest list ... --test lsp_test_support --test server_feature  # 137 names (49 + 88)
bash -n scripts/verify.sh                                  # passed
```

`scripts/verify.sh full` was **not** run in this milestone's own session; the
line runs it once after M004 and M005 land, and this record is updated to
`closed` only if that run is green. It was run at the line's close and passed
— `==> guards: 262 passed, 0 failed`, clippy clean, sweep `18543 tests run:
18543 passed (2 leaky), 12 skipped`, feature-pass legs `107 passed` and
`137 passed`, `==> Full verification passed.` The full log citation is in
`plans/closure/test-suite-portfolio/005-status.md` §4a.

## 7. Residual risk

- The selector is 107 exact test names. A renamed gated test changes the map and
  the selector together, and the coverage guard fails if the rendered selector and
  the map disagree, so a rename cannot silently drop the test.
- The near-gated allowance is a conservative over-approximation. Proving it
  minimal is deferred work, as the plan states.

