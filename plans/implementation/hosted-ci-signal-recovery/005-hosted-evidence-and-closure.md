# Hosted CI Signal Recovery Milestone M005 — Hosted Evidence and Closure

Status: ready for handoff

Repository baseline: `b352ed491` plus M004 (fixtures) — the settled tree this milestone measures

Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md#m005--hosted-evidence-and-closure`

Long-term requirements: `plans/000-long-term-specification.md` §4.7; `plans/003-planning-process.md`
§2.5 (closure records).

Applicable ADRs: none.

Primary class: **infrastructure**.

---

## 1. Objective (one bounded outcome)

A measurement record and one closure record per milestone exist, every quoted figure is labelled
hosted or local, and the registry matches the records.

## 2. Why this milestone is ready

M001–M004 are implemented. M001 has hosted evidence; M002–M004 are implemented and locally verified,
and this milestone's own run supplies the settled-tree figure.

## 3. Current implementation evidence

### 3.1 Before (hosted, measured on `main`'s run history at `4f46a948a`)

| Lane | Runs | Failures | Mean | Max |
|---|---|---|---|---|
| `CI / verify` | 17 | 6 | 1938 s | 2329 s |
| Linux M004 process and IPC | 12 | 4 | 2308 s | 2889 s |
| Windows process launcher | 8 | 1 | 1645 s | 2193 s |
| Desktop E2E | 10 | 3 | 1187 s | 1749 s |
| Shared checkout macOS | 6 | 2 | 1179 s | 1415 s |
| Windows native probe contract | 3 | 1 | 757 s | 980 s |
| Linux C006 protected mount | 2 | 0 | 551 s | 592 s |
| Linux sandbox grants | 1 | 0 | 480 s | 480 s |
| Linux Git object CoW | 1 | 0 | 202 s | 202 s |

Aggregate ≈ 9.8 ks ≈ **2.7 hours** of runner time per push. Eighteen workflow files; nine lanes.
Measured queue time 0 everywhere.

### 3.2 After (to be measured on the settled tree)

Nine workflow files. The per-push request is the sum of the runs the settled tree actually starts,
read from one push's run list and durations. **M004 removes no lane**, so the expected saving is lane
count and duplicate invocation only; the measurement says what it is rather than what it was hoped
to be.

## 4. Invariants

- **Hosted truth is claimed only from a hosted run**, quoted with its run id. Local results are
  labelled local.
- **A milestone whose evidence is local-only is `conditionally closed`, never `closed`.**
- **No closure record is written by a milestone about itself.** These records are written here
  because M005 owns closure for the line; M005's own record states what M005 did and did not verify.
- **D4** — a retired lane's historical run may still be cited.

## 5. Scope

### In scope

- `plans/validation/hosted-ci-signal-recovery/measurement-record.md`.
- `plans/closure/hosted-ci-signal-recovery/001-status.md` … `005-status.md`.
- Roadmap §12 and `plans/registry.md`.

### Out of scope

- Any code, workflow or test change. M005 measures and records.
- Re-measuring a lane that no longer exists to prove it was slow; the historical record is cited.

## 6. Required changes

Documentation only.

## 7. Ordered work packages

- **WP1** — read one push's run list on the settled tree; record per-lane duration and the aggregate.
- **WP2** — write the measurement record with both sides labelled.
- **WP3** — write the five closure records, each with: commits, requirement-to-evidence matrix,
  tests/guards run and outcomes, documentation evidence, known limitations, unresolved findings by
  severity, and a recommendation from the allowed set.
- **WP4** — update the roadmap and registry; run the planning guards.

## 8. Failure, cancellation, restart, contention semantics

If the settled-tree push produces no Windows run, M001 is recorded as it stands (its evidence is the
earlier run) and M003's "surviving lanes still pass" is recorded as unverified for that push — not
inferred from the earlier one.

## 9. Compatibility and migration

None.

## 10. Required tests

None. The evidence is a run list and the recorded outcomes of runs already executed.

## 11. Required verification commands

```text
python3 scripts/check_planning_corpus_authority.py
python3 scripts/check_plan_corpus_read_authority.py
python3 scripts/check_adr_integrity.py
python3 scripts/check_comment_budget.py
scripts/verify.sh quick
```

## 12. Documentation updates

The measurement record, the five closure records, the roadmap §12 table and the registry.

## 13. Acceptance criteria

1. The measurement record exists and labels every figure hosted or local.
2. Five closure records exist and each recommendation matches its evidence.
3. `plans/registry.md` matches the records.
4. The planning guards and `verify.sh quick` pass.

## 14. Stop conditions

- A figure cannot be attributed to a run id → record it as unverified rather than quoting it.
- A milestone's evidence is local-only → `conditionally closed`, with the missing condition named.

## 15. Closure evidence required

The record paths, the run ids quoted, and the guard output.

## 16. Handoff notes

- Do not quote the "after" aggregate as a saving unless the per-push figure genuinely falls; M004
  adds up to ~2 s of test runtime and removes no lane.
- The eight retired lanes' historical durations stay in the record as the "before" side; deleting
  them would make the change unmeasurable.
