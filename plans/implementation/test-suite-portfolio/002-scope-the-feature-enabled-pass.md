# Test Suite Portfolio Milestone 002 — Scope the Feature-Enabled Pass

Status: ready for handoff

Repository baseline: `1a1023fe3a9b13dddeb0f7249cff788c15356f43`

Source roadmap:

- `plans/subsystems/test-suite-portfolio-roadmap.md#7-milestones` (M002)

Long-term requirements:

- `plans/000-long-term-specification.md#29-system-invariants` — a gate may not claim coverage it no
  longer obtains.
- `plans/000-long-term-specification.md#30-completion-criteria` — closure evidence is executed
  verification, and the closure must name what changed about it.

Applicable ADRs:

- None. This is a verification-policy decision (D1), recorded in the roadmap; it changes no
  architecture contract.

Primary class: infrastructure

## 1. Objective

Make the bounded feature pass cost proportional to its **marginal** coverage: execute the test
functions whose behaviour the extra features (`server`, `plugins`, `lsp-test-support`) can change,
and stop re-executing the 5,477 that the default sweep already executed where no `cfg` can make the
configuration observable.

## 2. Why this milestone is ready

- The redundancy is measured, not suspected: the feature pass runs 5,670 executions across three
  binaries, and **5,477** of those names already ran in the default sweep. Only **193** functions are
  new: 56 feature-gated inline library tests, 88 `server_feature` and 49 `lsp_test_support`.
- The `--lib` leg exists for those 56, and the script says so: the comment in
  `scripts/verify.sh::run_full` records that omitting `--lib` would drop "43 gated on `server` and 8
  on `plugins`" (51 measured at `2c1953347`; 56 measured at this baseline).
- The scanner can attribute a test function's governing attributes and module, which is the input a
  mechanical selector needs. A hand-written list is explicitly forbidden by §7.
- No hard dependency. It touches only what the feature pass selects.

## 3. Current implementation evidence

`scripts/verify.sh::run_full` runs, after the workspace sweep:

```bash
cargo nextest run -p codegg --locked --features server,plugins,lsp-test-support \
  --profile subset --lib --test lsp_test_support --test server_feature
```

Measured from the recorded green gate log of `39cbe3708`:

| Leg | Executions | New vs sweep |
|---|---|---|
| `codegg --lib` | 5,533 | **56** |
| `server_feature` | 88 | 88 |
| `lsp_test_support` | 49 | 49 |
| **Total** | **5,670** | **193** |

The 56 inline names fall in eleven modules:

| Module prefix | Functions |
|---|---|
| `error::tests` | 11 |
| `server::ws` | 10 |
| `plugin::runtime` | 8 |
| `server::mdns` | 8 |
| `server::authz` | 5 |
| `server::perm_ids` | 4 |
| `server::scope` | 4 |
| `server::http` | 2 |
| `server::state` | 2 |
| `client::sdk` | 1 |
| `tool::git` | 1 |

Negative feature gates exist and are load-bearing: eight `cfg(not(feature` sites in five production
files — `src/plugin/loader.rs` (1), `src/plugin/service.rs` (3), `src/plugin/runtime/wasm.rs` (2),
`src/git_service.rs` (1), `src/tool_advisor/mod.rs` (1). This is why running the library only under
the widest feature set is rejected: it would delete the only execution of the negative configuration.

## 4. Invariants that must not regress

- **Every feature-gated test function still executes.** A function governed by
  `#[cfg(feature = ...)]` at function or module level is in the selector, always.
- **The selector is derived, never typed.** It comes from the scanner's attribute and module data.
  No hand-maintained name list, no regex over Rust.
- **The default sweep is unchanged.** All 5,477 keep running under default features; this milestone
  removes a *second* execution, not the first.
- **The two gated families stay unconditional.** `lsp_test_support` and `server_feature` are selected
  whole.
- **The loss is named.** The plan and the closure state the exact coverage change; a green run
  without that sentence is not closure evidence.
- **The guard can fail in both directions**: a dropped gated test and an over-broad entry.

## 5. Scope

### In scope

- A source-derived feature-gate map (feature-gated functions + a conservative over-approximation
  for tests whose production path mentions a feature `cfg`).
- A selector rendered from that map and passed to the `--lib` leg.
- A guard with a self-test, wired into the `plain` tier.
- A measured before/after pair and the accepted-loss statement.

### Explicitly out of scope

- Removing the feature pass, or moving its targets into the default sweep.
- Running the library once under the widest feature set (rejected; see §3).
- Proving the over-approximation minimal.
- Any production code change.

## 6. Required production changes

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

None.

### Frontend or operator surface

None.

### Security and authorization

None. No grant, path or process authority changes.

### Documentation and static guards

- A map producer that consumes `scripts/rust_test_scan.py` — either a new
  `scripts/test_feature_gates.py` or an additive mode on the scanner. It reports, per test function:
  the governing `cfg(feature = ...)` set, the module chain, and the file.
- A conservative over-approximation: any test function in a *module tree* whose production sources
  mention `cfg!(feature` or `cfg(not(feature` is included, whether or not its own attributes are
  gated. This is the safety margin and its size is reported.
- A selector renderer: `scripts/test_feature_pass_filter.py --format nextest-expr` (or the
  documented equivalent) that turns the map into the selector `scripts/verify.sh` passes to `--lib`.
  If the installed nextest cannot express the selector, **stop and report**; do not degrade to a hand
  list.
- `scripts/check_feature_pass_coverage.py --self-test`: fails when a gated function is absent from
  the selector, when the selector contains a test outside the over-approximation, or when a family
  leg is dropped. Its self-test injects each defect.
- `scripts/verify.sh::run_full`: the `--lib` invocation gains the generated selector.

## 7. Ordered work packages

### Work package A — Derive the map

Intent: know exactly which functions the extra features can change.

Required changes: the map producer above. It must classify, per function: `gated` (governed by a
`cfg(feature)`), `near-gated` (module tree mentions a feature `cfg` in production code), or
`ungated`.

Acceptance evidence: the map at this baseline reports the 56 gated inline functions exactly
(cross-checked against the 193-name diff in §3), and reports its `near-gated` count separately.

### Work package B — Render and wire the selector

Intent: the `--lib` leg runs the map and nothing else.

Required changes: the renderer and the one-line change in `run_full`. The rendered selector is
printed in the gate log so a reader can see what the leg selected.

Acceptance evidence: a dry run prints the selector; `--lib` executes exactly the mapped count.

### Work package C — Guard both directions

Intent: the selector cannot rot.

Required changes: the guard and its self-test; a `plain` entry in `run_guards`.

Acceptance evidence: deleting one mapped name makes the guard fail; adding one ungated name makes it
fail; the real tree passes.

### Work package D — Measure and record the loss

Intent: the closure can name what changed.

Required changes: a before/after gate log pair and the accepted-loss paragraph in the closure
record.

Acceptance evidence: the process count falls by at least 4,000; wall time falls by at least 60 s;
the two family legs still execute 137 functions.

## 8. Failure, cancellation, restart, and contention semantics

- If the map producer cannot parse a file, the guard fails and names the file; it never emits a
  partial selector.
- If the rendered selector is empty, the `--lib` leg is **not** silently skipped: the run stops,
  because an empty selector is a parser failure, not a clean result.
- If nextest rejects the expression, the gate fails; it does not fall back to the unfiltered leg
  (that would hide the defect and restore the cost).

## 9. Compatibility and migration

No data, wire or config compatibility surface. The selector is internal to the gate. A future
feature name must be added to the map producer's feature set; the guard fails until it is.

## 10. Required tests

### Focused unit tests

- The map producer and renderer are exercised by Python fixtures with known attributes, including a
  function-level gate, a module-level gate, a `cfg(not(...))` module and an ungated file.
- The guard's `--self-test` covers the three injected defects.

### Integration tests

The gate itself is the integration evidence: `scripts/verify.sh full` green with both family legs
and the filtered `--lib` leg.

### Restart and recovery tests

None.

### Contention and cancellation tests

None.

### Security and negative tests

- An ungated test placed inside the selector must be rejected (over-broad detection).
- A gated test omitted from the selector must be rejected (under-broad detection).

### Migration and compatibility tests

None.

## 11. Required verification commands

```bash
python3 scripts/rust_test_scan.py --validate
python3 scripts/test_feature_gates.py --format toml
python3 scripts/test_feature_pass_filter.py --format nextest-expr
python3 scripts/check_feature_pass_coverage.py --self-test
python3 scripts/check_feature_pass_coverage.py
scripts/verify.sh guards plain
scripts/verify.sh full
```

Record the `full` log's *Starting N tests across M binaries* lines and both `Summary` lines; do not
claim a reduction that the log does not show.

## 12. Documentation updates

- `architecture/testing.md` — the feature-pass paragraph states what the pass selects and why, and
  records that the two family legs are whole.
- `scripts/verify.sh`'s comment block — replaces the "51 gated" count with the map's own count and a
  pointer to the guard.
- No user-facing `docs/` change.

## 13. Acceptance criteria

1. The map producer reports the 56 gated inline functions and a separate `near-gated` count.
2. The rendered selector is derived, printed in the log, and executed by `--lib`.
3. `check_feature_pass_coverage.py --self-test` rejects an omitted gated test and an added ungated
   test.
4. `scripts/verify.sh full` is green; the feature pass executes at most the mapped count plus 137,
   a reduction of at least 4,000 processes from 5,670.
5. Both family legs still run 137 functions.
6. The closure record contains the accepted-loss paragraph naming the two configurations and what
   is no longer run under the second.

## 14. Stop conditions

- The scanner cannot express the governing attributes or module chain for a file the map needs.
- The `near-gated` over-approximation exceeds 1,500 functions: the saving no longer justifies the
  selector's maintenance, and the owner decides between D1(a) and D1(c).
- The installed nextest cannot express the selector.
- Any test is found to branch on `cfg!(feature = ...)` **inside its body** and cannot be attributed
  mechanically.
- A production `cfg(feature)` path has no test in either configuration.

## 15. Closure evidence required

- The map output and its `gated` / `near-gated` / `ungated` counts.
- The rendered selector, quoted from the gate log.
- The guard's self-test output and the real guard's output.
- Before/after `full` logs: process counts per leg, wall times, and the two families' counts.
- The accepted-loss paragraph, naming exactly which configuration is no longer exercised for the
  5,477 functions.

## 16. Handoff notes

- The 5,477 are **not** waste: they are the default-configuration execution of functions that also
  compile under the feature set. The change is that the second configuration stops claiming to be a
  behavioural matrix for functions that cannot observe it.
- Do not merge the two family legs into the selector; they exist to compile the feature-gated
  integration code and are already whole.
- The current script comment's "43 gated on `server` and 8 on `plugins`" is stale by five functions
  at this baseline. Replace it with the map's count rather than editing the number by hand.

## Source verification

**2026-12-08** — the 5,670 / 5,477 / 193 split and the eleven module counts come from the recorded
green gate log of `39cbe3708` parsed by name; the 56-function cross-check is the same diff. The eight
`cfg(not(feature` sites were grepped at `1a1023fe3a9b13dddeb0f7249cff788c15356f43`. No test was
executed and `scripts/verify.sh` was not run for this plan.