# Closure Evidence Completion E010 — Browser Measurement Completion

Status: ready for handoff

Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). The worktree carries the uncommitted E001–E007 pass.

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`

Source records: `plans/closure/closure-evidence-completion-corrective/005-status.md` (§3, §8), `plans/closure/agent-media-and-browser/005-status.md`

Source plans: `plans/implementation/agent-media-and-browser/005-browser-surface-and-egress.md` (§9, §15), `plans/implementation/closure-evidence-completion-corrective/005-browser-local-acceptance.md`

Applicable ADRs: ADR-0083 (browser authority is public egress by default)

Primary class: capability evidence, with one measurement test.

## 1. Objective

Record P005's three §15 measurements and E005 criterion 10's transcript, so that P005's and E005's only remaining condition is the credential-bound model description.

## 2. Why this milestone is ready

- Each of the three P005 §15 items has a defined producer in this environment, and one of them is already measured: the older-build `[browser]` answer was obtained on 2026-12-05 from a binary already on disk.
- E005 criterion 10's first clause ("the isolated-lane transcript exists") needs no credential: the plan's own §6 work package I lists the commands, the approval, the tool result and the attachment name, and says the model description is not part of it.
- The launch-time measurement needs one test-only observation. Production code is unchanged.
- No ADR is required and no egress, storage or wire behaviour changes.

## 3. Current implementation evidence

**Launch time is not recorded anywhere.** The only timing prints in the browser tree are the `wait` tool's own duration (`src/browser/tools.rs`, the `"wait"` arm) and `MED-P005 idle close: elapsed_ms={elapsed_ms}; pids={idle_tree:?}->gone` (`src/browser/tools.rs`, the idle-close test). `BROWSER_START_TIMEOUT` (`src/browser/session.rs`) is a bound, not a measurement. The suite already records idle-close elapsed (`elapsed_ms=840` in the E005 receipt); launch is the missing half of "the measured launch time and idle-close behaviour".

**The dependency-warning measurement is derivable from a build log, and the log this pass saw is temporary.** A `cargo check --workspace --all-targets --locked` run left 62 lines beginning `warning`, all manifest-level: one `unused workspace dependency codegg-sdk` and a set of `missing [lints]` / redundant `package.homepage` warnings. None names `chromiumoxide` or its closure. The receipt must re-derive this from a fresh run rather than cite `/tmp/quick3.log`.

**The older-build `[browser]` answer is measured.** `~/.cargo/bin/codegg.bak-20261130-175524` (114,769,440 bytes, mtime 2026-11-27 05:38) predates the browser surface:

```text
~/.cargo/bin/codegg.bak-20261130-175524 browser --help
  → error: unrecognized subcommand 'browser'        exit 2

config: {"model": "example/model", "browser": 5}
  old build     → Configuration is valid: …          exit 0
  current build → Config(Parse("…: invalid type: integer `5`,
                   expected struct BrowserConfig"))   exit 1
```

The wrong-typed control is the point: a well-formed `[browser]` block would leave "ignored" and "understood" indistinguishable. The code agrees: `crates/codegg-config/src/schema.rs::Config` is `#[serde(default)]` with no `deny_unknown_fields`, and `browser: Option<BrowserConfig>` is additive with a default.

**E005 criterion 10's transcript material exists, split across two credential-free runs.** `tests/agent_loop/agent_loop_harness.inc::browser_act_approval_records_grant_deny_and_pending_args` drives the real `browser_act` through the real permission registry with a scripted provider and asserts the tool result; it does not screenshot. The attachment name, handle and digest come from the browser suite's criterion 9 evidence, already recorded in `plans/closure/agent-media-and-browser/receipts/E005-local-acceptance-2026-12-05.md`: attachment `browser-screenshot.png`, handle `ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0`, 79,208 bytes, SHA-256 `5f1c79396d0a770d22f47a9265428ee5de898f8f0093878ed72db24a37695490`.

## 4. Invariants that must not regress

- A measurement is a number with its unit, its method and the command that produced it. A number without a method is a claim.
- A warning count names the command and the tree it ran on. A count copied from a temporary log is not a measurement.
- The older-build answer names the exact artifact, its date and its size, and gives the commands and exit codes.
- The transcript is two named runs. It is never presented as one lane that did not happen.
- The model description and model-driven iteration stay named and unclaimed until a credential exists.
- No egress, review, storage or tool behaviour changes; no production print is added for a measurement.

## 5. Scope

### In scope

- one measurement test for launch-to-first-page;
- the three P005 §15 records (launch time, dependency warning, older-build answer);
- E005 criterion 10's transcript artifact;
- the record and registry flips those support.

### Explicitly out of scope

- the screenshot-to-model description and model-driven iteration: credential-bound;
- any `[browser]` schema or default change;
- the review loop (P006/E006, closed);
- the egress policy and its tests.

## 6. Required production changes

None.

The one permitted change is test-only: a measurement test in the real-Chrome suite that times the launch and prints it under `--nocapture`. It may not assert a wall-clock bound — a timing assertion on a loaded machine is a flake — and it may not add a print to production code.

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None.

### Runtime and concurrency

None.

### Frontend or operator surface

None.

### Security and authorization

None. The measurement opens a loopback page only.

### Documentation and static guards

None added; `docs/browser.md` changes only if a measurement contradicts a claim it makes.

## 7. Ordered work packages

### Work package A — Launch time

Intent: produce a recorded launch duration with a stated method.

Required changes:

- add a test to `tests/browser_real_chrome.rs` that launches the managed shell, opens a loopback page, and prints `MED-P005 launch: elapsed_ms=<n>; pids=<tree>` under `--nocapture`;
- the test asserts the launch and the navigation succeeded; it asserts no duration;
- run it three times and record all three numbers with the machine's state, rather than one number presented as a bound.

Acceptance evidence:

- the three printed durations and their command in the receipt;
- the idle-close number beside them, so §15's "launch time and idle-close behaviour" is answered as one item.

### Work package B — The dependency-warning measurement

Intent: report the warning set as measured instead of silenced.

Required changes:

- run `cargo check --workspace --all-targets --locked` on the current tree and capture every line beginning `warning`;
- name the count and classify them: the one unused workspace dependency and the manifest lints;
- state explicitly whether any names `chromiumoxide` or its transitive closure, and if one does, quote it rather than summarising.

Acceptance evidence:

- the command, the count and the classification in the receipt, with the full warning list attached or quoted.

### Work package C — The older-build answer

Intent: record P005 §9's compatibility answer with its control.

Required changes:

- reproduce the three commands in §3 against the Nov-27 binary and the current build;
- record exit codes, the stdout line, and the old binary's path, size and mtime;
- state the structural reason: `Config` is `#[serde(default)]` without `deny_unknown_fields`, and `browser` is an additive `Option` with a default.

Acceptance evidence:

- the transcript in the receipt and P005's §15 bullet updated with the answer.

### Work package D — E005 criterion 10's transcript

Intent: create the artifact the criterion's first clause names, without a credential.

Required changes:

- run the approval harness with `--nocapture` and capture its output;
- run the browser suite's screenshot case with `--nocapture` and capture the attachment name, handle, byte count and digest;
- write one transcript file under `plans/closure/agent-media-and-browser/receipts/` naming both commands, and the four required elements: the commands, the approval (the pending event naming `browser_act` with `args=None`, the grant and the denial), the tool result, and the attachment name;
- state in the file that it is two runs, not one lane, and name what a single-lane transcript would still require.

Acceptance evidence:

- the transcript file, and E005's criterion 10 row moving its first clause to Met while the second stays named as credential-bound.

### Work package E — Records and registry

Intent: the flips land with the evidence in the same pass.

Required changes:

- `plans/closure/agent-media-and-browser/005-status.md`: a dated block answering the three §15 bullets;
- `plans/closure/closure-evidence-completion-corrective/005-status.md`: a dated block moving criterion 10's first clause;
- `plans/registry.md`: the P005 and E005 rows, and the agent-media summary row, in the same words.

Acceptance evidence:

- all three read back from disk with one word per fact.

## 8. Failure, cancellation, restart, and contention semantics

- **No managed shell.** The suite's own absent-binary gate already covers it. A measurement run on a machine without a shell records that fact and produces no number.
- **A loaded machine.** Three runs are recorded as three observations. No average is presented as a bound.
- **A launch that fails.** The failure is recorded as the measurement's outcome; there is no retry loop and no synthetic number.
- **The old binary.** Its absence is a stop. It is not rebuilt, because a rebuild of a later commit would not be the older build the question is about.
- **Concurrent Chrome lanes.** The browser suite must not run in parallel with another real-Chrome lane; the receipts record the order.

## 9. Compatibility and migration

No compatibility change is made. The older-build answer is the compatibility statement, and it is recorded rather than altered: an older build discards the whole `[browser]` table without inspecting it.

## 10. Required tests

### Focused unit tests

None added beyond work package A's measurement test.

### Integration tests

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser::
CARGO_BUILD_JOBS=2 cargo test -p codegg --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture
```

### Restart and recovery tests

None.

### Contention and cancellation tests

None.

### Security and negative tests

The existing control-port scrubbing and `file:` refusal cases must still pass; no new negative case is added.

### Migration and compatibility tests

Work package C is the compatibility test, run as a command rather than compiled as a test.

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser::
CARGO_BUILD_JOBS=2 cargo test -p codegg --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture
CARGO_BUILD_JOBS=2 cargo test -p codegg --features browser-real-chrome-tests --test agent_loop --locked -- \
    agent_loop_harness::browser_act_approval_records_grant_deny_and_pending_args --exact --nocapture
CARGO_BUILD_JOBS=2 cargo check --workspace --all-targets --locked 2>&1 | grep -E '^warning' | tee /tmp/p005-warnings.txt
~/.cargo/bin/codegg.bak-20261130-175524 browser --help; echo EXIT=$?
~/.cargo/bin/codegg.bak-20261130-175524 validate --config <config-with-browser-int>
codegg validate --config <config-with-browser-int>; echo EXIT=$?
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- `plans/closure/agent-media-and-browser/005-status.md` — the dated block.
- `plans/closure/closure-evidence-completion-corrective/005-status.md` — the dated block.
- `plans/registry.md` — P005, E005 and the agent-media summary row.
- `docs/browser.md` — only if a measured number contradicts a sentence it states.

## 13. Acceptance criteria

1. A launch duration is recorded with its method, its unit and three observations.
2. The idle-close measurement is presented beside it, so §15's first bullet is answered as one item.
3. The dependency-warning set is recorded from a fresh run, with its count and the statement that no warning names `chromiumoxide`.
4. The older-build answer is recorded with its three commands and exit codes, including the wrong-typed control.
5. A transcript artifact names two commands and the four required elements, and says what a single-lane transcript would still need.
6. E005 criterion 10's first clause is Met and its second is named as credential-bound.
7. P005's record and the registry rows agree on one status word.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- no managed browser shell is installed and `codegg browser install` would download without authorization;
- the Nov-27 binary is absent or has been replaced;
- a measurement cannot be obtained without a production print or a wall-clock assertion;
- the transcript would require a provider credential to be produced — then the first clause stays unmet and the reason is recorded, never simulated with a synthetic model description.

## 15. Closure evidence required

- the three launch observations and the idle-close number, with their commands;
- the warning count, the classification and the statement about `chromiumoxide`;
- the three older-build commands with their exit codes;
- the transcript file, under the agent-media receipts directory;
- the dated record blocks and the registry rows.

## 16. Handoff notes

- The real-Chrome suite takes real time and a real shell; run it alone.
- `cargo check` with `--all-targets` is the measurement that sees the browser code; do not measure with a `-p` filter that excludes the root package.
- The old binary is an artifact, not a build target. If it is gone, the answer is "the artifact is absent", not "rebuild an older commit".
- The E005 receipt's numbers are the ones to cite for the attachment; do not re-derive a handle by hand.
- `/tmp` logs are temporary by definition; the receipt is the durable copy.
