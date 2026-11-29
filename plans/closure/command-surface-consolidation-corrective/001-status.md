# Command Surface Consolidation M001 — Closure Status

Status: **conditionally closed** (2026-11-29). The static deliverables landed, but there is no passed hosted CI run for this worktree; this record does not claim strict closure.

Source implementation plan: `plans/implementation/command-surface-consolidation-corrective/001-census-and-guard.md`

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M001.

Repository baseline reviewed: `77f32ebe` (2026-11-28). Implementation commit: `f6e0ec043`.

## 1. Executive finding

M001 added the source-derived census and extended the existing catalog guard. It changed no user-visible command. Commit `f6e0ec043` changed `architecture/command.md`, `docs/command-surface-exemptions.toml`, the M001 plan and roadmap, `scripts/check_command_catalog_ownership.py`, and `scripts/command_surface_census.py`; its diff touched no file under `src/`, `crates/codegg-core/src/`, or `crates/codegg-tui/src/`.

The guard was already called by `run_guards()` before M001 and remains wired in `scripts/verify.sh:88-91`; M001 did not change that file. The initial manifest held 69 entries: 50 unserved forms, 9 unexecutable rows, 2 stubs, 1 duplicate, and 7 out-of-guard rows. It did not mean M001 found nothing. Later dispositions removed those defects; the current `docs/command-surface-exemptions.toml` has one entry, `start_turn`, owned by M002.

## 2. Acceptance criteria (plan §13, `plans/implementation/command-surface-consolidation-corrective/001-census-and-guard.md:244-268`)

| Criterion | Result and evidence |
|---|---|
| 1. One command prints the census matching the plan's tables. | **Met.** `scripts/command_surface_census.py` derives and sorts rows through the guard's shared parsers. The plan's baseline table records 167 composer rows (160 Builtin, 5 Dialog, 2 Template), 159 catalog ids and dispatch arms, 75 effect rows, 50 unserved forms, 9 unexecutable rows, 2 stubs, and 1 duplicate. No raw baseline output was reproduced in this review; the figures above were taken from the plan's baseline table. |
| 2. The guard rejects each of five injected defects and passes the real tree through the manifest. | **Met.** M001's guard self-test defined B1–B5, among 15 injected defect classes; B5 removes an out-of-guard exemption in a synthetic tree and requires rejection. The current real-tree guard passed, and its current self-test passed all 20 classes. |
| 3. The manifest enumerates 50 / 9 / 2 / 1 / 7 defects, each owned. | **Met.** The manifest at `f6e0ec043` had 69 entries in exactly those categories with owners. M003 removed the duplicate and unexecutable rows; M004 removed its stub and session/process defects; M005 deleted the out-of-guard class; M007 disposed of its effect-route gaps. The current single M002 entry is not M001's original finding set. |
| 4. The milestone diff touches none of the three source trees named in the plan. | **Met.** `git diff f6e0ec043^ f6e0ec043 -- src/ crates/codegg-core/src/ crates/codegg-tui/src/` returned no paths. |
| 5. `scripts/verify.sh quick` is green. | **Not met as auditable M001 evidence.** No M001-specific quick output was retained or verified here; this review did not run it. Later workstream records report local quick passes, but that gate does not run tests or clippy. |

## 3. Closure evidence and limits

The current read-only census exited 0 and reported 88 catalog identities / composer rows; the current guard printed `command catalog ownership: clean`; `--self-test` printed that all 20 injected classes were rejected. At M001 landing, the self-test source reported 15 classes, including B1–B5. The current census is not a replay of baseline `77f32ebe`.

The landing manifest had the 69 entries above. The current manifest has one `start_turn` / M002 entry. The later correction `18b3588eb` fixed `architecture/command.md` and its pin: the cached catalog has 88 rows (one per catalog identity), served by 82 `BuiltinSlashAction` variants; do not treat 82 as the cached-row count.

No quick run, test suite, clippy run, or hosted CI run was performed for this closure review. `scripts/verify.sh:705-718` shows that quick runs guards and workspace `cargo check`, not tests or clippy. Later commits `dee5df306` cleared clippy findings and `18b3588eb` corrected the orphaned `/plugin` routes and stale lib-test assumptions. Thus earlier “quick is green” claims were not evidence that tests or clippy passed; this is a gate limitation, not a defect in M001. No hosted CI run has passed for this worktree.

The §15 baseline census stdout and M001-specific quick stdout were not reproduced in this review; the exact M001 quick result could not be verified. Whether the 50 local handlers performed what their descriptions claimed was not verified; plan §15 assigned that measurement to M002.

## 4. What this milestone did not establish

The guard is a static check: it detects catalog/registry/route-shape mismatches, but proves nothing about whether a handler does what its description claims. That behavioral measurement belonged to M002.

## 5. Registry disposition

`plans/registry.md` remained parent-owned and was not changed in this deliverable. It should retain the required **conditionally closed** status until hosted CI evidence exists.
