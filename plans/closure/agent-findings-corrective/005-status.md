# Closure evidence: agent-findings corrective A006 — Closure Status

Status: **closed**
Source implementation plan: `plans/implementation/agent-findings-corrective/005-workspace-codegg-retention.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `7983b4165` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

The claim was that `.codegg/` grows without bound. The adjudication
narrowed it, and the narrow claim is the one that is repaired: the tree
already declares a retention policy for the artifact cache and never
applied it, and the test-run log tree had no policy at all.

Three of the three work packages are met. The artifact cache and the
test-run log tree are reclaimed in production on the policy the tree
already declares, the sweep runs at the daemon's turn boundary, and no
agent-authored file is reclaimed.

The repair is deliberately narrow. It reaches exactly two machine-written
caches and names them. `skills/`, `agents/`, `goals/`, `worktrees/`,
`codegg.jsonc` and the durable stores are structurally out of reach.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | The artifact cache is reclaimed in production | `src/workspace_cache.rs::gc_workspace_caches` calls `src/context/artifact.rs::gc_context_artifacts_dir` behind a cheap mtime-and-size gate, so a turn pays for a directory listing and not for a parse of every artifact. Tests: `an_aged_artifact_is_reclaimed_and_a_fresh_one_is_kept`, `a_fresh_file_with_an_aged_record_survives_the_gate`. Live: the lane's own daemon log carries `workspace caches reclaimed` with `reclaimed=2`. | Met |
| B | The test-run log tree is bounded | `src/workspace_cache.rs::gc_test_run_logs` reclaims the run directories oldest-first under the same caps and protects a directory the legacy index still points at. Tests: `an_aged_run_directory_is_reclaimed_and_a_fresh_one_is_kept`, `a_run_directory_the_index_points_at_is_kept`. | Met |
| C | The sweep runs where the run is | `src/core/daemon_turns.rs` calls the sweep at the turn boundary, where the turn's authoritative `execution.workspace_root` is bound. Live: two turns in one session, each logging the reclaim. | Met |
| — | No agent-authored file is reclaimed | Test `agent_authored_files_under_dot_codegg_are_never_touched`. Live: `.codegg/skills/git/SKILL.md`, `.codegg/agents/build.toml` and `.codegg/codegg.jsonc`, all dated 2020-01-01, are still present after both turns. | Met |

## 3. Production implementation evidence

The new module `src/workspace_cache.rs` carries the sweep. It reuses the
caps `src/context/artifact.rs` already declares —
`MAX_ARTIFACT_AGE_DAYS` (7) and `MAX_ARTIFACT_TOTAL_BYTES` (100 MB) — and
declares no second window.

The artifact cache's own rule keeps its own implementation: the metadata
record carries `created_at_ms`, and the reclaim reads that. The gate in
front of it is a cheap mtime-and-size check, so a fresh-mtime file whose
record is aged survives the gate, which is what the second test of WP-A
asserts.

The test-run log tree has no metadata record, so its rule is the file's own
modification time, taken over the newest file in the directory. The
reclaim is oldest-first and stops at the cap rather than emptying the tree.
A run directory the legacy index still names is protected, so the index
never names a directory that is gone, and `index.json` itself is not a
run directory and is never reclaimed.

The hook sits in `src/core/daemon_turns.rs` immediately after the turn's
`execution.workspace_root` is bound. The sweep is best-effort: an I/O
error ends it and leaves the files in place, and a reclaim that frees
nothing logs nothing.

## 4. Verification executed

```
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- workspace_cache
                                                            # 5 passed, 0 failed
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- the_toast_box_paints_an_opaque_theme_background
                                                            # 1 passed, 0 failed
python3 scripts/check_comment_budget.py                      # all checks pass
python3 scripts/check_first_party_skills.py                  # all checks pass
python3 scripts/check_test_assertion_quality.py              # all checks pass
python3 scripts/check_test_duplication.py                    # all checks pass
python3 scripts/check_writer_disposition.py                  # 72 roots, 19 writer tools, 40 writer modules
python3 scripts/check_toast_disposition.py                   # 524 sites across 55 files
cargo fmt --check                                           # clean
```

The closing gate is **owed, not claimed**: `scripts/verify.sh full` has not
been run on the commit that carries this record, and the results above are
the ones this record asserts. The gate's outcome is added here as a dated
block once it is measured on this tree, and it is not inherited from an
earlier commit.

The live lane is
`plans/closure/agent-findings-corrective/receipts/a006-retention-lane-20261208T063800Z.json`,
with the frame and the three listings it captured. It ran in an isolated
home and daemon home under `/private/tmp`, against a binary built from
this tree, on `opencode_go/deepseek-v4.1-flash`.

**The lane's answers cannot be the prompt's own text.** Each turn asked
for a token the prompt does not contain — `CEDAR-88` and `MAPLE-12` —
so each answer can only come from the model, and every `tui-test` step
reported exit 0. The lane ran with `RUST_LOG=info`, so the daemon's own
log carries the sweep's line rather than an inference from the listings.

**The sweep is not a one-time bind.** The second aged artifact and the
second aged run directory were created *after* the first turn had already
run, and the second turn reclaimed them too. The daemon's log carries
`workspace caches reclaimed` twice, once per turn, each with
`reclaimed=2`.

**Nothing agent-authored was touched.** The three agent-authored files are
still present after both turns, with their 2020-01-01 dates intact.

## 5. Invariant review

- One policy. The caps are the ones the tree already declares; this pass
  declares no second window.
- An agent-authored file is never reclaimed. The sweep names two
  directories and reaches nothing else.
- A durable store is not age-deleted.
- The reclaim is bounded and oldest-first, and it stops at the cap.
- A failed reclaim never fails the turn.
- No guard was weakened and no test was removed, narrowed or ignored.
- The comment budget was not raised: the corpus is at
  142720/142769 comment lines and 1274480/1274482 comment words, and the
  new module carries no comment at all.
- Every lane used an isolated `HOME` under `/private/tmp`.

## 6. Source verification

2026-12-08 — the three work packages, the five regression tests, the two
contract documents and the lane were checked on this tree. The plan is
`plans/implementation/agent-findings-corrective/005-workspace-codegg-retention.md`,
the contracts are `architecture/context-ledger.md` and
`architecture/test_runner.md`, and the lane's receipt is named in §4.

## 7. Closing gate amendment — 2026-12-08

The §4 statement that the closing gate was owed is superseded by this measured result. `scripts/verify.sh full` on `f308a03b2239df1425a3814f8f0ab311b2e18d41` ended with `GATE_EXIT=0` and `Full verification passed.`; the log is `/private/tmp/gate-full-f308a03b.log`.

- Nextest workspace sweep: **18,859 passed, 12 skipped** in 417.290 s.
- Bounded feature pass: **5,666 passed, 5 skipped** in 88.761 s.

The implementation and test-fixture tree passed the required closing gate; these dated closure-record and registry edits do not change code. No unresolved high- or medium-severity finding remains. A006 is **closed**.

Registry unblock audit: no other registered plan depends on A006, so this closure unblocks nothing.
