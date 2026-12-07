# Closure evidence completion corrective E011 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/011-corpus-citations-and-final-gate.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md`
Repository baseline reviewed: `79e900e3f`
Implementation commits: `79e900e3f` — the citation corrections and the gate. The gate itself changed no file.

## 1. Executive finding

All five work packages are satisfied. Two records attributed symbols to paths
that do not define them; both now carry a dated block with the old sentence
quoted and the corrected attribution, and neither conclusion changed. The
owner's branch (i) for E007 criterion 1 was already recorded on 2026-12-05. The
receipts measurement is recorded with the rule that governs any prune. The full
gate is green on this tree, stage by stage, and no stage's result was inherited
from another commit.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | E007's two citations resolve | `plans/closure/closure-evidence-completion-corrective/007-status.md`, `### Citation correction (2026-12-07)`: `dto_to_message` is defined in `crates/codegg-core/src/protocol_conversions.rs` and called from `crates/codegg-tui/src/commands/sessions.rs::dtos_to_messages`; `PartData` is defined in `crates/codegg-protocol/src/dto.rs`, and `crates/codegg-protocol/src/projection/dto.rs` defines no `PartData`. | Met |
| B | E003's citation names the definition and the caller | `plans/closure/delegated-run-observability-and-recovery-corrective/003-status.md`, `## 16. Citation correction (2026-12-07)`: definition `src/core/daemon_refresh.rs::projection_snapshot_for_session`, production caller `src/core/daemon_projection.rs`. The record gains the `## Source verification` note it lacked. | Met |
| C | E007 criterion 1's wording is the owner's decision | Branch (i) chosen 2026-12-05 and already written: the plan's §8 carries `Correction 1`, the record's §5 records the decision and its consequence, and the E007 registry row reads the same word. This pass changed none of it. | Met |
| D | The final gate, reported stage by stage | `scripts/verify.sh full` on `79e900e3f`, log `/private/tmp/gate-full-79e900e3f.log`: see §4. | Met |
| E | The receipts measurement and the prune rule | §5. | Met |

## 3. Production implementation evidence

No production code changed for this milestone. Work packages A, B and E are
record edits; C was discharged by the owner's amendment; D runs the repository's
own gate. The gate's own subject did change under it: A003 WP-A's
`src/context/projection.rs` and `src/tool/task.rs` envelope work, and its
`src/context/mod.rs` assertion, and the earlier `753a386aa` documentation
commits, are all inside this tree.

## 4. Verification executed

`CARGO_BUILD_JOBS=2 scripts/verify.sh full` from `79e900e3f`, exit 0. Each stage
separately:

| Stage | Result |
|---|---|
| quick tier — every guard and its `--self-test`, then `cargo check --workspace --all-targets --locked` | `Quick verification passed.` |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | passed, no warning survived `-D warnings` |
| `cargo build -p codegg-sandbox-helper --bin codegg-sandbox-helper` | passed (the sandboxed integration tests load it from the profile directory) |
| `cargo nextest run --workspace --locked --profile ci` | **18 823 tests run: 18 823 passed, 12 skipped**, 471 s |
| bounded feature pass — `-p codegg --features server,plugins,lsp-test-support --profile subset` | **5 635 tests run: 5 635 passed (1 leaky), 5 skipped**, 146 s |
| `Full verification passed.` | exit 0 |

A first gate run at `753a386aa` stopped in the sweep at 1308/18823 on
`context::tests::test_projection_short_success_passthrough`, which still
asserted the envelope's old contradiction. It was fixed at `79e900e3f` (the
assertion rewritten, quoted in that commit's body) and re-measured on this tree
rather than inherited. The earlier green run at `d54c2c1cd` reported 18 818
passed; this tree reports 18 823, the five new tests being A003 WP-A's two
envelope assertions plus the three that replaced the contradictory one.

## 5. The receipts measurement and the prune rule

Measured 2026-12-07 with `du -sm` over `plans/closure/*/receipts`:

| Directory | Size |
|---|---|
| `plans/closure/session-panel-information-and-snippet/receipts` | 961 MB |
| `plans/closure/sessionless-workspace-authority-corrective/receipts` | 11 MB |
| `plans/closure/tui-absence-and-box-behaviour-corrective/receipts` | 8 MB |
| `plans/closure` in total | 1002 MB |

The plan's 302 MB figure is superseded by this measurement; the directory grew
with the P001 frame receipts, which are untracked.

**The rule.** Before any prune, resolve every reference to the directory in
`plans/`. A frame JSON embeds absolute paths, so a receipt is evidence a later
record may cite by name; a cited directory is evidence and is not deleted.
Nothing was removed by this pass.

**The guard cost, out of scope here.** `scripts/check_tui_render_cost.py`'s
`_self_test` copies the tree once per injection via `_copy_tree`, which excludes
`target`, `.git` and `node_modules` but not `plans/`. At 961 MB of receipts that
copy dominates the guard's runtime and is the reason the quick tier spends many
minutes on that one check. Making the copy skip receipts is a change to the
guard, and a guard is not weakened to make a suite faster, so the question is
named here and left to whoever owns that guard.

## 6. Failure and recovery review

One gate stage failed on the first run and was repaired, not reported as green.
The repair is recorded with the assertion quoted in the commit body. No stage
was skipped.

## 7. Migration and compatibility review

None. Record edits only.

## 8. Security review

None. No credential was used by this milestone and no secret appears in any
record.

## 9. Documentation and operations

Both corrected records keep their original prose and gain a dated block that
quotes it. `## Source verification` lines state what was re-checked and when.
Line numbers pinned by older records were not refreshed.

## 10. Unresolved findings

- **Low** — the quick tier's `check_tui_render_cost.py --self-test` copies the whole tree per injection, and the 961 MB receipts directory makes that the slowest step in the guard phase. Named, not changed.

## 11. Roadmap disposition

E011 closes. With E010 closed in the same pass, the closure-evidence corrective
has E008 and E009 outstanding and nothing else.

## 12. Registry updates

- E011 moves from `ready` to `closed`.
- The closure-evidence subsystem summary counts E011 among the closed and names E008 and E009 as the remainder.
- Unblock audit: nothing in the registry named E011 as its hard dependency. The
  E007 row is unchanged, because branch (i) was already recorded there and this
  milestone re-records rather than re-words it.

## Source verification

2026-12-07: the three citations were re-checked against source at `79e900e3f` —
`crates/codegg-core/src/protocol_conversions.rs::dto_to_message`,
`crates/codegg-protocol/src/dto.rs::PartData`,
`src/core/daemon_refresh.rs::projection_snapshot_for_session` and its caller in
`src/core/daemon_projection.rs`. The gate results are this tree's own log, not a
figure carried from another commit. The receipts sizes were measured the same
day.