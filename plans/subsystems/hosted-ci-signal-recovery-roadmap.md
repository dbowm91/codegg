# Hosted CI Signal Recovery Roadmap

Status: active (owner-directed 2026-11-30; all five milestones implemented and **recommended closed**, owner acceptance outstanding)

Long-term references:

- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic;
- `plans/003-planning-process.md` §2.3–2.4.

Related ADRs:

- None required. This line changes no canonical identity, ownership boundary, protocol, storage,
  authorization, scheduler, fencing or compatibility contract. It changes **which hosted workflows
  exist**, **how a workflow invokes a suite it already invoked**, and **how a timing-sensitive test
  waits**. Recording the lane retirements in §10 and the closure records satisfies the
  "unresolved decision" obligation without an ADR.

Predecessor work (closed; this line does not reopen it):

- `plans/subsystems/ci-test-throughput-optimization-roadmap.md` (M001–M005 closed);
- `plans/subsystems/ci-test-throughput-optimization-post-closure-corrective-addendum.md` (C001–C002 closed);
- `plans/subsystems/ci-test-throughput-recovery-roadmap.md` (M001–M007 closed).

Recorded findings this line discharges (both were classified **Medium** and deliberately left open):

- `plans/closure/planning-corpus/005-status.md` §4 and §10 — "the Windows target does not compile,
  and the break predates both lanes";
- the same record — "the Linux M004 qualification is red on this branch, and the red predates the
  repair commits".

Both were recorded so a green-looking closure could not be read as a green workspace. Neither was
repaired. That is the gap this line owns: a finding that is recorded and then left red is
indistinguishable from an unrecorded one, because it keeps costing a lane on every push.

## 1. Purpose and ownership boundary

The repository's hosted verification has two obligations: prove a change is correct, and cost an
amount proportional to the risk of being wrong. At baseline `fc5312865` the first obligation is
failing for reasons no product change can fix, and the second has drifted away from the second
obligation.

Evidence at that baseline:

- six of the thirteen checks on PR #234 were red;
- four of those six reproduce identically on `origin/main`'s own tip `4f46a948a` — the exact commit
  the branch merged — so they are inherited, not caused by the merge;
- one of the remaining two was a wall-clock race in a single test, which aborted a thirty-three
  minute job;
- the aggregate runner time a single push requests across lanes is approximately **2.7 hours**.

Ownership boundary: `.github/workflows/`, the tests whose fixtures encode sub-second wall-clock
margins, and the documents that describe the lane set and the qualification obligations attached to
it. This line also owns **one** product defect — the Windows build break in M001 — because a lane
that cannot compile cannot report anything, and no other open line owns it.

## 2. Work classification

### Invariants

- **I1 — the routine job keeps its whole scope.** `CI / verify` stays one job whose executed set is
  the whole workspace suite. This line removes no test from it, adds no lane to it, and does not
  scope it. The predecessor's change-scoped mode remains a developer-local affordance.
- **I2 — a retired lane's coverage is accounted for.** Every retired lane is either duplicated by a
  surviving lane's own invocation or is research evidence for a plan item that is already closed and
  recorded. No authoritative Linux qualification is retired.
- **I3 — no assertion is weakened to buy time.** No test is deleted, `#[ignore]`d, or relaxed to make
  a lane green. A timing-sensitive test is made robust by widening its fixture margin or by moving
  the decision onto paused time; the checked property is preserved and must still be able to fail.
- **I4 — no lane disappears silently.** Every retirement is recorded in this roadmap, the milestone
  closure record, and `plans/registry.md`. A reader must be able to learn from the repository that a
  lane existed and why it stopped.
- **I5 — a Windows fix does not pretend.** The Windows build must not gain a fabricated constant or a
  no-op dressed as a working signal path. Where a Unix mechanism has no Windows equivalent, the
  Windows arm stays an explicit no-op and the fix removes the reference, not the platform split.

### Infrastructure

- M001 restores a build target (infrastructure with an invariant obligation: the target must compile).
- M002 retires closed research lanes (infrastructure).
- M003 removes duplicate work inside surviving lanes (infrastructure).
- M005 produces the before/after evidence and closes the line (infrastructure).

### Polish

- M004 hardens timing-dependent qualification assertions (polish, with a correctness obligation: the
  assertion must survive a loaded runner without losing its power).

No capability is claimed by this line. Nothing here is user-visible; the benefit is that a hosted
red means something.

## 3. Non-goals

- Reopening `ci-test-throughput-recovery` or editing its closure records, roadmap or plans. Those
  are closed historical evidence.
- Making the hosted `CI / verify` job change-scoped, conditional, or path-filtered. That is the
  predecessor's recorded decision and this line does not revisit it.
- Deleting tests because their names carry a plan identifier. Those names are 156 functions out of
  roughly 18,200 cases; deleting them cannot move a thirty-three minute job and several are the
  sandbox invariants themselves. Renaming is a separate, cosmetic question.
- Retiring `windows-native-probe-contract` or `windows-process-launcher` before M001 makes them
  green. Deleting a lane that has never reported a result proves nothing.
- Implementing Windows process containment, a Windows sandbox backend, or any blocked Windows plan
  item. The Windows line's disposition is unchanged by this roadmap.
- Adding retry as a substitute for fixing a deterministic failure. M004 may add one retry to the
  routine job **only** after the timing class is fixed, and only as containment for a residual.
- Adding any new lane, scanner, coverage gate, benchmark gate, dependency bot or release automation.
  `plans/registry.md` §"Verification policy" forbids new lanes and this line adds none.

## 4. Current state (repository evidence)

### 4.1 Lane inventory and measured cost

Eighteen workflow files exist under `.github/workflows/`. Nine of them are distinct hosted lanes with
measured history on `main`:

| Lane | Runs | Failures | Mean | Max |
|---|---|---|---|---|
| `CI / verify` | 17 | 6 | 1938 s | 2329 s |
| `Linux M004 process and IPC qualification` | 12 | 4 | 2308 s | 2889 s |
| `Windows process launcher` | 8 | 1 | 1645 s | 2193 s |
| `Desktop E2E` | 10 | 3 | 1187 s | 1749 s |
| `Shared checkout macOS qualification` | 6 | 2 | 1179 s | 1415 s |
| `Windows native probe contract` | 3 | 1 | 757 s | 980 s |
| `Linux C006 protected mount qualification` | 2 | 0 | 551 s | 592 s |
| `Linux sandbox grant qualification` | 1 | 0 | 480 s | 480 s |
| `Linux Git object snapshot CoW qualification` | 1 | 0 | 202 s | 202 s |

Measured queue time is zero on every lane, so wall clock is run duration. The lanes run in parallel,
so a push waits for the longest (about forty minutes), while the **aggregate request** is the sum —
approximately 9.8 ks, or 2.7 hours of runner time per push.

### 4.2 Where the routine job's time goes

On a green run (`46478456032`), the `verify` job's total step time is 1992 s:

| Step | Time | Share |
|---|---|---|
| Workspace tests | 1179 s | 59% |
| Workspace Clippy | 261 s | 13% |
| Build trusted sandbox helper | 135 s | 7% |
| Every one of the ~100 guard steps | ≈ 417 s together | 21% |

The largest single guard step is 30 s. Test **execution** is only about seven minutes of that job:
two full local sweeps of the same case count ran 408 s and 416 s. Build and link dominate, which is
why deleting test bodies cannot buy a meaningful saving, and why the line attacks lane count and
duplicate invocation instead.

### 4.3 The Windows lanes cannot compile

Both Windows code lanes fail before a single test runs, from two independent causes:

- `src/security/sandbox.rs` re-exports `MAX_SANDBOX_STATUS_BYTES`, `PROCESS_SCOPE_ABI_RECORD`,
  `SANDBOX_ACK_FD` and `SANDBOX_STATUS_FD` unconditionally, while the two descriptor constants are
  `#[cfg(unix)]` in `crates/codegg-sandbox/src/lib.rs`. `error[E0432]` reports both as unresolved.
- `src/remote/launcher.rs` calls `signal_group` with `libc::SIGTERM` and `libc::SIGKILL` at three
  sites. `signal_group` itself is already platform-split, but the **arguments** are Unix constants, so
  Windows sees `error[E0425]: cannot find value 'SIGKILL' in crate 'libc'` twice.

This is the finding `plans/closure/planning-corpus/005-status.md` recorded as Medium and left open.

### 4.4 Duplicate work inside surviving lanes

- `windows-process-launcher.yml` executes
  `cargo test --locked -p codegg --features windows-sandbox-test-support --test windows_sandbox_test_support -- --nocapture --test-threads=1`
  **twice**, and
  `cargo test --locked -p codegg --features windows-sandbox-test-support --test security_permission -- --nocapture --test-threads=1`
  **twice**, in the same job.
- `linux-m004-native.yml` rebuilds `codegg-sandbox-helper` in each of its three jobs, with no
  artifact hand-off.

### 4.5 Trigger hygiene

- `command-authorization-macos-compile.yml` push-triggers on two `planning/` branches that do not
  exist on origin (origin carries `planning/linux-execution-isolation-full`, not
  `planning/linux-execution-isolation`), so that trigger can never fire.
- Root `Cargo.toml` and `Cargo.lock` appear in the path filters of `desktop-e2e`,
  `shared-checkout-macos-qualification`, `windows-native-probe-contract` and
  `windows-process-launcher`, so an unrelated dependency bump requests four lanes of twenty to
  thirty minutes.
- Nine workflows trigger on `plans/**` or `research/**` paths, so editing a planning document can
  request Windows hosted capacity.

### 4.6 One test can abort a thirty-three minute job

`CI / verify` failed on `46509924610` on a single member,
`identity_m003_daemon_authorization::user_prompt_queue_advance_attempts_a_due_entry_on_an_idle_session`,
at its "a not-yet-due entry must be left untouched by the sweep" assertion. It passes locally in
0.218 s and is byte-identical on `origin/main` at the same line. The fixture seeds
`run_at_ms = now + 30 ms` and then requires that the sweep observe the entry as not-yet-due; on a
loaded runner the margin elapses first, the entry is legitimately due, the tick claims it, and the
assertion fails. The test reasons carefully about the *second* race (it sleeps past the due instant)
and not about the first.

Exactly four fixtures encode a sub-second margin of this shape:

- `crates/codegg-tui/tests/core_daemon/identity_m003_daemon_authorization.inc` — `+30`, `+60`, `+250`;
- `tests/core_daemon/workstream_claim_m003.inc` — `+40`.

Larger margins in the same files are written with an underscore (`+ 60_000`) and are not at risk.

### 4.7 The Linux containment red is **not** one class (corrected at M004)

This section originally said the two members were the same failure mode. The hosted log says
otherwise, and M004 records the correction rather than treating them together:

- `m004_daemon_constrained_pty_fails_closed_when_user_namespaces_restricted` panicked at
  `tests/interactive_process_attach_resume/interactive_process_attach_resume.inc:1261:9` and finished
  in **0.20 s** (`46509924827`). That member contains no start wait; it asserts that creation returns
  an error, that the marker does not exist, that no session was created, and that no audit event was
  emitted. A 0.2 s failure is a **state** result.
- `m004_daemon_constrained_pty_uses_principal_profile_and_cancels_descendant` panicked with
  `contained target and descendant started: Elapsed(())` at `:1146:10` after **15.27 s** — the fixed
  `POLL_TIMEOUT = Duration::from_secs(15)` (`:32`) elapsing while polling every 10 ms for a marker the
  contained child writes.

So one is a bounded wait and the other is not a wait at all. **D5** applies to the first: widening
15 s would hide a containment that genuinely does not start, and no Linux host is available to this
worktree, so M004 escalates it instead of widening. The second is a product-or-host finding about the
refusal path and is escalated unchanged.

## 5. Target state

- Nine workflow files remain, each of which has a live plan item or guards shipping code.
- Both Windows code lanes reach test execution, so their hosted time buys signal.
- No job invokes the same suite twice.
- No test fixture depends on a sub-second wall-clock margin to distinguish two outcomes.
- No push trigger names a branch that does not exist; no dependency-only change requests a lane that
  does not consume dependency information.
- A recorded baseline (lane count, per-lane duration, aggregate request) exists so a future drift is
  detectable rather than inferred.

## 6. Dependency graph

- **Hard:** M002 → M001. A lane may not be retired on the grounds that another lane covers it until
  the covering lane demonstrably runs. M003 → M001 for the same reason on the Windows side.
- **Hard:** M005 → M001, M002, M003, M004. The evidence milestone measures a settled tree.
- **Soft:** M004 is independent of M001; it can land in either order. It must land before M005's
  measurement so the flake is not charged to the retirements.
- **Operational:** every milestone's exit evidence is a hosted run, so each milestone waits on
  runner availability. A milestone whose hosted evidence cannot be obtained is `conditionally
  closed` with the exact missing condition, never `closed`.

## 7. Milestones

### M001 — Windows build restoration

Class: **invariant** (a supported target must compile) with an infrastructure obligation.

Objective: `cargo test --locked -p codegg --features windows-sandbox-test-support --test security_permission --no-run`
succeeds for a Windows target, so both Windows code lanes reach test execution.

Dependencies: none.

Deliverable boundary: the re-export in `src/security/sandbox.rs` is gated to match the constants'
definition, and `src/remote/launcher.rs` stops passing Unix signal constants to a platform-split
function. No Windows containment is implemented; no Linux behaviour changes.

Exit conditions: the two Windows workflows pass their compile stage and report test results; the
Linux and macOS builds are unchanged; `scripts/verify.sh quick` is green.

### M002 — Retire the closed Windows research lanes

Class: **infrastructure**.

Objective: remove the hosted lanes whose plan items are closed and whose recorded outcome admitted no
backend, so editing a planning document or a dependency version no longer requests Windows capacity.

Dependencies: M001.

Deliverable boundary: eight Windows research workflow files are removed, with their plan-item
status and disposition recorded. The two Windows **code** lanes, every Linux lane, the desktop lane
and the macOS lane remain. `command-authorization-macos-compile.yml` is deliberately **not** in
this set: it is not a Windows lane, and M003 owns its disposition.

Exit conditions: `ls .github/workflows` is ten files; a `plans/**` edit requests no **Windows**
lane; the surviving lanes are unchanged; `plans/registry.md` records the retirement.

**Correction (2026-11-30, at implementation).** Two statements in this milestone's original text
were wrong and are replaced here rather than quietly met:

- the file count was written as nine. `command-authorization-macos-compile.yml` compiles the root
  library for `x86_64-apple-darwin`; it answers no Windows question, and this roadmap's own M003
  section assigns its disposition. M002 removes **eight** files and M003 owns the ninth, so the
  line's target of nine surviving workflow files is unchanged.
- the exit condition said a `plans/**` or `research/**` push requests **no workflow**. That is
  unachievable without editing a survivor, and it is not what this line should want: `ci.yml`
  keeps its `plans/**` filter because removing it would be exactly the change-scoped routine job
  **I1** forbids, and `windows-process-launcher.yml` keeps
  `research/windows-native-sandbox/**` because it consumes those fixtures. The condition that
  matters is that a `plans/**` edit no longer requests a **Windows research** lane.

### M003 — Lane de-duplication and trigger hygiene

Class: **infrastructure**.

Objective: remove duplicated invocation and dead or over-broad triggers without removing coverage.

Dependencies: M001.

Deliverable boundary: within `windows-process-launcher.yml`, each suite is invoked once per
configuration; `linux-m004-native.yml` builds the sandbox helper once and shares it; dead `planning/`
triggers are deleted; root `Cargo.toml`/`Cargo.lock` remain only in lanes that actually consume
dependency information. `command-authorization-macos-compile.yml` is either repointed at a trigger
that can fire with a stated owner, or retired with its purpose recorded — the decision is M003's and
must be recorded, not assumed.

Exit conditions: no workflow contains two identical `run:` commands; no trigger names a nonexistent
branch; the surviving lanes still pass.

**Implemented 2026-11-30 on `debb6b77a`**, with three changes and two decisions recorded rather than
assumed:

- `windows-process-launcher.yml` ran `--test windows_sandbox_test_support` twice in two identically
  configured steps. They are now one step. The pair had been *used* as an in-run control
  (`plans/closure/ci-test-throughput-recovery/008-merge-and-absorption-status.md:871–879`), but two
  identical steps are also an always-on retry, which **D2** does not permit; a first-run failure is
  the signal a second run was hiding.
- `shared-checkout-macos-qualification.yml` push-triggered on `work/agent-workstream-m005-writer-audit`,
  which does not exist on origin. Removed; `main` remains.
- `command-authorization-macos-compile.yml` is retired under **D3**.

Two deliverables were **decided against**, with reasons:

- `linux-m004-native.yml` builds `codegg-sandbox-helper` once per job (three jobs). That is per-job
  setup, not a duplicate invocation: each job is an isolated runner, each job compiles the workspace
  anyway, and sharing the trusted helper through an artifact adds a binary-transfer step to the one
  path whose trust is the point.
- root `Cargo.toml`/`Cargo.lock` stay in the path filters of `shared-checkout-macos-qualification`,
  `windows-native-probe-contract` and `windows-process-launcher`. A dependency change is exactly when
  a platform lane should run; narrowing the filter would trade a real signal for a few minutes.

### M004 — Timing-dependent qualification hardening

Class: **polish** with a correctness obligation.

Objective: make every qualification assertion that distinguishes "not yet" from "already" decide on a
fact rather than on elapsed wall clock, so a loaded runner cannot flip it.

Dependencies: none (soft-ordered before M005).

Deliverable boundary: the four sub-second due/lease fixtures are re-seeded so the two outcomes cannot
be confusable — a far-future entry for the "never early" direction and a separate entry for the "when
due" direction, or an explicitly controlled clock — and the two Linux contained-PTY members are given
a deadline that reflects the qualification rather than the runner's speed, or are diagnosed as a
product defect and escalated instead of widened. No assertion is removed.

Exit conditions: the four fixtures no longer contain a sub-second margin; the M003 queue member
passes repeatedly under load; the two contained-PTY members pass or carry a recorded defect.

**Implemented 2026-11-30 on `b352ed491`.** The four fixtures decide on facts, not elapsed time:

- the `+30` member now seeds a **far-future** entry for the "never early" direction and an
  **already-due** entry for the "when due" direction, and states the sweep's effect as a written
  sentinel (`updated_at_ms = 0` → must advance) instead of sleeping past a due instant. Both
  directions were falsified by injection before being accepted: a future "due" entry fails
  `the advance tick must have reached an entry whose due time has passed (updated_at_ms sentinel 0 -> 0)`,
  and a past "not-yet" entry fails `a not-yet-due entry must be left untouched by the sweep`.
- the `+60` wake seed is 1 s with a 5 s poll budget; the `+250` latency seed is 2 s, so a stall up to
  ~2.9 s cannot inflate the measured latency past its 900 ms bound; the `+40` lease is expired by
  construction (`now - 1 s`) and its 60 ms sleep is gone.

**The two contained-PTY members are escalated, not widened.** `POLL_TIMEOUT` is unchanged at 15 s.
Both need a Linux host to distinguish "containment is slow" from "containment does not start"; D5's
stop condition forbids buying a green with a longer deadline.

The settled-tree run `46534026607` then answered half of that question, and the answer corrects an
earlier reading of this record. `_fails_closed_` failed because the create returned
`InteractiveProcessCreated` (`command: "/usr/bin/python3", state: "running", child_pid: Some(3597)`),
**not** because the runner permits user namespaces: that job verifies `user.max_user_namespaces`
reads **0** before the tests, and `bwrap` is mode `755 0` in the sibling job that records it. Under
those facts a launch cannot have obtained a user namespace, yet the daemon reported the session
created. Either the PTY route does not require a user namespace — its "constrained" claim is then
weaker than the member assumes — or it spawns before containment is established.
`ProductionLinuxLaunchAdapter::plan` (`crates/codegg-sandbox/src/linux_launch.rs:205-240`) checks
trusted bubblewrap, Landlock and seccomp and never `probe_user_namespace_creation` (`:441-449`),
which its own doc comment makes diagnostic-only, so a host that cannot create user namespaces still
plans `ProtectedProcessIsolation`. That is a product finding for the containment line, not a false
test premise and not a deadline this line may lengthen.

### M005 — Hosted evidence and closure

Class: **infrastructure**.

Objective: record the before/after lane count, per-lane duration and aggregate request, and close the
milestones that are actually closed.

Dependencies: M001, M002, M003, M004.

Deliverable boundary: a measurement record under `plans/validation/`, one closure record per
milestone under `plans/closure/hosted-ci-signal-recovery/`, and registry updates. A milestone whose
evidence is local-only is recorded `conditionally closed`, never `closed`.

Exit conditions: the measurement record exists and labels each figure local or hosted; every
milestone's closure record states its own baseline and evidence; the registry matches the records.

## 8. Cross-cutting requirements

- **Documentation:** `AGENTS.md`'s description of the CI/quick relationship, `architecture/testing.md`
  and any workflow list in `docs/` must match the surviving lane set. A lane described in prose after
  its deletion is a defect of this line.
- **Guards:** `scripts/check_desktop_gate_wiring.py` fails closed when `desktop-e2e.yml` loses a
  trigger or its path coverage, so the desktop lane's triggers are not M002/M003's to narrow. No
  guard asserts the existence of a retired lane; if one does, the guard is corrected in the same
  commit that removes the lane, with the reason recorded.
- **Security:** the retired lanes produce research evidence, not product qualification. No sandbox
  authority, containment claim or release gate moves. `architecture/security.md`'s statements about
  which lanes qualify containment must be re-read, not restated.
- **Observability:** M005's baseline is the observability. There is no dashboard, no permanent
  benchmark gate and no new artifact pipeline; the numbers live in the measurement record.

## 9. Verification strategy

Per milestone, narrowest covering evidence first:

```text
cargo fmt --check --all
cargo clippy --workspace --all-targets --locked -- -D warnings
scripts/verify.sh quick
```

Plus, per milestone: the workflow file's own YAML validity and trigger set; for M001, a Windows-target
`--no-run` compile; for M004, the named members run repeatedly under load; for M005, the hosted run
that produced each quoted figure.

Hosted truth is claimed only from a hosted run, and the run id is quoted with it. Local results are
labelled local.

## 10. Risks and decision points

**D1 — retire the closed Windows research lanes (owner decision, 2026-11-30).** The owner directed
this line to execute the full order, including the retirements. The basis is recorded here rather
than assumed: every affected plan item is closed or conditionally closed, and each closure's outcome
is negative or no-admission. `C020` closed (negative bounded feasibility); `C021` conditionally
closed (positive bounded feasibility, no admission); `C024` closed (negative candidate); `C027`
closed (negative bounded feasibility); `C028` conditionally closed (negative bounded hosted phase;
privileged comparison is VM-gated); `C032` closed (negative bounded feasibility); `C033` closed
(negative); `C035` conditionally closed (bounded negative; no admission); `C036` closed (bounded
negative/incomplete); `C037` closed (bounded negative/incomplete); `C044` closed (negative bounded
native feasibility). The Windows line's own registry row states that Windows production Required
remains unavailable and that no backend or Enforced claim is made.

**On the predecessor invariant.** `plans/implementation/ci-test-throughput-recovery/003-change-scoped-verification-mode.md`
§4 records I3 — "the hosted CI job's executed set is unchanged … never a way for CI to run less" —
and calls it non-negotiable. That invariant governs the single routine `CI / verify` job. This line
does not touch that job: it keeps its whole-suite scope, removes no test from it and adds no lane.
What the retirements remove are separate auxiliary research workflows. The governing obligations here
are therefore the ones `plans/registry.md` §"Verification policy" states directly: no new CI lanes, one
routine CI job retained, and no speedup "by deleting assertions or silently dropping authoritative
Linux/live qualification". I1–I4 are this line's restatement of those obligations, and no authoritative
Linux or live qualification is retired.

**D2 — retry policy.** One retry on the routine job is permitted in M004 only after the timing class is
fixed, and only as containment for a residual flake. Retry never converts a deterministic failure into
a pass; a second failure is a failure.

**D3 — `command-authorization-macos-compile.yml`.** Its push trigger is dead and its subject is an
x86_64 macOS compile of the root library. Retiring it removes a cross-target compile check that no
surviving lane performs; repointing it at `main`/`pull_request` restores a trigger but makes it fire on
every `src/**` change, which is exactly the cost this line is reducing. The decision belongs to M003
and must be recorded either way.

**Decided 2026-11-30 (M003): retired.** The lane is removed. Its push trigger named two `planning/`
branches that do not exist on origin and it had no `pull_request` trigger, so it has not run
automatically. Repointing it at `src/**` would add a macOS lane to nearly every pull request, which is
the cost this line exists to reduce. **The loss is stated rather than hidden:** no surviving lane
performs `cargo check -p codegg --lib --target x86_64-apple-darwin`, so a regression that breaks only
the `x86_64` macOS build would no longer be caught by an automated gate. If `x86_64` macOS support
must be guaranteed, that is a new line with its own decision, not a silent continuation of this one.

**D4 — a retired lane's evidence may still be cited.** A closure record may link a hosted run produced
by a lane that is now gone. That is legitimate: the run is historical evidence. The retirement must
not be read as withdrawing it, and M002's closure record says so.

**D5 — M004 may find a product defect rather than a timing defect.** If a contained-PTY member fails
because containment genuinely does not start on that host, widening the deadline would hide it. The
stop condition is explicit: diagnose before widening, and escalate rather than relax.

## 11. Completion definition

This line is complete when nine workflow files remain, both Windows code lanes report test results, no
job invokes one suite twice, no fixture distinguishes two outcomes by a sub-second margin, a recorded
before/after measurement exists, and every milestone has a closure record that states what was and was
not verified.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 Windows build restoration | **closed (recommended)** | `plans/implementation/hosted-ci-signal-recovery/001-windows-build-restoration.md` | `plans/closure/hosted-ci-signal-recovery/001-status.md` | none |
| M002 Retire closed Windows research lanes | **closed (recommended)** | `plans/implementation/hosted-ci-signal-recovery/002-retire-closed-windows-research-lanes.md` | `plans/closure/hosted-ci-signal-recovery/002-status.md` | M001 (satisfied: runs `46525977947`, `46525978165`) |
| M003 Lane de-duplication and trigger hygiene | **closed (recommended)** | `plans/implementation/hosted-ci-signal-recovery/003-lane-de-duplication-and-trigger-hygiene.md` | `plans/closure/hosted-ci-signal-recovery/003-status.md` | M001 (satisfied); surviving lanes: seven of nine green on `ba3462d22`, the two reds attributable elsewhere |
| M004 Timing-dependent qualification hardening | **closed (recommended; contained-PTY finding carried)** | `plans/implementation/hosted-ci-signal-recovery/004-timing-dependent-qualification-hardening.md` | `plans/closure/hosted-ci-signal-recovery/004-status.md` | none; hosted repeat under load discharged by `CI` `46534026565` |
| M005 Hosted evidence and closure | **closed (recommended)** | `plans/implementation/hosted-ci-signal-recovery/005-hosted-evidence-and-closure.md` | `plans/closure/hosted-ci-signal-recovery/005-status.md` | none; durations filled from `ba3462d22` |
