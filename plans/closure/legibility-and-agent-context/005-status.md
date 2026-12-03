# Legibility and Agent-Context Milestone Q005 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/legibility-and-agent-context/005-guard-surface.md`
Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Repository baseline reviewed: `d32161e87`
Implementation commits: the single workstream commit carrying Q001–Q007 on `feat/auto-20261128-eff72923`

## 1. Executive finding

Every guard on disk now runs in a gate. The 21 unwired guards are wired, none was
retired, and none was merged: the plan's merge hypothesis was inspected and
rejected because the pairs it named assert different properties over different
files. Five guards needed a repair before they could be wired honestly, and three
were passing while reading **zero** files — a guard that scans nothing cannot
fail, which is the same defect as a guard that is not wired, only quieter.

The gated metric for this milestone reads 0 (from 21 unwired) and 0 guards
without a self-test (from 18). Both numbers are scoped exactly as section 10
states, and the scope is narrower than the label suggests.

## 2. Requirement-to-evidence matrix

| Requirement (§13) | Evidence |
|---|---|
| Every guard on disk runs in a gate | `unwired_guards` 21 → **0**; 128 on disk, 128 in `scripts/verify.sh`, 112 in CI |
| CI runs nothing `quick` does not | 112 in both, **0** CI-only, 16 `quick`-only |
| A wired guard can fail on an injected defect | `wired_without_self_test` 18 → **0** over the 112-guard intersection; 119 of 128 guards carry `--self-test` |
| No guard weakened, narrowed or ignored | no assertion deleted; the three vacuous guards gained a non-empty-scan assertion |
| A vacuous scan is a defect, not a pass | §3: three guards asserted their scan set was non-empty |

## 3. Production implementation evidence

**Wiring.** All 21 unwired guards are invoked from `run_guards()`, each with its
`--self-test` immediately before the normal invocation, and the same pair is in
the CI workflow. Nothing was retired and nothing merged.

**Three vacuous guards.** `check_no_hardcoded_models.py` and
`check_tui_project_authority.py` globbed the deleted `src/tui/` tree;
`Path.rglob` over a missing directory yields nothing, so both passed by scanning
zero files. `check_policy_surface.py` had the same defect in its `TUI` root.
All three now assert their scan set is non-empty, and the policy surface scan
points at `crates/codegg-tui/src` (238 files) — clean once it reads anything.

**Five repairs required before wiring.** A stale path in
`check_projection_transport_lifecycle.py`; a stale singular literal in
`check_policy_surface.py`; three stale references in
`check_model_select_convergence.py`; a brace counter in
`check_execution_subject_ownership.py` that never reached depth 0, whose 20
findings were **all** inside `#[cfg(test)]`; and `check_sdm_compatibility.sh`,
which gained a `--self-test`. Two shell guards
(`check_provider_connections_m4_coverage.sh`,
`check_provider_connections_tombstone_compat.sh`) were parameterised as
`check_tree <root>` so the same assertions run against a fixture.

**One scanner.** Every guard that reads Rust source does so through
`scripts/rust_test_scan.py`. One guard still applied a regular expression to
Rust — `check_project_catalog_invariants.py`'s `_strip_rust_comments` — which
is what `architecture/testing.md` forbids; it now returns
`scan_source(source).code()`, so the comment spans are the scanner's and a
`//` inside a string literal is no longer stripped. Its output and its
`--self-test` are unchanged by the swap (9/9 checks, both self-test cases).

**Generators.** `generate_builtin_agents.py` and
`generate_subagent_names.py` accept `--check`, so a stale generated asset
fails a gate rather than requiring a human to remember to regenerate.

## 4. Verification executed

| Command | Result |
|---|---|
| `python3 scripts/audit_legibility.py --report` | `unwired_guards` 0, `wired_without_self_test` 0, `guards_on_disk` 128 |
| `awk '/^run_guards\(\)/,/^}/' scripts/verify.sh \| grep -oE 'scripts/check[-_][a-z0-9_.-]+\.(py\|sh)' \| sort -u \| wc -l` | 128 |
| `grep -oE 'scripts/check[-_][a-z0-9_.-]+\.(py\|sh)' .github/workflows/ci.yml \| sort -u \| wc -l` | 112 |
| `comm -23` / `comm -13` over the two sets | 16 `quick`-only, 0 CI-only, 112 both |
| `bash -n scripts/verify.sh` | OK |
| `python3 -c 'import yaml; yaml.safe_load(open(".github/workflows/ci.yml"))'` | OK |
| default output of all 18 newly self-tested guards, before vs after | byte-identical stdout, empty stderr, exit 0 |
| `scripts/verify.sh quick` / `full` | recorded in `plans/closure/legibility-and-agent-context/receipts.md` |

The local runs are local. CI is not claimed here.

## 5. Invariant review

No guard's assertion was deleted, narrowed or exempted: a guard that turned red
during wiring had its **cause** fixed, which is the finding, not the guard. The
two shell guards keep every original assertion verbatim and only gain a root
argument. The scanner consolidation removes a second opinion about where a
comment starts, which is the class of defect that made a guard disagree with the
compiler.

## 6. Failure and recovery review

Each of the 23 guards that gained a self-test also gained a case where the guard
must **not** fire — a comment naming the forbidden symbol, a registration inside
`#[cfg(test)]`, an `allowlisted` read function — so a self-test cannot be
satisfied by a guard that fails everything. Every one of the 21 newly wired
guards was run against the real tree before wiring, so the first gate run was
not the discovery.

## 7. Migration and compatibility review

No storage, schema or wire change. Two guard files changed their command line
(they now accept an optional root), and both keep their default behaviour when
given none.

## 8. Security review

The guards this milestone wired are the security-relevant ones: provider wire
boundary and cutover, approval router and reviewer, authorization matrix,
audit invariants, master-key resolver, remote trust policy, task-trigger
boundaries. Three of them were previously unenforced, and three more were
enforced over an empty file set. The master-key guard's self-test proves its
`rg()` reaches the fixture before "found nothing" is trusted.

## 9. Documentation and operations

`architecture/testing.md` gained `## Guard catalogue` (how to re-derive the
set, never scanning Rust with a regex, the two budgets, the retained duplicate,
the disposition manifests, the generators) and Q005's own section on one scanner
and one stripper. `AGENTS.md` states no guard count: it prints the derivation
command instead, so a count cannot drift from the gates.

## 10. Unresolved findings

- **medium** — the gated metric `wired_without_self_test` is defined over the
  guards that **both** gates run (112), not all 128. Nine of the 16
  `quick`-only guards carry no `--self-test`:
  `check_daemon_listing_authority.py`,
  `check_no_hardcoded_selection_colours.py`,
  `check_openai_endpoint_composition.py`,
  `check_provider_catalog_consistency.py`,
  `check_provider_resilience_ownership.py`,
  `check_provider_wire_boundary.py`,
  `check_provider_wire_cutover.py`,
  `check-client-boundary.sh`, `check-desktop-boundary.sh`.
  The metric reads 0 and is honest for what it measures; the 9 are outside its
  scope. Widening the metric is the durable fix and would re-open the ratchet.
- **low** — `check_approval_router.py` and `check_approval_reviewer.py` latch
  `in_test_cfg` on the first `#[cfg(test)]` and clear it only on a negative
  brace depth (the reviewer never clears it), so a prohibited call added **after**
  a file's test module is treated as test code. Tightening the latch changes what
  both guards report on the current tree, so it was left as a recorded finding.

## 11. Roadmap disposition

Q005 is closed. Q001's `unwired_guards` and `wired_without_self_test`
metrics are supplied by this milestone; Q006's guard table links here rather than
repeating a count.

## 12. Registry updates

The roadmap's milestone table moves Q005 to closed. No blocked plan named Q005 as
its blocker.
