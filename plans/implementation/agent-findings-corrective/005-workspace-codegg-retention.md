# Workspace `.codegg/` retention (A006)

Status: **ready**. Registered 2026-12-08.
Repository baseline: `a9260af2b` on `feat/auto-20261128-eff72923`.

Source record: the owner's acceptance document
`/Users/davidbowman/projects/screenshots/current_issues.md`, whose "What is
still open" list names `.codegg/` retention as not met. The claim itself is
A003's adjudication row 16, carried forward by
`plans/closure/agent-findings-corrective/002-status.md` §6 (S11.8) and
recorded — not repaired — by `plans/closure/agent-findings-corrective/004-status.md`
§2.

Prior passes: `plans/implementation/agent-findings-corrective/001-p0-p3-corrections.md`
(A002), `.../002-second-report-reproduced-defects.md` (A003),
`.../003-third-report-corrections.md` (A004),
`.../004-provential-surface-corrections.md` (A005).

Applicable contracts: `architecture/context-ledger.md` (the artifact cache and
the retention policy it declares), `architecture/test_runner.md` (the test-run
log tree and the legacy index that points into it).

## 0. What this pass covers

| Origin | Claim | State on this tree |
|---|---|---|
| A003 row 16 / S11.8 | `.codegg/` grows without bound | reproduces: the tree declares a retention rule for `context_artifacts` and nothing invokes it, and the test-run log tree has no rule at all |

## 1. Adjudication

The claim is narrow, and the narrow claim is the one that is repaired.

- **What the tree already declares.** `src/context/artifact.rs` publishes
  `MAX_ARTIFACT_AGE_DAYS` (7) and `MAX_ARTIFACT_TOTAL_BYTES` (100 MB) and
  `gc_context_artifacts_dir`, which reclaims oldest-first under both caps.
  The bound is therefore specified; this pass does not invent a window.
- **What is missing is enforcement.** `gc_context_artifacts_dir` has no
  production caller: the only call site is the test beside it. The rule
  exists; the run never applies it.
- **What the claim also names.** The A003 adjudication recorded "no
  retention for test runs or context artifacts was found". The test-run log
  tree — `<workspace>/.codegg/test-runs/<timestamp>-<short-uuid>/` — has no
  rule at all, and the legacy index beside it is bounded to
  `MAX_INDEX_ENTRIES` (100) entries while the directories it points into
  are not bounded.
- **What is out of contract.** `.codegg/` also holds agent-authored state
  (`skills/`, `agents/`, `goals/`, `worktrees/`, `codegg.jsonc`) and
  stores whose own documents call them durable (`runs/`,
  `research/`, `python_sources/`, `python_runs/`). None of them is
  reclaimed here, and no agent-authored file is deleted to satisfy the claim.

## 2. Objective

A run leaves the workspace's machine-written caches bounded: the artifact
cache and the test-run log tree are reclaimed on the policy the tree already
declares, and nothing else under `.codegg/` is ever touched.

## 3. Invariants that must not regress

- **One policy.** The age and size caps are the ones
  `src/context/artifact.rs` already declares. No second window is declared
  anywhere.
- **An agent-authored file is never reclaimed.** The sweep reaches exactly
  two directories and names them; `skills/`, `agents/`, `goals/`,
  `worktrees/`, `codegg.jsonc` and every other entry under `.codegg/` are
  structurally out of reach.
- **A durable store is not age-deleted.** `runs/` keeps its records; the
  legacy test-run index keeps its entries; the RunStore stays authoritative.
- **The reclaim is bounded and oldest-first.** A sweep removes the oldest
  first, and it stops at the cap rather than emptying the cache.
- **A failed reclaim never fails the turn.** The sweep is a bounded
  best-effort; an I/O error stops the sweep and leaves the files in place.

## 4. Work packages

### WP-A — the artifact cache is reclaimed in production

`src/context/artifact.rs::gc_context_artifacts_dir` keeps its own rule and
its own test. The new `src/workspace_cache.rs` calls it, behind a cheap
mtime-and-size gate so the common turn pays for a directory listing and not
for a parse of every artifact.

Acceptance evidence: a test asserting that an aged artifact is reclaimed and
a fresh one is kept, and a test asserting the gate does not run the precise
sweep when nothing is reclaimable.

### WP-B — the test-run log tree is bounded

The run directories under `<workspace>/.codegg/test-runs/` are reclaimed
oldest-first, by the same caps. A run directory the legacy index still points
at is protected, so the index never names a directory that is gone.

Acceptance evidence: a test asserting that an aged run directory is
reclaimed, that a fresh one is kept, and that an indexed run directory is
kept.

### WP-C — the sweep runs where the run is

The daemon's turn boundary — `src/core/daemon_turns.rs`, where the turn's
authoritative `execution.workspace_root` is bound — sweeps the workspace
before the turn runs its tools.

Acceptance evidence: a lane in which an aged artifact and an aged test-run
directory are gone after a turn, and an agent-authored file beside them is
untouched.

## 5. Required verification

```bash
cargo test -p codegg --lib --locked
cargo test -p codegg-tui --lib --locked
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_writer_disposition.py
cargo fmt --check
scripts/verify.sh full
```

## 6. Acceptance criteria

- The artifact cache and the test-run log tree are reclaimed on the declared
  policy, in production, on a run.
- No agent-authored file and no durable store is reclaimed.
- A regression test fails before each repair.
- No comment-budget ceiling is raised, no guard weakened, no test removed,
  narrowed or ignored.
- `scripts/verify.sh full` green on the closing commit.

## 7. Stop conditions

- The reclaim would reach a path this plan does not name.
- The sweep would need a window the tree does not already declare.
- The turn's latency would depend on the size of the artifact cache.
- The full gate is red at baseline for a reason outside this plan: report it
  and keep the package landed rather than reverting a correct change.

## 8. Closure evidence required

- A dated block per package in
  `plans/closure/agent-findings-corrective/005-status.md` naming the commit
  and the test that proves the fix.
- The lane's receipt, naming the files that were reclaimed and the file that
  was left alone.
- The registry row moved to `closing`, then `closed`, with the gate
  result.

## 9. Handoff notes

- The claim survived two corrective passes because the repair it asked for
  was a policy question, not a code question. The adjudication is the
  finding: the tree already declares the window and never applies it.
- The sweep is deliberately narrow. A broader sweep over the workspace's
  `.codegg/` would reach stores whose own documents call them durable, and
  that is a separate decision with a separate owner.
