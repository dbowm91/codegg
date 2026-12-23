# Closure Evidence Completion E005 — Browser Local Acceptance

Status: implemented — conditionally closed; closure record `plans/closure/closure-evidence-completion-corrective/005-status.md` records criteria 1–9 and names criterion 10's missing isolated-lane transcript.
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`, clean tree)

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Source closure: `plans/closure/agent-media-and-browser/005-status.md`
Source plan: `plans/implementation/agent-media-and-browser/005-browser-surface-and-egress.md`
Applicable ADRs: ADR-0082 (media is a capability-gated tool outcome), ADR-0083 (browser authority is public egress by default; decision 13 scopes the filter to top-level navigation and tool-opened URLs)
Primary class: capability evidence

## 1. Objective

Produce the eight local P005 acceptance gates and leave the one credential-bound row explicitly owner-blocked. The result is a P005 record that says “conditionally closed on the model description” rather than “blocked on evidence this environment cannot produce” when seven of the eight gates were always local.

## 2. Why this milestone is ready

- The browser surface, the pinned Chrome for Testing shell and the egress policy are implemented. `PINNED_SHELL` resolves on this host and a live navigation with a screenshot attachment has already passed.
- `EgressPolicy::check` is the one policy entry point; it refuses schemes and metadata addresses before mode dispatch and applies the host rule to top-level navigation and opened URLs.
- The live session registry and the idle reaper exist; the pinned shell can be driven without a provider credential.
- The eight gates are test and receipt work, not new behaviour. The only credential-bound row is the screenshot-to-model description and the isolated-lane transcript built on it.
- No ADR is reopened: the egress boundary stays exactly ADR-0083 decision 13.

## 3. Current implementation evidence

- `src/browser/policy.rs::EgressPolicy::check`: scheme refusal, link-local/metadata refusal, then the public/local-only host rule.
- `src/browser/tools.rs::BrowserTool::run` opens a page, screenshots it, caps the bytes at `MAX_SCREENSHOT_BYTES` and returns a `ToolAttachment` whose name is the artifact reference.
- `src/browser/session.rs::SESSIONS` maps host session ids to `BrowserSession`; `close_session` tears down the browser and its children; `spawn_idle_reaper` uses `idle_timeout_secs`.
- `src/browser/provision.rs::resolve` names `codegg browser install` when no verified shell is present; the installer verifies the SHA-256 and retains the archive.
- P005's §2 matrix: criterion 1 (public navigation and screenshot) is met; criterion 4 (literal metadata refusal) is met at the scoped top-level boundary; criteria 2, 3, 5, 6, 7, 8 and 10 are partial (policy or unit tests only); criterion 9 (all-path control-port redaction) is not met.
- The earlier live receipt is an in-memory artifact store, not a durable session store; the workspace before/after byte identity was not measured.

## 4. Invariants that must not regress

- The default is public egress; `local_only` is opt-in.
- `file:` is refused in both modes; link-local and metadata addresses are refused in every mode.
- `browser` is ReadOnly; `browser_act` is Mutating and approval-gated.
- The debugging endpoint is loopback, ephemeral and never model-visible.
- A browser profile is per-session and disposable; no credential is reused.
- A screenshot is an attachment, not a workspace file; the workspace is unchanged.
- The egress filter covers top-level navigation and tool-opened URLs; DNS answers, redirects and subresources are out of scope and must not be claimed.

## 5. Scope

In scope:

- the eight local §2 rows;
- the durable artifact-store receipt;
- the isolated-lane transcript without a model description;
- the P005 record's split between local and credential-bound conditions.

Out of scope:

- the screenshot-to-model description (owner credential);
- subresource, DNS or redirect interception;
- a persistent or authenticated browser profile (ADR-0083 decision 9);
- a new browser action or config key;
- the review loop's artifact truth (E006).

## 6. Required changes

### A — Live `local_only`

- With a local server on `127.0.0.1`, set `egress = "local_only"` and an allowlist containing the server's host.
- Open the allowlisted host and `127.0.0.1`; both succeed.
- Open another host; the tool refuses and names the host. Record the rendered text.
- The test must not reach the public internet; the refused host is unresolvable or on loopback with a different name.

### B — Live scheme refusal

- Call the tool with a `file:` URL in public mode and in `local_only`. Both refuse with the scheme named.
- Add a case for a second non-HTTP scheme if the policy's list has one (the existing unit test covers the list; the live receipt needs one representative per mode).

### C — Approval flow

- Drive `browser_act` through the approval path: the request is presented with its action and URL, the approval is granted, the action runs, and the result is recorded.
- A second case denies the approval and asserts the action did not run.
- This is a frontend lane (`tui-test` or the approval harness); it does not need a model.

### D — Two concurrent sessions

- Open the browser in two host sessions. Assert two distinct profiles and two live browser process trees.
- Close one; assert the other remains and its profile is untouched.

### E — Idle close and explicit close

- With a short `idle_timeout_secs`, open a browser, wait past the timeout, and assert the process tree is gone.
- Explicitly close a session and assert its tree is gone; sample the PIDs before and after.
- Record the timing and the PID tree, not only “closed”.

### F — Workspace byte identity

- Hash the workspace (excluding `.git` and `target` if the lane uses a repository; state the scope) before and after a screenshot.
- Assert equality. The artifact store holds the bytes; the workspace gains no file.

### G — Control-port redaction

- Enumerate every success and error path that can include the debugging endpoint: successful navigation, screenshot, a launch failure, a navigation failure, a review report, an approval refusal.
- Assert the port string never appears in the model-visible text.
- Add a positive control: the endpoint is present in the private session state the test reads, so the assertion is not vacuous.

### H — Absent binary

- Point the managed root at an empty directory and call the tool.
- Assert the error names `codegg browser install` and that no download is attempted (the installer is not on the tool path; assert the install function is not called, or point the download host at a closed loopback port and assert no connection).
- A configured candidate that is not a verified pin remains a candidate, not a launch binary.

### I — Durable artifact and transcript

- Repeat the public navigation with a real session artifact store, not `InMemoryArtifactStore`. Resolve the handle after a restart and compare the bytes.
- Record an isolated-lane transcript: the commands, the approval, the tool result and the attachment name. The model description is not part of this milestone.

## 7. Ordered work packages

### A — Local-only and scheme

Acceptance: live allow and refuse cases in both modes; the refusal text names the host or the scheme.

### B — Approval

Acceptance: granted and denied cases; the denied action did not run.

### C — Concurrency and lifecycle

Acceptance: two profiles, two trees, one close leaves the other; idle close and explicit close both end the tree.

### D — Workspace and redaction

Acceptance: byte-identical workspace; the port never appears in six text paths; a positive control proves the endpoint exists in private state.

### E — Absent binary

Acceptance: the install command is named; no network attempt.

### F — Durable artifact

Acceptance: a real store, a restart, the same bytes.

### G — Record

Acceptance: the P005 §2 matrix has a receipt for each local row; the model description remains the only open condition.

## 8. Failure, cancellation, restart, contention semantics

- A failed launch leaves no orphan tree; the test asserts the tree is gone after the error.
- A denied approval leaves the session alive; the browser is not required to have started.
- Two sessions must not share a profile directory; the uniqueness test is part of the gate.
- The idle reaper runs on a timer; the test waits for the reaper's own completion signal, not a fixed sleep, or records the elapsed bound if no signal exists.

## 9. Compatibility and migration

No config, wire or storage change. The live lane uses the existing `[browser]` config; the absent-binary case points the managed root elsewhere without changing the schema.

## 10. Required tests

- `cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome`
- the browser unit families: `cargo test -p codegg --lib browser::`
- the approval lane (`tui-test` or the existing approval harness)
- `python3 scripts/check_test_assertion_quality.py` and `check_test_duplication.py`

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib browser::
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
```

## 12. Documentation updates

- `docs/browser.md`: the local-only behaviour, the approval split, the idle close, the absent-binary message and the egress boundary (shared with E001/E006; one edit, not three).
- `architecture/tui.md` or the browser architecture note: the eight gates and their receipt paths.
- P005's closure record: the local/credential split and the new receipts.
- The registry: P005 becomes conditionally closed on the model description, not blocked on the environment.

## 13. Acceptance criteria

1. Live `local_only` allows the allowlisted host and `127.0.0.1` and refuses another host by name.
2. Live `file:` refusal names the scheme in both modes.
3. `browser_act` is approval-gated; granted runs, denied does not.
4. Two concurrent sessions use distinct profiles and distinct trees; closing one leaves the other.
5. Idle close and explicit close both end the process tree, with the PIDs recorded.
6. A screenshot leaves the workspace byte-identical.
7. The control port never appears in any success or error text; a positive control proves the endpoint exists in private state.
8. An absent managed binary names `codegg browser install` and attempts no download.
9. A durable artifact handle resolves after a restart.
10. The isolated-lane transcript exists; the model description is named as the one credential-bound condition.

## 14. Stop conditions

Stop and report rather than improvise if:

- the pinned shell is absent on the host and the installer would need a network download the lane cannot perform;
- the approval flow requires a provider model to reach the tool (it should not);
- the idle reaper has no observable completion and a fixed sleep would be the only evidence;
- the workspace hash requires excluding more than `.git`/`target` and the exclusion would hide a write;
- a gate needs the public internet beyond the already-pinned example.com case.

## 15. Closure evidence required

- The eight-gate table with a receipt line each.
- The PID trees, the byte hashes, the redaction positive control and the absent-binary message.
- The durable artifact handle and the post-restart bytes.
- The old and new P005 status paragraphs, quoted.
- The exact commands and exit codes.

## 16. Handoff notes

The eight gates are local. Do not repeat the earlier record's conflation of “no provider credential” with “cannot test the browser”: the credential is needed for the model's description of a screenshot, not for the policy, approval, lifecycle, workspace or redaction checks. If a gate genuinely needs a credential, name it and stop; do not mark the other seven blocked.
