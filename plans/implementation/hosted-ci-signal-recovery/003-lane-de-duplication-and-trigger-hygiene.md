# Hosted CI Signal Recovery Milestone M003 — Lane De-duplication and Trigger Hygiene

Status: ready for handoff

Repository baseline: `debb6b77a` (M001 at `1b1872391`, M002 at `debb6b77a`)

Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md#m003--lane-de-duplication-and-trigger-hygiene`

Long-term requirements: `plans/000-long-term-specification.md` §4.7; `plans/003-planning-process.md`
§2.3–2.4.

Applicable ADRs: none.

Primary class: **infrastructure**.

Owner decision this milestone discharges: **D3** (`command-authorization-macos-compile.yml`).

---

## 1. Objective (one bounded outcome)

No surviving workflow invokes one suite twice, and no trigger names a branch that does not
exist on `origin`, without removing any coverage a lane actually provides.

## 2. Why this milestone is ready

- M001's hosted evidence exists (`46525977947` green, `46525978165` launcher suite passed), so
  editing a surviving lane cannot be confused with retiring one that has never compiled.
- M002 is landed, so the lane set is settled at ten files before this milestone edits one of
  them and retires another.
- Each of the three defects below was measured on this tree, not inferred.

## 3. Current implementation evidence

### 3.1 One job invokes one suite twice

`.github/workflows/windows-process-launcher.yml`, job `process-launcher`, steps 16 and 17:

```yaml
      - name: Test-only restricted managed process integration
        if: github.event_name != 'workflow_dispatch' || !inputs.run_bounded_successor_probes
        run: cargo test --locked -p codegg --features windows-sandbox-test-support --test windows_sandbox_test_support -- --nocapture --test-threads=1

      - name: Journaled Windows ACL lease and recovery tests
        if: github.event_name != 'workflow_dispatch' || !inputs.run_bounded_successor_probes
        run: cargo test --locked -p codegg --features windows-sandbox-test-support --test windows_sandbox_test_support -- --nocapture --test-threads=1
```

Same `if:`, same command, same tree, back to back. A scan of every `run:` block in every
workflow (`/tmp/dup_runs.py`, comparing `(job, normalized run text)`) reports **exactly one**
duplicate: this pair.

The duplicate is already **recorded**: `plans/closure/ci-test-throughput-recovery/008-merge-and-absorption-status.md:871–879`
used the two identical steps as an in-run control to attribute a flake. That reading was
sound, and it is also why the pair must go: two identical steps are an always-on, undocumented
retry, and **D2** permits at most one retry, on the routine job, only after the timing class is
fixed.

The other three invocations of `security_permission` in this lane are **not** duplicates:
line 157 runs it without `--features windows-sandbox-test-support`, line 212 runs it with the
feature (a different member set), and line 277 is inside the dispatch-only
`c014-negative-reproduction` job.

### 3.2 One trigger names a branch that does not exist

- `.github/workflows/shared-checkout-macos-qualification.yml:26–28` push-triggers on `main` and
  `work/agent-workstream-m005-writer-audit`. `git ls-remote --heads origin` reports **0** for
  the second, so that trigger can never fire.
- `.github/workflows/windows-process-launcher.yml:5` push-triggers on `main` and
  `work/windows-native-sandbox-foundation`. Both exist (**1** each); this trigger is live and
  is not touched.

### 3.3 The macOS cross-target compile lane cannot fire and does not run

`.github/workflows/command-authorization-macos-compile.yml` is the ninth retirement. Its push
trigger names two `planning/` branches, neither of which exists on origin (**0** each); it has
`workflow_dispatch` and no `pull_request` trigger, so in practice it never runs. Its subject is
`cargo check -p codegg --lib --target x86_64-apple-darwin --locked` — a cross-target compile
for an architecture this host is not.

**D3 decision (2026-11-30, M003): retire it.** Repointing was rejected: the only filter that
would make it fire meaningfully is `src/**`, which would add a macOS lane to nearly every pull
request — the cost this line exists to reduce. The retirement is recorded with its loss stated
below rather than hidden.

## 4. Invariants that must not regress

- **I1 — the routine job is untouched.** `ci.yml` keeps its whole-suite scope, its
  `pull_request` `plans/**` path entry and its `push` `paths-ignore: plans/**`. Removing
  either would be the change-scoped job I1 forbids.
- **I2 — no coverage is retired silently.** §3.3 states the exact check that is given up.
- **I3 — no assertion is weakened.** No test file changes.
- **I5 — no fabricated capability.** The retirement does not create a cross-target claim.
- **The surviving lanes' commands are otherwise unchanged**, and the suite that ran twice still
  runs once.

## 5. Scope

### In scope

- `windows-process-launcher.yml`: collapse steps 16 and 17 into one step.
- `shared-checkout-macos-qualification.yml`: drop the nonexistent push branch.
- `command-authorization-macos-compile.yml`: delete.
- Roadmap §7/§12 and `plans/registry.md`.

### Out of scope

- Root `Cargo.toml`/`Cargo.lock` in the path filters of `shared-checkout-macos-qualification`,
  `windows-native-probe-contract` and `windows-process-launcher`. **Decision: keep them.**
  A dependency change is exactly when a platform lane should run; the roadmap's original
  deliverable called for narrowing these, and narrowing would trade a real signal for a few
  minutes. Recorded rather than silently dropped.
- `research/windows-native-sandbox/**` in `windows-process-launcher.yml`: the launcher's
  suites consume those fixtures, so a fixture edit must re-run the consumer.
- `desktop-e2e.yml`'s triggers (`scripts/check_desktop_gate_wiring.py` fails closed on them).
- `ci.yml` in any form.

## 6. Required production changes

1. `windows-process-launcher.yml`: one step,

```yaml
      - name: Windows restricted managed process, journaled ACL lease and recovery integration
        if: github.event_name != 'workflow_dispatch' || !inputs.run_bounded_successor_probes
        run: cargo test --locked -p codegg --features windows-sandbox-test-support --test windows_sandbox_test_support -- --nocapture --test-threads=1
```

2. `shared-checkout-macos-qualification.yml`: `branches: [main]`.
3. `git rm .github/workflows/command-authorization-macos-compile.yml`.

No source, test, manifest or fixture change. No dependency change.

## 7. Ordered work packages

- **WP1** — collapse the duplicate step; acceptance: the duplicate scan reports 0.
- **WP2** — remove the dead branch; acceptance: every triggered push branch resolves on origin.
- **WP3** — retire the macOS lane; acceptance: `.github/workflows` holds nine files.
- **WP4** — update the roadmap and registry; acceptance: both name the retirement and the
  cross-target loss.

## 8. Failure, cancellation, restart, contention semantics

None: the change edits two workflow files, deletes one and edits prose. No task, deadline,
durable state or lock is involved.

If a surviving lane's YAML fails to parse after the edit, the edit was wrong — fix the edit.
Do not add a second step to restore the old shape.

## 9. Compatibility and migration

- The suite that ran twice now runs once. A flake that only the second run caught becomes
  visible as a first-run failure, which is the truthful signal.
- The step names change. Closure records that cite the old names describe historical runs and
  remain valid (**D4**); no closure record is edited.
- No runtime, protocol, storage or config change.

## 10. Required tests

None. This milestone changes no behaviour under test. The verification is the duplicate scan,
the branch resolution check, YAML parse of every workflow, and `verify.sh quick`.

## 11. Required verification commands

```text
python3 /tmp/dup_runs.py                 # expects: duplicate run blocks: 0
git ls-remote --heads origin <each triggered branch>
python3 -c 'import yaml,glob; [yaml.safe_load(open(p)) for p in glob.glob(".github/workflows/*.yml")]'
ls .github/workflows | wc -l             # expects 9
scripts/verify.sh quick
```

## 12. Documentation updates

- Roadmap §7 M002/M003 status, §10 D3 decision, §12 table.
- `plans/registry.md`: both line rows and a new implementation-plan row.
- No `architecture/` or `docs/` change: neither names the retired lane or the dead branch
  (verified in M002 §3.3 and re-checked by the sweep below).

## 13. Acceptance criteria (externally observable)

1. `.github/workflows` holds nine files.
2. No workflow contains two identical `run:` blocks in one job.
3. Every branch named by a `push` trigger resolves on `origin`.
4. Every workflow file parses as YAML.
5. The suite that ran twice still runs once, in the same job, under the same `if:`.
6. `scripts/verify.sh quick` passes.

## 14. Stop conditions

- A duplicate turns out to be two *different* suites that merely share a command line because
  they rely on different environment setup. (Not the case here: same job, same `if:`, no
  intervening `env:`.)
- Removing the dead branch would silence a lane that a live plan item depends on. (No plan item
  names `work/agent-workstream-m005-writer-audit`; the M005 work it refers to is closed.)
- The cross-target compile is required by an accepted ADR. (It is not; the lane's own closure
  records a compile-only result and no native-execution claim.)

## 15. Closure evidence required

- The commit and its tree.
- The duplicate scan output before (1) and after (0).
- Branch resolution output for every triggered branch.
- `ls .github/workflows | wc -l` before (10) and after (9).
- `scripts/verify.sh quick` output, labelled local.
- The hosted run of the surviving lanes, with run ids (M005 records it).

## 16. Handoff notes

- Keep the merged step's `if:` identical to the pair it replaces; changing it would change
  which dispatch mode runs the suite.
- Do not "restore" the second step as a retry. **D2** allows one retry on the routine job only,
  and only after M004's timing class is fixed.
- The macOS lane's deletion gives up the only automated `x86_64-apple-darwin` compile of the
  root library. That is stated in the roadmap §10 and in the registry, not just here.
