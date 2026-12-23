# Hosted CI Signal Recovery Milestone M004 — Timing-Dependent Qualification Hardening

Status: ready for handoff

Repository baseline: `b352ed491` (M001 `1b1872391`, M002 `debb6b77a`, M003 `b352ed491`)

Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md#m004--timing-dependent-qualification-hardening`

Long-term requirements: `plans/000-long-term-specification.md` §4.7; `plans/003-planning-process.md`
§2.3–2.4.

Applicable ADRs: none.

Primary class: **polish**, with a correctness obligation: every assertion must still be able to fail.

---

## 1. Objective (one bounded outcome)

No fixture in this set distinguishes "not yet" from "already" by a sub-second wall-clock margin, and
the two contained-PTY members are either fixed on evidence or escalated as a defect — never widened
speculatively.

## 2. Why this milestone is ready

- No dependencies (**soft-ordered** before M005).
- Every margin is measured, not inferred (§3).
- The one hosted failure that actually aborted a job is identified by run and line (§3.1).

## 3. Current implementation evidence

### 3.1 The margin that aborted a 33-minute job

`crates/codegg-tui/tests/core_daemon/identity_m003_daemon_authorization.inc:1722` seeds
`run_at_ms = Utc::now().timestamp_millis() + 30`, adds the entry, and immediately sweeps:

```rust
let due = chrono::Utc::now().timestamp_millis() + 30;
...
Box::pin(daemon.advance_due_queue_entries()).await;
assert_eq!(
    entry_tick_state(&pool, "due-soon").await.1,
    before,
    "a not-yet-due entry must be left untouched by the sweep"
);
```

On a loaded runner the 30 ms elapse between the add and the sweep, the entry is legitimately due, the
tick claims it, and the assertion fails. Hosted evidence: `CI / verify` run `46509924610`, member
`identity_m003_daemon_authorization::user_prompt_queue_advance_attempts_a_due_entry_on_an_idle_session`.
It passes locally in 0.218 s.

The test's own comment reasons carefully about the **second** race ("the two could share a
millisecond") and not about the first.

### 3.2 The other three margins

| Site | Value | What it distinguishes | Risk |
|---|---|---|---|
| `identity_m003_daemon_authorization.inc:1868` | `+ 60` | a parked task wakes when a new entry is scheduled | already-due at insert still passes; the margin is not load-bearing |
| `identity_m003_daemon_authorization.inc:1922` | `+ 250` | post-due claim latency ≤ 900 ms | a stall **greater than ~1.15 s** between seeding and the claim inflates `claimed_at - due` past the bound |
| `tests/core_daemon/workstream_claim_m003.inc:556` | `+ 40` | a claim whose lease has expired still fences a replacement while its run is live | a 60 ms sleep over a 40 ms lease: robust in the direction it needs, but a 20 ms margin all the same |

### 3.3 The two contained-PTY members are not one failure class

Hosted evidence, `Linux M004 process and IPC qualification` run `46509924827`:

- `m004_daemon_constrained_pty_fails_closed_when_user_namespaces_restricted` panicked at
  `interactive_process_attach_resume.inc:1261:9` and **finished in 0.20 s**. That member contains no
  start wait at all; its assertions are that creation returns an error, that the marker does not
  exist, that no session was created and that no audit event was emitted. A 0.2 s failure is a
  **state** result, not a timeout.
- `m004_daemon_constrained_pty_uses_principal_profile_and_cancels_descendant` panicked with
  `contained target and descendant started: Elapsed(())` at `:1146:10` after **15.27 s** — the fixed
  `POLL_TIMEOUT = Duration::from_secs(15)` (`:32`) elapsing while polling every 10 ms for a
  filesystem marker the contained child writes.

The roadmap's §4.7 called these "the same failure mode". They are not.

## 4. Invariants that must not regress

- **I3 — no assertion is weakened.** Each rewritten assertion must still be able to fail for the
  defect it names. §6 states, per test, what makes it fail.
- **The pure property is preserved.** "Never early" is asserted against an entry that cannot become
  due during the test; "when due" against an entry that is already due.
- **No test is deleted, renamed away or `#[ignore]`d.**
- **No product code changes.** Not one line under `src/` or `crates/*/src/`.
- **No new test depends on a wall-clock margin.**

## 5. Scope

### In scope

- The four fixtures of §3.2.
- Recording the contained-PTY escalation.

### Out of scope

- Widening `POLL_TIMEOUT`. **D5** forbids it without evidence that containment starts and only the
  wait is short, and no Linux host is available to this worktree.
- Any change to the daemon's due/lease logic.
- The `+ 60_000`/`+ 120_000` lease sites, which are not sub-second.

## 6. Required production changes (test fixtures only)

### 6.1 `+30` — two entries, two facts, no elapsed time

- `not-yet` is seeded at `now + 3_600_000`, so it cannot become due during the test.
- `due-soon` is seeded at `now - 1_000` (a past deadline is legal: `validate_run_at` checks only
  due-before-expiry), so it is already due and nothing has to elapse.
- The add's write is replaced by a written sentinel (`UPDATE ... SET updated_at_ms = 0`) so the
  sweep's write is observable as `> 0` without relying on clock separation.

Fails if: the sweep touches `not-yet` (its `(status, updated_at_ms)` changes), or the sweep does not
reach `due-soon` (`updated_at_ms` stays 0), or the attempt consumes the prompt (status leaves
`pending`).

### 6.2 `+60` — 1 s, with a 5 s poll budget

### 6.3 `+250` — 2 s, so a stall up to ~2.9 s cannot inflate the measured latency past 900 ms

### 6.4 `+40` — an explicitly expired lease, and no sleep

The raw `UPDATE` now writes `now - 1_000` and the 60 ms sleep is deleted. The claim is expired by
construction rather than by elapsed time.

Fails if: the replacement claim is admitted (it must be `Overlap`), or the expired claim stops being
reported live while its run is live.

## 7. Ordered work packages

- **WP1** — the `+30` rewrite (the hosted abort). Acceptance: the member passes repeatedly.
- **WP2** — the `+60`/`+250`/`+40` margins.
- **WP3** — the contained-PTY escalation record.
- **WP4** — `verify.sh quick`.

## 8. Failure, cancellation, restart, contention semantics

If a rewritten member fails, the failure is either the defect it names (correct) or a wrong assumption
about the store (fix the fixture, never the assertion's intent). If `not-yet` is reported as touched,
the sweep is genuinely early — a product finding, not a test fix.

## 9. Compatibility and migration

None. Test fixtures only; no durable state, protocol, config or dependency change.

## 10. Required tests

The four members themselves, run repeatedly:

```text
cargo nextest run -p codegg-tui --test core_daemon --profile ci -E 'test(identity_m003_daemon_authorization::user_prompt_queue_advance)'
cargo nextest run -p codegg --test core_daemon --profile ci -E 'test(workstream_claim_m003::dependencies_reject_cycles_and_expiry_replacement_fences_old_claim)'
```

## 11. Required verification commands

```text
cargo fmt --check --all
scripts/verify.sh quick
```

Plus the hosted run that settles the flake, quoted by id. **No hosted evidence is claimed from a
local run.**

## 12. Documentation updates

Roadmap §4.6/§4.7 (correct the "same failure mode" claim), §7 M004 status, §12 table,
`plans/registry.md`.

## 13. Acceptance criteria (externally observable)

1. No fixture in §3.2 contains a sub-second margin.
2. Each rewritten member still fails when its defect is injected by reading the assertion (stated
   per test in §6).
3. The contained-PTY members carry a recorded defect and an owner, and no deadline was widened.
4. `scripts/verify.sh quick` passes.

## 14. Stop conditions

- A rewritten member cannot preserve its property without a margin → report, do not relax.
- `not-yet` is observed as touched → stop; that is a product defect.
- The contained-PTY diagnosis needs a Linux host → record the escalation and stop there.

## 15. Closure evidence required

- The commit and tree.
- Focused member runs, repeated.
- `verify.sh quick` output, labelled local.
- The contained-PTY escalation with its run id and both timings (0.20 s vs 15.27 s).

## 16. Handoff notes

- Do not "fix" the `_fails_closed_` member by widening anything: it failed in 0.2 s on a state
  assertion. Its cause is the host's user-namespace behaviour or the product's refusal path.
- Do not add `RUST_MIN_STACK`, `#[ignore]` or a retry.
- The sentinel write is deliberate; it is the one place the fixture states a fact instead of reading
  a clock.
