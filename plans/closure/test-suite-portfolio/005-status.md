# Test Suite Portfolio Milestone 005 — Closure Status

Status: **closed** — the owner accepted the measured outcome on 2026-12-09. Every
deliverable landed and is enforced by a guard with a self-test, and the measured
reduction is **329** functions against a target of **400**. The shortfall is
measured, its two causes are named below, and no assertion was deleted to reach a
number. This record was carried as *conditionally closed* until that acceptance.

Source implementation plan:

- `plans/implementation/test-suite-portfolio/005-collapse-same-shape-corpora.md`

Source subsystem roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M005)

Repository baseline reviewed: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Implementation commits or pull requests: none. The work landed as an uncommitted
working-tree change in this session.

## 1. Measured outcome

`python3 scripts/measure_test_portfolio.py` on the closing tree, against the
19,389 the M001 baseline banked:

| Tree | Before | After | Change |
|---|---|---|---|
| `tests/` | 4,185 | 4,039 | -146 |
| `src/` | 5,600 | 5,510 | -90 |
| `crates/` | 9,604 | 9,511 | -93 |
| **Total** | **19,389** | **19,060** | **-329** |

`docs/test-consolidation.toml` records the same collapse as **70 groups and 328
`removed` entries** — one fewer than the measured reduction. The measurement is the
count and the manifest is the record; the single-entry difference is not attributed
here because the per-file baseline it would need is not reproducible from this
tree without re-scanning the pre-change files under a tree layout the scanner
accepts.

Per corpus, as measured on the closing tree:

| Corpus | Functions now | Groups | Removals recorded |
|---|---|---|---|
| `src/command_intent/mod.rs` | 53 | 17 | 90 |
| `crates/eggsentry/src/command.rs` | 28 | 7 | 51 |
| `crates/codegg-git/src/parser.rs` | 145 | 16 | 26 |
| `tests/command_git/command_routing_adversarial.inc` | 112 | 3 | 26 |
| `tests/command_git/context_projection_adversarial.inc` | 69 | 1 | 21 |
| `tests/tool_programs/tool_program_language.inc` | 19 | 4 | 54 |
| `crates/codegg-core/src/tool_program/parser.rs` | 22 | 2 | 15 |
| `tests/tool_programs/python_sandbox_adversarial.inc` | 33 | 12 | 24 |
| `tests/ide_protocols/lsp.inc` | 138 | 7 | 20 |
| `crates/codegg-tui/tests/tui_render/tui_render.inc` | 113 | 1 | 1 |

## 2. Why the target was not reached

Two causes, both evidence rather than effort:

1. **Tier C's estimate does not survive the file.** The plan budgeted 100
   functions from `tui_render.inc`'s `assert_render_ok` corpus. Rust-aware
   structural masking over its 114 functions found **two** literal-only pairs. One
   of them (`render_sidebar_only_no_messages` /
   `render_empty_messages_with_sidebar_visible`) repeats the same input and the same
   outcome and differs only in diagnostic wording, so it carries no distinct case
   and was left in place; the other became one two-case table. The remaining 96
   `assert_render_ok` bodies differ in fixture setup or in asserted behaviour,
   which the plan's own §8 rule makes an exemption, not a table.
2. **The adversarial corpora are less uniform than the plan's sample suggested.**
   The routing and projection corpora yielded 4 groups for 47 removals across 251
   functions; most of their siblings assert different post-conditions, so tabling
   them would have merged distinct properties.

Against the plan's own Tier A/B estimate (`107 + 58 + 42 + 70 + 68 + 62 + 19`), the
measured Tier A collapse is 167 and Tier B 75. The plan's numbers counted
`same-shape + helper-token` candidates, not families whose bodies agree.

## 3. What landed

- `scripts/check_test_consolidation.py` — the guard, with `--self-test`. It fails
  when a recorded case literal is absent from its survivor's body and file, when a
  boundary names no test function, when a recorded removal still exists or names a
  missing file, when a group records cases without removals, when two groups claim
  the same survivor or the same removal, and when the schema version is absent,
  unknown or declared twice with different values. Wired into both
  `scripts/verify.sh::run_guards` tiers (`plain`, `self-test`).
- `docs/test-consolidation.toml` — `schema-version = 1`, 70 groups, each with
  `shape`, `survivor`, `boundary`, `reason`, `cases` and `removed`, every reference
  a `file::test_name` pair.
- `architecture/testing.md` — a *Table-driven corpora* section stating the label
  rule, the boundary rule, the not-a-fuzz-replacement rule and the manifest.
- `architecture/overview.md` — *Test functions* 19,389 → 19,060 with the tree
  split, *Guard scripts (all)* 135 → 137, and the dated reconciliation note.
- `docs/test-portfolio.toml` — re-banked downward to 19,060 by the guard's own
  `--bank` mode.
- `docs/test-assertion-quality.toml` — **21 entries deleted** for collapsed members
  that were recorded skip-before-assert bodies. `docs/test-duplication.toml` is
  **unchanged**: no collapsed member had an entry (its 17 `lsp.inc` entries belong to
  pairs whose members both survive).

## 4. Verification executed

| Check | Result |
|---|---|
| `python3 scripts/rust_test_scan.py --validate` | residual 0 in all three trees |
| `python3 scripts/measure_test_portfolio.py --format toml` | 19,060; 0 unattributed |
| `python3 scripts/check_test_consolidation.py --self-test` | every injected defect rejected |
| `python3 scripts/check_test_consolidation.py` | `70 groups, 328 functions collapsed` |
| `python3 scripts/check_test_duplication.py` | all checks pass |
| `python3 scripts/check_test_assertion_quality.py` | all checks pass |
| `python3 scripts/check_test_portfolio.py` | `19060 functions, ceiling 19060` |
| `cargo test -p codegg --test command_git` | 440 passed, 1 ignored (earlier cycle) |
| `cargo test -p codegg --test tool_programs -- tool_program_language` | 19 passed |
| `cargo test -p codegg-core --lib -- tool_program::parser` | 22 passed |
| `cargo test -p codegg --test tool_programs -- python_sandbox_adversarial` | 33 passed |
| `cargo test -p codegg-git --lib` | 334 passed (after the `checkout_force` repair) |
| `cargo test -p codegg-tui --test tui_render` | 1,290 passed |
| `cargo test -p codegg --test ide_protocols -- lsp` | 138 passed (earlier cycle) |
| `scripts/verify.sh full` | **passed** — see §4a |

### 4a. The full gate

The line's single full run, after the fixes listed in §5. The first two attempts
stopped before the sweep and named their own defects; the third passed end to end.

- `==> guards: 262 passed, 0 failed in 337.7s` (145 `plain` + 117 `self-test`).
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- Sweep: `Summary [466.924s] 18543 tests run: 18543 passed (2 leaky), 12 skipped`.
- Feature-pass library leg: `Summary [2.630s] 107 tests run: 107 passed, 5341 skipped`.
- Feature-pass families: `Summary [8.214s] 137 tests run: 137 passed, 0 skipped`.
- `==> Full verification passed.`

The sweep reports **2 leaky** tests, both counted as passed:
`codegg-client::client_surface gui_client::connect_or_start_reuses_only_a_verified_existing_daemon`
(in an M003-moved file this line touched) and
`eggit diff::tests::change_kind_wire_strings_are_stable` (untouched by this line).
Neither is a collapsed test.

`full` executes **18,787** processes on this tree (18,543 sweep + 107 + 137), which
is under the roadmap's 18,800 bound for the post-M004/M005 state and 329 below the
19,116 that M002's own scoped measurement reported.

## 5. Decisions and deviations

- **The collapse introduced one defect, and a focused run caught it.** The
  `checkout_force` table carried `["git", "checkout", "--force", "main", "main"]` —
  an extra `main` — while its assertion still expected `paths: None`, so the case
  parsed to `paths: Some([main])` and the test failed. The two inputs were restored
  to their pre-collapse argv (`--force main` and `-f main`), `cargo test -p
  codegg-git --lib` went 333/1 → 334/0, and the risk test that shares the same argv
  (`checkout_force_is_destructive`) is still present. This is the failure mode the
  label rule exists for: the case label printed the offending argv, so the defect
  named itself.
- **`docs/comment-budget.toml` was re-banked, and the bank raised four ceilings.**
  Removing code lowers a file's comment-to-code denominator, so eight files moved
  over their recorded ceiling with no comment added. `--bank` — the only writer —
  recorded the new state, which **raised** the ratio ceiling for
  `crates/codegg-core/src/tool_program/parser.rs` (0.0208 → 0.0212),
  `crates/codegg-git/src/parser.rs` (0.0389 → 0.0391),
  `crates/eggsentry/src/command.rs` (0.0304 → 0.0361) and
  `src/command_intent/mod.rs` (0.0543 → 0.056), and moved the corpus ratio
  0.1283 → 0.1284. Absolute `max_comment_lines` did not rise for any of them
  (`src/command_intent/mod.rs` fell 97 → 78). The alternative would have been
  deleting comments to lower the ratio, which reduces the code's explanation to
  satisfy a metric.
- **`cargo fmt --all` was run over the five collapsed files**, which were the only
  files in the tree whose formatting differed; `cargo fmt --check --all` is clean.
- **D3 exercised per corpus.** Every group names a boundary representative, and
  every assertion carries its case label. No corpus was exempted as a whole.
- **The manifest's duplicate-append incident became a guard.** One worker appended
  its whole 49-group block a second time. The guard rejects a duplicate survivor or
  a duplicate removal now, with a self-test case proving it, so the manifest cannot
  inflate a count again.
- **Two workers, disjoint corpora.** The TUI corpus and the tool-program corpus were
  collapsed concurrently with the classifier and adversarial corpora; each owned its
  files and appended only its own groups.
- **`schema-version` is the spelling**, matching `docs/test-duplication.toml` and
  `docs/test-assertion-quality.toml`. The guard accepts the two spellings but
  refuses a file that declares both with different values, and still refuses any
  version it does not understand.

## 5a. Owner decision

Accepted by the owner on **2026-12-09** at the measured 329, and the line was closed
with it: the remaining 71-function gap is a recorded outcome, not an open condition.
Roadmap completion criterion 4 (at most 18,950) is therefore *not met and accepted*;
the roadmap states it that way in §11 rather than restating the arithmetic to fit.

## 6. Follow-up

- The remaining headroom is the corpora whose bodies differ beyond literals
  (`tui_render.inc`'s 96 render tests, `crates/codegg-core/src/tool_program/
  interpreter.rs`'s 60, `src/command_intent/plan.rs`'s 43). A future pass needs a
  body-equivalence predicate that is not name-based before it can table any of them.
- A collapse's own test must be run against the *whole* crate, not only the named
  family: the `checkout_force` defect survived a family run and failed the crate's
  lib tests.
- The roadmap's completion criterion 4 (at most 18,950) needs both milestones'
  floors; with M004 at 0 and M005 at 329 the total is 19,060. The roadmap records
  the measured outcome and no longer claims the arithmetic closes.
