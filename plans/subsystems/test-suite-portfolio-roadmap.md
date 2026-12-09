# Test Suite Portfolio Roadmap

Status: active

Long-term references:

- `plans/000-long-term-specification.md#29-system-invariants` — the suite is evidence for invariants; nothing here may weaken one.
- `plans/000-long-term-specification.md#26-reliability-and-recovery` — the gate is the recovery evidence for every subsystem.
- `plans/000-long-term-specification.md#30-completion-criteria` — closure requires executed verification, not compilation.
- `plans/002-long-term-roadmap.md` — each milestone's *Required tests* clause is the demand this line serves.

Related ADRs:

- None required. The line changes no architecture contract, no storage, no protocol, no authority and no wire. The one policy decision (D1, the feature pass's purpose) is recorded in §10 and is the owner's.

## 1. Purpose and ownership boundary

This line owns the **size and execution cost of the verification corpus**, and the measurement
that makes either answerable:

- the number of test *functions* the tree carries;
- the number of test *binaries* the gate links;
- the number of test *processes* a full run spends, and how many of them prove something the run
  has not already proved;
- the recorded ceiling that makes growth a decision rather than a side effect.

It consumes, and does not own:

- `scripts/rust_test_scan.py`, the Rust-aware scanner every guard uses (a regex over Rust is not
  an acceptable substitute and is not used anywhere in this line);
- `scripts/verify.sh`'s three modes, the guard tiers, and `docs/test-ownership.toml`;
- the two corpus guards that already own *content* policy — `scripts/check_test_duplication.py`
  and `scripts/check_test_assertion_quality.py`.

It does **not** own test semantics, production behaviour, or any other subsystem's verification.
A change here may move, merge or retire a test; it may never weaken what a gate proves without
naming the loss and recording the owner's decision.

## 2. Work classification

### Invariants

- Every test function that can be built under a configuration the gate claims is executed by the
  gate that claims it. Scoping may remove *redundant executions*, never an unexecuted function.
- A guard is never weakened to make a consolidation pass. If merging exposes a defect, the defect
  is the work.
- The two disposition manifests (`docs/test-duplication.toml`, `docs/test-assertion-quality.toml`)
  may only shrink except for an entry added with the code change that needs it.
- `scripts/verify.sh quick` stays a sub-three-minute iteration gate and keeps executing **zero**
  test functions. Nothing in this line moves test execution into it.
- No test function is retired without an equivalence argument that names what it proved and where
  that property is still proved.

### Capabilities

None user-facing. This line is infrastructure and polish; it must not be presented as a capability.

### Infrastructure

- One measured inventory and one banked ceiling (M001).
- A feature-enabled pass whose cost is proportional to its marginal coverage (M002).
- A binary count that reflects ownership boundaries rather than file layout (M003).

### Polish

- Retiring tests that prove nothing (M004) and collapsing same-shape corpora into tables (M005).
  Both are maintenance-surface work: they reduce what a reader and a failure must carry.

## 3. Non-goals

- **Deleting adversarial coverage to reach a number.** The smuggling, confusable, prompt-injection
  and sandbox corpora exist because a miss is a security defect. Consolidating them into a table
  is allowed; removing their boundary cases is not.
- **Changing the one-assertion-per-case policy wholesale.** The repo's unit-test style is one
  function per case so a failure names its case. This line reduces the count where a case adds no
  property, not where the style is merely verbose.
- **Upgrading shape-only assertions.** 889 `matches!`-without-round-trip and 220 bare `is_ok()`
  bodies are named in this line only as *out of scope*: postmortem 0001 establishes that they must
  be **strengthened**, which is correctness work with its own owner, and deleting them would remove
  a typed-refusal contract that is often the correct assertion.
- **Merging binaries that exist for isolation or platform gating** (`scheduler_cancellation`,
  `causal_observe_replay`, `interactive_process_attach_resume`, `contained_worktree_c008`,
  `macos_native_shared_checkout_containment`, `composed_two_agent_race_m011`, the browser-gated
  targets, the bin-only targets).
- **Rewriting historical evidence** under `docs/validation/` or `plans/closure/`.
- **Moving any test execution into `quick`.**
- **Touching the include graph.** Shared-`.inc` double compilation was measured at **zero**; there
  is nothing to clean up.

## 4. Current state

Measured at baseline `1a1023fe3a9b13dddeb0f7249cff788c15356f43`, with `scripts/rust_test_scan.py`
(static, comment-and-literal aware) and the recorded green gate log of `39cbe3708`. **No test was
run to produce these figures.**

| Quantity | Measured value |
|---|---|
| Test functions | **19,389** (`tests/` 4,185 · `src/` 5,600 · `crates/` 9,604) |
| Recorded total on 2026-10-21 | 15,919 — growth of **+3,470 (+21.8%) in seven weeks** |
| Workspace sweep | 18,872 executions across **81 binaries**, 434.8 s |
| Feature pass | 5,670 executions across 3 binaries, 91.3 s |
| Feature pass names already run by the sweep | **5,477**; only **193** are new (56 inline + 88 + 49) |
| Processes per `full` run | **24,542** |
| Sweep tests under 50 ms | **85%** (15,996 of 18,871) |
| Sweep tests over 1 s | 147 |
| Summed test time vs wall | 1,319 s over 434.8 s at 4 slots |
| Top four binaries' share | **62%** (`codegg` 5,477 · `codegg-tui` 3,722 · `tui_render` 1,291 · `codegg-core` 1,199) |
| Binaries with fewer than 50 tests | **52**, holding 543 tests |
| Median link cost per family | ~24.7 s (M005 measurement record) |
| Identical-body duplicate groups | **13 groups / 26 functions** |
| Same-name unit/integration pairs | 94 groups / 196 functions |
| Same-shape (literal-only) groups | 410 groups / 1,404 functions / 994 redundant copies (ceiling, not violations) |
| `#[ignore]` / skip-before-assert / commented attributes | 13 / 39 / 3 |

The cost is therefore not test depth: 85% of the suite is micro-tests. It is **process count**
(24,542 launches) and **link count** (81 binaries), with the feature pass re-running 22% of every
full run for 193 functions of marginal coverage.

`scripts/verify.sh quick` is unaffected by any of this and remains the iteration gate: 142 plain
guards plus `cargo check`, measured at 36.8–50.4 s for the guard tier and 53.9 s end-to-end warm
(~67 s after a root-crate edit). It executes no test function.

## 5. Target architecture

- **One measured count, one owner.** The measured total lives in `architecture/overview.md`'s
  *Verified counts* table and nowhere else; the allowed maximum lives in
  `docs/test-portfolio.toml`. One script measures; one guard compares.
- **Growth is banked, and reductions are banked downward.** The ceiling is raised only by an
  explicit `--bank` write with a date and a reason, exactly as `docs/comment-budget.toml` works. A
  new test that exceeds the ceiling fails the guard; the author either retires an equivalent test or
  banks a reviewed raise. After a retirement, the ceiling is re-banked **down** to the new count in
  the same change, so the gain is locked and cannot be silently spent later.
- **A gate spends executions in proportion to marginal coverage.** A configuration pass exists to
  compile and exercise code that only that configuration builds. It does not re-run tests whose
  code path the configuration does not change, except where the source says it does.
- **Binaries follow ownership.** A test binary is a family or a deliberate isolation boundary, not
  a file.
- **`quick` is untouched.**

## 6. Dependency graph

```text
M001 measured inventory and banked ceiling
    |  (soft: supplies the numbers every later closure cites)
    +--> M002 scope the feature-enabled pass
    +--> M003 consolidate low-yield test binaries
    +--> M004 retire tests that prove nothing
             |
             `--> M005 collapse same-shape corpora   (hard: never table a body that should die)
```

- **M001** has no dependency. Every other milestone cites its numbers.
- **M002** is independent of M003/M004/M005; it changes only what the feature pass selects.
- **M003** is independent; it changes binary boundaries, not test bodies.
- **M004** depends on M001 (soft — its ceiling must exist before functions are removed, so the
  removal is visible in the bank) and precedes M005 (hard).
- **M005** depends on M004 hard: consolidating a corpus that still contains an exact duplicate
  would bake the duplicate into the table.

## 7. Milestones

### M001 — Measured inventory and a banked ceiling

Class: infrastructure

Objective: one script measures the portfolio, one manifest records the allowed maximum, one guard
fails on growth, and the two documents that quote counts stop quoting a stale one.

Dependencies: none.

Deliverable boundary: `scripts/measure_test_portfolio.py`, `docs/test-portfolio.toml`,
`scripts/check_test_portfolio.py` with `--self-test`, one `run_guards` entry, and the
`architecture/testing.md` / `architecture/overview.md` corrections. No test is added or removed.

Exit conditions: the guard rejects an injected +1; `quick` stays under three minutes; the
overview row equals the scanner's total; no document quotes 15,919 as current.

Deferred work: per-package ceilings. The first ceiling is portfolio-wide.

### M002 — Scope the feature-enabled pass to its marginal coverage

Class: infrastructure

Objective: the `--lib` leg of the bounded feature pass executes the functions whose behaviour the
extra features can change, not the 5,477 that the sweep already executed under default features.

Dependencies: M001 (soft).

Deliverable boundary: a source-derived feature-gate map, a nextest filter built from it, a guard
that fails when a gated function is missing or the filter is over-broad, and a measured before/after
pair. The two gated families (`lsp_test_support`, `server_feature`) stay unconditional.

Exit conditions: every feature-gated function still runs; the accepted loss is stated in the plan's
closure (§ the feature pass is a configuration-compile gate, not a two-configuration behavioural
matrix for tests whose body cannot observe the configuration); `full` process count falls by at
least 4,000; the guard's self-test rejects both a dropped gate and an over-broad entry.

Deferred work: any test found to branch at runtime on `cfg!(feature = ...)` is added to the map
conservatively; proving the over-approximation minimal is a later refinement.

### M003 — Consolidate low-yield test binaries

Class: infrastructure

Objective: reduce the linked test-binary count without losing a test, an isolation boundary or a
platform gate.

Dependencies: M001 (soft).

Deliverable boundary: a written per-target disposition (merge or keep, with the reason), the
merges themselves, and the ownership/nextest/`verify.sh` updates a rename requires.

Exit conditions: binaries fall from 81 to at most 65; the test-function total is unchanged by the
merge; `full` is green; link time falls by at least five minutes; no new `threads-required`
override exists.

Deferred work: merging a crate's library unit tests into an integration family (they are different
targets by construction and are not in scope).

### M004 — Retire tests that prove nothing

Class: polish

Objective: remove the functions the audit can show prove no property of their own.

Dependencies: M001 (soft).

Deliverable boundary: the 13 identical-body groups' losers, the 13 `#[ignore]` measures (each
converted to an explicit manual probe or deleted), the 3 commented attribute spans, and the
derived/trivial band (60–200) after body-level triage. The two manifests shrink.

Exit conditions: at least 120 functions retired; both corpus guards pass with smaller manifests;
no security-relevant display/redaction test is removed (the excluded list is in the plan); `full`
green.

**Outcome (2026-12-08, corrected):** the floor is not reachable and the milestone is
**blocked**. Every named band was re-examined against the tree: the 13 duplicate
groups are all cross-crate with no removable loser, the three commented spans are
absent, the skip set reconciles at 39 live / 39 recorded, and the 13 `#[ignore]`
entries are legitimate manual probes. The derived/trivial band was a **name-based
proxy**, not an inventory, and its bodies assert real boundaries. Measured
retirements: **0**. See `plans/closure/test-suite-portfolio/004-status.md`. A future
pass needs a reproducible predicate and inventory before any body is touched.

Deferred work: the 39 skip-before-assert triage is a recorded list in the plan; entries whose skip
is a qualification gate stay.

### M005 — Collapse same-shape corpora into tables

Class: polish

Objective: turn 410 same-shape groups — one helper, one assertion, N literals — into case tables
with one labelled test per behaviour, keeping every boundary representative.

Dependencies: M004 (hard). M001 (soft).

Deliverable boundary: staged by risk tier (non-adversarial classifiers; adversarial corpora;
render/LSP); one group manifest recording survivor, collapsed cases and retained boundary cases;
assertions that still name the failing case.

Exit conditions: at least 400 functions collapsed; every group names its boundary representative;
a failure still prints the case label; `full` green.

**Outcome (2026-12-09): closed by owner acceptance at 329 collapsed against the 400
floor.** Ten corpora now carry labelled case tables (70 groups, 328 recorded removals),
the measured total
moved 19,389 → 19,060, and `scripts/check_test_consolidation.py` enforces the record with its
self-test. The shortfall is evidence, not effort: Tier C's 100-function estimate did not survive
`tui_render.inc`, where structural masking found two literal-only pairs among 114 functions and
the remaining 96 differ in fixture or asserted behaviour — the plan's own serialisation rule
exempts them — and the adversarial corpora are less uniform than the plan's sample. The collapse
also produced exactly one defect, an over-long `checkout_force` argv that its case label printed
by name; it was repaired and the crate's lib tests went 333/1 → 334/0. See
`plans/closure/test-suite-portfolio/005-status.md`.

Deferred work: the 889 shape-only assertion upgrades, owned by the postmortem-0001 follow-up.

## 8. Cross-cutting requirements

### Storage and migration

None. No storage, no migration, no `STORAGE_LAYOUT_VERSION`.

### Protocol and compatibility

None. No wire, DTO, command catalog or config key changes.

### Security and authorization

No new grant, no new path, no new process authority. The one security-relevant rule is a non-goal:
display/redaction tests are never retired by this line.

### Concurrency, cancellation, and recovery

Merging binaries must not merge two tests that require exclusive execution into one slot without
an override; the nextest profile is part of the review. The process-global-bus family
(`composed_two_agent_race_m011`) stays its own binary.

### Observability and audit

Every milestone records a before/after gate log pair (process count, wall time, binary count) and
quotes the log, not a recollection.

### Performance and resource use

The targets are execution count and link count, not per-test speed. The heavy families'
per-test cost (`core_daemon` 251 ms, `agent_loop` 179 ms) is measured and may be addressed inside
M003 where the same families are already being merged, but pool-sharing changes are a
correctness-sensitive change and need their own evidence.

### Documentation and operations

`architecture/testing.md`'s totals section becomes a pointer to the measured row and the bank;
`architecture/overview.md` carries the count; `docs/test-ownership.toml` follows renames;
`AGENTS.md`'s quick-start commands do not change.

## 9. Verification strategy

- Each milestone: `scripts/verify.sh quick` green, and the named guard's `--self-test` green.
- M002, M003, M005: `scripts/verify.sh full` green, with the before/after log pair recorded.
- M004: `scripts/verify.sh full` green; both corpus guards run with their self-tests.
- Every closure cites the process count from its own log, not from this roadmap.

## 10. Risks and decision points

**D1 — what is the feature pass for?** (owner, gates M002)

- (a) *A configuration-compile gate*: run only functions the extra features can change. Cost falls
  by ~5,477 processes; the default-configuration run of those tests is unchanged, and the feature
  configuration of a test whose body cannot observe it is not run.
- (b) *Run the library once under the widest feature set*: rejected. Eight `cfg(not(feature` sites
  in five production files (`src/plugin/loader.rs`, `src/plugin/service.rs`,
  `src/plugin/runtime/wasm.rs`, `src/git_service.rs`, `src/tool_advisor/mod.rs`) mean the negative
  configuration is a real code path; deleting its only execution would be a coverage loss.
- (c) *Leave it unchanged*: no cost reduction; the 22% redundancy is then a recorded, deliberate
  choice.

**D2 — which binaries are ownership boundaries?** (owner, gates M003). The plan classifies every
target; the owner confirms the keep list.

**D3 — how far may a corpus collapse?** (per-corpus, gates M005). One test per behaviour with a
case table trades failure attribution for count. The plan requires a case label in the assertion so
attribution survives; the owner decides whether any corpus is exempt.

**D4 — is a larger reduction required?** The identified, evidenced band is ~1,000–1,500 functions
(5–8%) plus the 5,477 redundant executions. A materially larger cut (e.g. halving the suite) cannot
be reached without changing the one-assertion-per-case policy across the 13,177 inline unit tests,
which this roadmap does not authorize and would need its own decision.

## 11. Completion definition

Met when:

1. the measured count and a banked ceiling exist and are enforced by a guard with a self-test;
2. `full` executes at most **19,100** processes (from 24,542) after M002, and at most **18,800**
   after M004 and M005;
3. the linked test-binary count is at most **65** (from 81);
4. the test-function total is at most **18,950** (from 19,389), with a stretch of 18,500 if M005
   lands at its upper band; the two milestones' own floors (80 and 400) already meet 18,950;
5. `quick` is still under three minutes and still executes no test;
6. no guard was weakened, and any accepted coverage loss is named in the milestone's record.

**Measured on the closing tree (2026-12-09):**

| # | Criterion | Measured | Outcome |
|---|---|---|---|
| 1 | measured count + banked ceiling + guard with self-test | 19,060 banked at 19,060; the guard fails in both directions and its self-test injects both | met |
| 2 | `full` at most 19,100 processes after M002, 18,800 after M004/M005 | M002's own scoped pass: **19,116** (16 over); the line's final `full`: **18,787** (18,543 + 107 + 137) | met at the close, missed at M002's checkpoint |
| 3 | linked test-binary count at most 65 | **62** (from 81) | met (M003) |
| 4 | test-function total at most 18,950 | **19,060** | **not met, and accepted as such by the owner on 2026-12-09** — the arithmetic assumed both floors; M004 landed 0 and M005 329 |
| 5 | `quick` under three minutes and executes no test | 145 `plain` guards in ~78 s plus `cargo check`; no test execution | met |
| 6 | no guard weakened; any accepted coverage loss named | no guard rule was relaxed to pass: the consolidation guard gained duplicate-group and schema rejection; `docs/comment-budget.toml` was re-banked, which **raised four per-file ratio ceilings and the corpus ratio 0.1283 → 0.1284** because removing code lowers the denominator (no absolute `max_comment_lines` rose); the one collapse defect was repaired, not accepted | met, with the bank's ceiling rise named |

The 19,100 interim figure in criterion 2 was derived from an inventory projection that was 16
processes optimistic; it is recorded here rather than met, and the close landed under the stricter
18,800 bound because M005 removed 329 functions from the sweep.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 measured inventory and banked ceiling | closed | `plans/implementation/test-suite-portfolio/001-measured-inventory-and-banked-ceiling.md` | `plans/closure/test-suite-portfolio/001-status.md` | none |
| M002 scope the feature-enabled pass | closed | `plans/implementation/test-suite-portfolio/002-scope-the-feature-enabled-pass.md` | `plans/closure/test-suite-portfolio/002-status.md` | none — the line's `full` run is green (`plans/closure/test-suite-portfolio/005-status.md` §4a) |
| M003 consolidate low-yield binaries | conditionally closed | `plans/implementation/test-suite-portfolio/003-consolidate-low-yield-test-binaries.md` | `plans/closure/test-suite-portfolio/003-status.md` | link-time pair not measured |
| M004 retire tests that prove nothing | blocked — accepted as the milestone's outcome when the line closed 2026-12-09 | `plans/implementation/test-suite-portfolio/004-retire-tests-that-prove-nothing.md` | `plans/closure/test-suite-portfolio/004-status.md` | no reproducible retirement band; the finding is the deliverable, not an open task |
| M005 collapse same-shape corpora | closed — the owner accepted **329** collapsed against the 400 floor on 2026-12-09; Tier C exempted on structural evidence | `plans/implementation/test-suite-portfolio/005-collapse-same-shape-corpora.md` | `plans/closure/test-suite-portfolio/005-status.md` | none outstanding; the 71-function floor gap is an accepted, measured outcome and the remaining corpora differ beyond literals |

**Line closed 2026-12-09.** M001, M002 and M005 are closed; M003 is conditionally
closed on its unmeasured link-time pair; M004 is closed as **blocked** — its finding
(zero retirements, because the evidenced band is empty) is the milestone's result
rather than an open task. The one unmet completion criterion, 4, was accepted by
the owner at the measured 19,060.

## Source verification

**2026-12-08** — every figure in §4 was re-measured at `1a1023fe3a9b13dddeb0f7249cff788c15356f43`
with `scripts/rust_test_scan.py` (19,389 functions; tree split; 410/1,404/994 same-shape groups;
13 duplicate groups; 94 same-name groups; 889/220 shape-only) and parsed from the recorded green
gate log of `39cbe3708` (18,872 / 81 binaries / 434.8 s; 5,670 / 3 binaries / 91.3 s; 5,477 repeats;
193 new; 85% under 50 ms; 52 binaries under 50 tests). `scripts/verify.sh quick` was **not** run for
this document; its figures are the ones `architecture/testing.md` records (2026-12-08 note) plus the
40–50 s guard-tier measurements in the same note. No test was executed.

**2026-12-09** — §11's measured column and §12's statuses were written from the line's own
closing log, not projected: `scripts/verify.sh full` (`==> guards: 262 passed, 0 failed`; sweep
`18543 tests run: 18543 passed (2 leaky), 12 skipped`; feature pass `107 passed` + `137 passed`),
`scripts/measure_test_portfolio.py` (19,060) and `scripts/check_test_portfolio.py` (ceiling
19,060). `scripts/verify.sh quick` was run and passed in 99 s. The 19,116 in criterion 2 is
M002's own scoped measurement, kept because it is that milestone's checkpoint evidence.