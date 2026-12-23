# Hosted CI Signal Recovery Milestone M002 — Retire the Closed Windows Research Lanes

Status: ready for handoff

Repository baseline: `1b1872391` (M001 landed on `fc5312865`; `origin/main` `4f46a948a`)

Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md#m002--retire-the-closed-windows-research-lanes`

Long-term requirements:

- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic;
- `plans/003-planning-process.md` §2.3–2.4.

Applicable ADRs: none. No identity, authority, protocol, storage, authorization, scheduler,
fencing or compatibility contract changes. This milestone changes which hosted workflows
exist.

Primary class: **infrastructure**.

Owner decision this milestone discharges: **D1** (2026-11-30), recorded in the roadmap §10.

---

## 1. Objective (one bounded outcome)

Eight hosted workflows whose plan items are closed or conditionally closed with a negative
or no-admission outcome are deleted, so that editing a planning document, a research fixture
or a dependency version no longer requests Windows runner capacity for a question that is
already answered.

The milestone is satisfied by the deletion plus the recorded disposition. It is **not**
satisfied by any change to a surviving lane or to a test.

## 2. Why this milestone is ready

- **Hard dependency satisfied.** M001's hosted evidence exists on this baseline: the probe
  lane ran `46525977947` green (`security_permission` 283 passed, `windows_sandbox_test_support`
  10 passed) and the launcher lane `46525978165` passed its launcher suite at step 8. A lane
  is no longer being retired on the strength of a lane that has never compiled.
- **Every plan item is closed or conditionally closed.** §3 records the item, the closure
  record and the outcome for each file.
- **No guard, script, document or surviving workflow names any of the eight.** §3.3 records
  the sweep and its absences.
- **No surviving lane duplicates their suites.** §3.4 records the comparison. The retirement
  therefore removes no coverage another lane would provide; it is covered by I2's second
  branch (research evidence for a closed item).

### Correction recorded at implementation (2026-11-30)

The roadmap's M002 deliverable said **nine** files. `command-authorization-macos-compile.yml`
is not a Windows research lane, and the roadmap's own M003 section assigns its disposition to
M003. M002 therefore removes **eight**, and M003 owns the ninth. The final lane count the line
targets (nine workflow files) is unchanged.

## 3. Current implementation evidence

### 3.1 The eight files and the item each serves

| Workflow | Plan item | Closure | Outcome |
|---|---|---|---|
| `windows-c044-two-hop-native.yml` | C044 `044-compiled-native-two-hop-launch-diagnostic.md` | `plans/closure/windows-native-sandbox/044-status.md:3` | closed, negative bounded native feasibility |
| `windows-two-hop-feasibility.yml` | C032 `032-two-stage-dedicated-principal-read-confinement-feasibility.md` | `032-status.md:3` | closed, negative bounded launch feasibility |
| `windows-mxc-c033-requalification.yml` | C033 `033-mxc-denial-telemetry-and-toolchain-requalification.md` | `033-status.md:3` | closed, negative bounded candidate feasibility |
| `windows-mxc-c035-helper-corrective.yml` | C035 `035-mxc-native-helper-and-handle-boundary-corrective.md` | `035-status.md` | conditionally closed, bounded negative, no admission |
| `windows-mxc-c036-capture.yml` | C036 `036-mxc-denial-capture-provenance-corrective.md` | `036-status.md` | closed, bounded negative/incomplete |
| `windows-mxc-c037-handle-boundary.yml` | C037 `037-mxc-handle-propagation-semantics-and-bypass-matrix.md` | `037-status.md` | closed, bounded negative/incomplete |
| `windows-mxc-v1-host-eligibility.yml` | C020 `020-mxc-v1-native-process-isolation-feasibility.md` | `020-status.md` | closed, negative bounded feasibility |
| `windows-dedicated-user-feasibility.yml` | C021/C024/C027/C028 dedicated-principal chain | `021-status.md`, `024-status.md`, `027-status.md`, `028-status.md` | C021 and C028 conditionally closed without admission; C024 and C027 closed negative |

The Windows line's registry row states that Windows production Required remains unavailable
and that no backend or Enforced claim is made. Retiring the research lanes withdraws no such
claim and creates none.

### 3.2 What each lane actually runs

None of the eight invokes a named Cargo `--test` target. Three run separate harness
manifests or binaries (`--bin c036`, `--bin c037`, the C044 research manifest); two run
PowerShell probes (`scripts/windows_two_hop_feasibility.ps1`,
`scripts/windows_c044_two_hop_native.ps1`); the rest run `cargo check`, `cargo run` or
`cargo test` against a research manifest. They are diagnostics, not suites.

### 3.3 Reference sweep

- `scripts/check_*.py`, `scripts/check_*.sh`, `scripts/verify.sh`: **no match** for any of
  the eight filenames.
- `AGENTS.md`, `architecture/*.md`, `docs/**/*.md`: **no match**.
- `.github/workflows/*.yml` other than each file itself: **no match**. The only occurrences
  are each file's own self-path trigger entry.

Matches outside those categories are historical evidence and stay: research README/RUN files
under `research/windows-native-sandbox/`, the C0xx implementation plans, the C0xx closure
records and the Windows ADRs. **D4** governs: a retired lane's run may still be cited.

### 3.4 Coverage comparison against the nine survivors

No survivor invokes `--bin c036`, `--bin c037`, the C044 research manifest, or either
PowerShell probe. The survivors' named targets are different:
`shared_checkout_c006`, `macos_native_shared_checkout_containment`, `contained_worktree_c008`,
`linux_git_test_support`, `agent_loop`, `interactive_process_attach_resume`,
`security_permission` and `windows_sandbox_test_support`. The two suites the probe and
launcher lanes share (`security_permission`, `windows_sandbox_test_support`) are the ones the
deleted files never name.

### 3.5 The trigger effect being removed

Seven of the eight push-trigger on their own plan document under
`plans/implementation/windows-native-sandbox/`, and four also trigger on a
`research/windows-native-sandbox/**` harness path. Editing either therefore requested a
Windows runner. None of them is reachable from an ordinary source change.

## 4. Invariants that must not regress

- **I2 — coverage is accounted for.** Recorded in §3.4: no survivor covers these suites, and
  every item is closed. No authoritative Linux or live qualification is retired.
- **I4 — nothing disappears silently.** The eight files are named in this plan, the roadmap's
  §12 and `plans/registry.md`; M005's closure record restates them.
- **The routine job is untouched.** `ci.yml` keeps its whole-suite scope **and** its
  `plans/**` path filter. Removing that filter would be the change-scoped mode I1 forbids;
  a plan edit continuing to run the routine job is the intended behaviour.
- **No surviving lane is edited.** Its triggers, jobs and commands are unchanged.
- **No test, fixture, research artefact or closure record is deleted.**
- **The repository still passes `scripts/verify.sh quick`.**

## 5. Scope

### In scope

- Deleting the eight workflow files listed in §3.1.
- Updating the roadmap's milestone status and `plans/registry.md`'s two rows.
- Recording the retirement basis in this plan.

### Out of scope

- `command-authorization-macos-compile.yml` (M003's decision).
- Any surviving lane's triggers, jobs or commands (M003).
- `desktop-e2e.yml`'s triggers, which `scripts/check_desktop_gate_wiring.py` fails closed on.
- Deleting `research/` material, plan documents, closure records or ADRs.
- Renaming or removing test functions that carry plan identifiers.

## 6. Required production changes

Eight deletions, no edits:

```text
.github/workflows/windows-c044-two-hop-native.yml
.github/workflows/windows-two-hop-feasibility.yml
.github/workflows/windows-mxc-c033-requalification.yml
.github/workflows/windows-mxc-c035-helper-corrective.yml
.github/workflows/windows-mxc-c036-capture.yml
.github/workflows/windows-mxc-c037-handle-boundary.yml
.github/workflows/windows-mxc-v1-host-eligibility.yml
.github/workflows/windows-dedicated-user-feasibility.yml
```

No source file, test, manifest or research artefact changes. No dependency changes.

## 7. Ordered work packages

### WP1 — record the disposition before deleting

Intent: the deletion must be readable after the fact.

Evidence: §3.1's table, written from the closure records themselves.

### WP2 — delete the eight files

Acceptance: `ls .github/workflows | wc -l` reports 10 (18 − 8).

### WP3 — prove nothing referenced them

Acceptance: the sweep in §3.3 re-run against the settled tree returns no match in
`scripts/`, `AGENTS.md`, `architecture/` or `docs/`; `git status` shows deletions and the
two documentation edits only.

### WP4 — update the records

Acceptance: the roadmap's §7 M002 entry and §12 table state what was retired and why; both
`plans/registry.md` rows match.

## 8. Failure, cancellation, restart, contention semantics

- **Failure:** a surviving lane or a guard naming a deleted file means the reference sweep was
  incomplete. Correct the reference in the same commit; do not restore the lane.
- **A guard asserting a retired lane** would be corrected in the same commit with the reason
  recorded (roadmap §8). None does.
- **Cancellation/restart/contention:** none. The change is file deletion plus prose.

## 9. Compatibility and migration

- **Hosted surface:** the lane set shrinks. A maintainer who expects one of the eight must find
  the roadmap row that says it was retired and why.
- **Historical runs:** remain citable (D4).
- **No runtime, protocol, storage or config change.** No migration.

## 10. Required tests

None. This milestone adds no behaviour, so a new test would assert the file list, which the
verification commands below already do. Adding a guard that asserts the eight filenames stay
absent would be a new scanner, which the roadmap's non-goals forbid.

## 11. Required verification commands

```text
ls .github/workflows | wc -l
git status --short
python3 scripts/check_desktop_gate_wiring.py
scripts/verify.sh quick
```

Plus the reference sweep, run after the deletion:

```text
grep -rn -E 'windows-(c044-two-hop-native|two-hop-feasibility|mxc-c033-requalification|mxc-c035-helper-corrective|mxc-c036-capture|mxc-c037-handle-boundary|mxc-v1-host-eligibility|dedicated-user-feasibility)' \
  scripts AGENTS.md architecture docs .github
```

## 12. Documentation updates

- `plans/subsystems/hosted-ci-signal-recovery-roadmap.md` — M002's status in §7 and §12, and
  the eight-file correction from §2.
- `plans/registry.md` — both rows for this line.
- `architecture/testing.md` needs **no** edit: it names only surviving lanes
  (`architecture/testing.md:319–321`, `:620–628`). Verified, not assumed.

## 13. Acceptance criteria (externally observable)

1. The eight files do not exist; `.github/workflows` holds ten files.
2. No file under `scripts/`, no `AGENTS.md`, no `architecture/` document and no `docs/`
   document names any of the eight.
3. The nine surviving lanes are byte-identical to the baseline except for
   `command-authorization-macos-compile.yml`, which M003 owns.
4. `scripts/verify.sh quick` passes.
5. `plans/registry.md` and the roadmap record the retirement and its basis.

## 14. Stop conditions

Report rather than improvise when:

- a surviving lane's coverage turns out to depend on one of the eight (it does not, per §3.4);
- a guard fails because it asserted a retired lane, and correcting it would remove the
  guard's actual obligation;
- a research artefact needed by a **live** plan item exists only inside a deleted workflow.

## 15. Closure evidence required

- The deletion commit and the tree it landed on.
- `ls .github/workflows | wc -l` before and after (18 → 10).
- The reference sweep output, including its absences.
- `git diff --stat` showing deletions and documentation only.
- `scripts/verify.sh quick` output, labelled local.
- The hosted evidence that the surviving lanes still run, with run ids (M005 records it).

## 16. Handoff notes

- Delete with `git rm`, not by emptying the files: an empty workflow is still a workflow file
  and would still count against the target lane set.
- Do not touch `ci.yml`'s `plans/**` filter. That filter is what keeps the routine job routine;
  removing it is the scoping I1 forbids.
- Do not delete `research/windows-native-sandbox/`. It is the evidence the closure records
  cite, and the launcher lane legitimately consumes parts of it.
- `command-authorization-macos-compile.yml` is M003's. If M003 retires it, the final count is
  nine; if M003 repoints it, the final count is ten and the roadmap's target changes — the
  decision is recorded either way.
