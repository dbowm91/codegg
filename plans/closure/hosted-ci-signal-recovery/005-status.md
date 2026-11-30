# Hosted CI Signal Recovery M005 — Hosted Evidence and Closure

Status: conditionally closed (recommended; owner acceptance outstanding)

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
| No figure is inferred | The after-side durations are marked **pending**, with the run ids that carry them |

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

- **No after-side duration is quoted.** The settled-tree runs had not finished. The record names their
  ids so a later reader completes the table from fact.
- The "after" lane count (nine) **is** verified, from the run list of `c7f28b773`.
- The line's own completion definition is met for lane count, duplicate invocation, fixture margins and
  the existence of a measurement, and **not** met for "both Windows lanes report test results" as a
  final state — that was verified for M001's own run, not for the settled tree.

## 8. Unresolved findings

- **Medium** — the two contained-PTY members (owned by the containment line; M004 escalated them).
- **Low** — the `x86_64-apple-darwin` cross-target compile is no longer automated (M003, recorded).

## 9. Recommendation

**conditionally closed.** The records exist and are honest; the missing condition is the completed
hosted run of the settled tree, which is a fact a later reader can obtain from the run ids rather than
from an estimate.
