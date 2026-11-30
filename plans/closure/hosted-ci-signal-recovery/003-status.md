# Hosted CI Signal Recovery M003 — Lane De-duplication and Trigger Hygiene

Status: conditionally closed (recommended; owner acceptance outstanding)

Milestone plan: `plans/implementation/hosted-ci-signal-recovery/003-lane-de-duplication-and-trigger-hygiene.md`
Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md`

## 1. Implementation commit

- `b352ed491` — `ci: one invocation per suite, no dead branches, retire the macOS compile lane`

## 2. Requirement-to-evidence matrix

| Requirement | Evidence |
|---|---|
| No workflow contains two identical `run:` blocks in one job | Scan before: **1** (launcher steps 16/17). After: **0** |
| No trigger names a nonexistent branch | All triggered push branches resolve on origin: `main` ×4, `work/windows-native-sandbox-foundation`. The two `planning/` branches and `work/agent-workstream-m005-writer-audit` did not and are gone with their files |
| Every workflow parses | `yaml.safe_load` over all nine — pass |
| The multiply-invoked suite still runs once | One step, same `if:`, same command |
| Nine workflow files | `ls .github/workflows | wc -l` = **9** |
| D3 recorded | Roadmap §10 D3: retired, with the loss named |

## 3. Tests and guards run

- Duplicate-run scan (`/tmp/dup_runs.py`) — 1 before, 0 after.
- Branch-resolution scan (`/tmp/check_branches.py`) — 0 unresolvable.
- `check_desktop_gate_wiring.py`, the planning guards, `check_comment_budget.py` — pass.
- `scripts/verify.sh quick` — **passed** (local).
- Hosted: push `c7f28b773` started the nine surviving lanes (run ids in the measurement record).

## 4. Migration and compatibility

One Windows step name changed from two names to one. Closure records that cite the old names
describe historical runs (`46525978165`, `39895908305`) and remain valid under **D4**; none was
edited. No runtime, protocol or storage change.

## 5. Security

`command-authorization-macos-compile.yml` was a compile-only lane; retiring it moves no containment
claim. The launcher's step collapse does not change which tests run, only how many times.

## 6. Documentation evidence

Roadmap §7 M003 (implementation record), §10 D3 (decision), §12; registry rows. No `architecture/` or
`docs/` page named the retired lane or the dead branch, verified by sweep.

## 7. Known limitations

- **The `x86_64-apple-darwin` cross-target compile is no longer automated.** No surviving lane performs
  `cargo check -p codegg --lib --target x86_64-apple-darwin`. Stated in the roadmap and registry; if
  that target must be guaranteed, it needs its own decision.
- **"The surviving lanes still pass" is not yet verified.** The settled-tree runs were in progress when
  this record was written; their ids are in the measurement record. That is the missing condition.

## 8. Unresolved findings

Low — the cross-target compile gap above, by design and recorded.

## 9. Recommendation

**conditionally closed.** Every locally verifiable exit condition holds; the surviving-lane pass is a
hosted fact that had not completed. Discharge it by reading the run ids in
`plans/validation/hosted-ci-signal-recovery/measurement-record.md` §4.
