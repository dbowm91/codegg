# Hosted CI Signal Recovery M004 — Timing-Dependent Qualification Hardening

Status: closed (recommended; owner acceptance outstanding; contained-PTY finding carried)

Milestone plan: `plans/implementation/hosted-ci-signal-recovery/004-timing-dependent-qualification-hardening.md`
Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md`

## 1. Implementation commit

- `c7f28b773` — `test(ci): decide the queue and lease fixtures on facts, not elapsed time`

## 2. Requirement-to-evidence matrix

| Requirement | Evidence |
|---|---|
| No sub-second due/lease margin remains | Scan of both files: `+ 3_600_000`, `+ 1_000`, `+ 2_000`, `- 1_000`, and the untouched `+ 60_000`/`+ 120_000` lease sites |
| "Never early" still asserted | `not-yet` entry at `now + 3_600_000`; untouched assertion compares `(status, updated_at_ms)` |
| "When due" still asserted | `due-soon` entry at `now - 1_000`; the sweep must advance the sentinel `0` |
| The assertion can still fail — never-early direction | Injecting a **past** `not-yet` entry fails `a not-yet-due entry must be left untouched by the sweep` |
| The assertion can still fail — when-due direction | Injecting a **future** due entry fails `the advance tick must have reached an entry whose due time has passed (updated_at_ms sentinel 0 -> 0)` |
| The other three margins are gone | wake seed 1 s with a 5 s budget; latency seed 2 s; lease expired by construction with the 60 ms sleep deleted |
| No assertion weakened, deleted or ignored | No `#[ignore]` added; every assertion names the same defect as before |
| Contained-PTY members diagnosed, not widened | `POLL_TIMEOUT` unchanged at 15 s; §5 records the two distinct failures |

## 3. Tests and guards run

- `cargo nextest run -p codegg-tui --test core_daemon --profile ci -E 'test(identity_m003_daemon_authorization::user_prompt_queue_advance)'` — **4 passed** (0.207 s, 0.219 s, 1.549 s, 2.362 s).
- `cargo nextest run -p codegg --test core_daemon --profile ci -E 'test(workstream_claim_m003::dependencies_reject_cycles_and_expiry_replacement_fences_old_claim)'` — **1 passed** (0.310 s).
- Two falsification runs (above) — both failed as intended, then the fixture was restored and re-verified.
- `cargo fmt --all -- --check` — pass.
- `scripts/verify.sh quick` — **passed** (local).

## 4. Migration and compatibility

Test fixtures only. No product code, protocol, storage, config or dependency change.

## 5. Security and contention

No product lock or deadline touched. The workstream fixture now states an expired lease directly
instead of racing a sleep to produce one; the property it checks (an expired claim still fences a
replacement while its run is live) is unchanged.

## 6. Documentation evidence

Roadmap §4.6/§4.7 corrected (the two PTY members are not one class), §7 M004 implementation record,
§12; registry row.

## 7. Known limitations

- ~~"The M003 queue member passes repeatedly under load" is not hosted-verified.~~ **Addressed
  2026-12-01 with one hosted sample:** the settled-tree `CI` run `46534026565` is **green** (1349 s) and
  includes the `core_daemon` family. "Repeatedly" is carried by the local repeats plus this one hosted
  pass, not by a hosted distribution, which one push cannot give.
- **The two contained-PTY members remain red and are escalated.** They are a **recorded defect**, which
  is the exit condition this milestone allows. Run `46509924827`: `_fails_closed_` panicked at
  `:1261:9` in **0.20 s** (a state assertion; it has no start wait), and `_uses_principal_profile_`
  panicked with `Elapsed(())` at `:1146:10` after **15.27 s** against a fixed `POLL_TIMEOUT = 15 s`.
  Run `46534026607` then settled what the first could not, and **it corrects the reading recorded
  here on 2026-12-01**: `_fails_closed_` failed with `InteractiveProcessCreated { command:
  "/usr/bin/python3", state: "running", child_pid: Some(3597) }`, but **not** because the runner
  permits user namespaces — that job verifies `user.max_user_namespaces` reads **0** first, and
  `bwrap` is mode `755 0` in the sibling job. A launch therefore cannot have obtained a user
  namespace, yet the daemon reported the session created: the refusal is **late, not absent**, which
  is a product finding rather than a false test premise.
  `ProductionLinuxLaunchAdapter::plan` (`crates/codegg-sandbox/src/linux_launch.rs:205-240`) checks
  trusted bubblewrap, Landlock and seccomp and never `probe_user_namespace_creation` (`:441-449`),
  which its own doc comment makes diagnostic-only.

## 8. Unresolved findings

**Medium** — the contained-PTY members. They need a Linux host to distinguish "containment is slow"
from "containment does not start"; widening the deadline would hide the second. Owner: the Windows /
Linux containment line, not this one.

## 9. Recommendation

**closed.** The timing class this milestone owns is fixed and falsified in both directions, the
rewritten members pass locally and once under hosted load (`46534026565`), and the two contained-PTY members
satisfy the exit condition by carrying a recorded defect of **Medium** severity owned by the
containment line. No deadline was widened to buy this result.
