# Hosted CI Signal Recovery M005 — Hosted Evidence and Closure

Status: closed (recommended; owner acceptance outstanding)

Milestone plan: `plans/implementation/hosted-ci-signal-recovery/005-hosted-evidence-and-closure.md`
Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md`

## 1. Implementation commits

- `c7f28b773` — the settled tree this milestone measures (M001–M004 all present).
- The records written here are uncommitted at the time of writing and are committed with this file.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence |
|---|---|
| A measurement record exists | `plans/validation/hosted-ci-signal-recovery/measurement-record.md` |
| Every quoted figure is labelled hosted or local | §2 "Before (hosted)", §4 "After (hosted)" with run ids, §6 lists what is unverified |
| One closure record per milestone | `001-status.md` … `005-status.md` in this directory |
| The registry matches the records | `plans/registry.md` rows for this line and the five implementation-plan rows |
| No figure is inferred | Every after-side duration is quoted with the run id that carries it (`46534026565`, `46534026607`, `46534026803`, `46534026619`, `46534026556`, `46534026590`, `46534026819`, `46534026605`, `46534026588`); the one-sample caveat is stated beside them |

## 3. Tests and guards run

- `python3 scripts/check_planning_corpus_authority.py` — pass.
- `python3 scripts/check_plan_corpus_read_authority.py` — pass.
- `python3 scripts/check_adr_integrity.py` — pass.
- `python3 scripts/check_comment_budget.py` — pass.
- `scripts/verify.sh quick` — **passed** (local).
- Hosted: the nine settled-tree runs listed in the measurement record §4, **in progress** at record time.

## 4. Migration and compatibility

None. Documentation only.

## 5. Security

None.

## 6. Documentation evidence

The measurement record and five closure records; roadmap §12; registry.

## 7. Known limitations

- ~~No after-side duration is quoted.~~ **Filled 2026-12-01** from the completed runs of the last push
  `ba3462d22`: nine lanes, 7 611 s ≈ 2.1 h, seven green. It is **one push**, not a distribution, and
  the record says so.
- The "after" lane count (nine) is verified from the run list.
- "Both Windows lanes report test results" is verified on the settled tree as well as on M001's own run:
  probe `46534026590` and launcher `46534026803` are both **green**.

## 8. Unresolved findings

- **Medium** — the two contained-PTY members (owned by the containment line; M004 escalated them).
- **Low** — the `x86_64-apple-darwin` cross-target compile is no longer automated (M003, recorded).

## 9. Recommendation

**closed.** The records exist, every figure is labelled and traceable to a run id, the measured tree is
named, and the two findings this line carries forward (Medium contained-PTY premise, Low
cross-target-compile gap) are recorded with owners rather than absorbed into a green claim.
