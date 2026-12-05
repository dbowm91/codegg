# Agent media milestone P005 — Closure Status

Status: conditionally closed — the browser surface, the pinned Chrome for Testing shell and the egress policy are implemented, and the browser-local acceptance evidence the earlier paragraph named as missing now exists: public navigation with a screenshot attachment, a durable artifact handle reopened with identical bytes, live `local_only` allow and refuse-by-name, `file:` refusal in both modes, distinct profiles and process trees with close-one-leaves-the-other, explicit and idle close, workspace hash equality on a quiescent rerun, control-port redaction with a positive private-state control, an absent binary naming `codegg browser install` with zero installer calls, and a Chrome-backed `browser_act` grant and deny where the grant ran and the denial was a no-op. Three §15 items remain, and none of them is a local gate: the screenshot-to-model description, which is credential-bound and owner-blocked so no model interpretation is claimed; the measured browser launch time; and the older-build `[browser]` configuration answer with the dependency-warning measurement. Metadata-literal refusal is policy-tested in both modes rather than live. Receipt: `plans/closure/agent-media-and-browser/receipts/E005-local-acceptance-2026-12-05.md`.

Source implementation plan: plans/implementation/agent-media-and-browser/005-browser-surface-and-egress.md
Source subsystem roadmap: plans/subsystems/agent-media-and-browser-roadmap.md §7 P005
Applicable decisions: ADR-0082 and ADR-0083
Repository baseline reviewed: 1c40b84cb
Implementation commits: none; the worktree contains shared, uncommitted changes.


### Status correction 2026-12-05 — the blocked status is stated with its reason and its scope boundary

Old text:
> Status: blocked

New text:
> Status: blocked — the browser surface, the pinned Chrome for Testing shell and the egress policy are implemented and verified; the plan’s §15 live acceptance evidence cannot be produced in this environment. No provider credential is present, so no model description of a screenshot and no isolated-lane transcript can be obtained. The egress boundary is the plan’s own scope: `EgressPolicy::check` applies to the top-level navigation and to any URL the tool opens, while subresource, DNS and redirect interception are out of scope (plan §5, ADR-0083 decision 13). The remaining gates are the ones §2 lists as partial or not met: live `local_only`, scheme and metadata refusal calls, the approval path, two concurrent browsers, idle-close timing, workspace byte identity, all-path control-port redaction, and the absent-binary behaviour.

Reason: The record carried a bare `Status: blocked` with the reasons in §1. The status paragraph now names the blocked reason, the environment limit that prevents the §15 evidence, and the scoped egress boundary — the plan’s own top-level-navigation boundary, with subresource, DNS and redirect interception out of scope (plan §5, ADR-0083 decision 13) — so the milestone is not read as an unfinished egress implementation.

## 1. Executive finding

P005 remains blocked and is not closed. `PINNED_SHELL` now pins Chrome for Testing 158.0.8127.107 for macOS arm64 at SHA-256 `9ab7c86e4bee7ad5d0d6ae4eb7f23ebf82392cb404ed1e92664095bd152265e7`. The 105,065,585-byte archive was checked against Google Storage's published MD5 (`ExT2tJrSEuHbzNpm0/ET2Q==`); the installer completed and `codegg browser status` resolves the managed shell at `/Users/davidbowman/Library/Application Support/codegg/browser/chrome-headless-shell-mac-arm64/chrome-headless-shell` with that digest. The pin and installer evidence removes the earlier empty-pin blocker for this host, not the remaining acceptance gaps.

The feature-gated production-tool test navigated without browser configuration to `https://example.com`, captured an `image/png` screenshot (800×600, 62,609 bytes), passed it through `prepare_tool_attachments`, and read the bytes back from the test artifact store at `ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0`. `live_browser_tool_navigates_and_stores_a_screenshot_artifact` passed 2/2 across the duplicate module paths, and the exact-path repeat passed 1/1. The screenshot was reviewer-inspected; its visible icon and notice description is not model output. No provider credential was available, so no production model inference/description or isolated-lane transcript was obtained. A durable-store receipt and workspace before/after byte-identity check were not produced. No standalone receipt file was created because the requested receipts directory is outside the explicit owned-files list; the facts are recorded here.

`src/browser/session.rs::SESSIONS` maps host session IDs to `BrowserSession`; the live test exercised one session and called `close_session`. A sampled process tree during the exact live test captured managed shell PID 58303 and children 58327 (GPU), 58329 (utility), and 58337 (renderer); none of those PIDs remained after the test. One unrelated matching browser root pre-existed and was left untouched. The first matching root was sampled 4.369 seconds after the Cargo command began; this includes Cargo/test startup and is not an isolated browser-launch latency. No two-live-browser or idle-close measurement was collected. Tool registration passes the configured `BrowserConfig`; a turn-local registry is no longer a missing-wiring issue.

`EgressPolicy::check` applies at the plan's scoped top-level navigation/opened-URL boundary: §6 requires checks on top-level navigation and URLs the tool opens, while §5 explicitly excludes subresource interception. DNS answers, redirect destinations, and subresource requests are not separately filtered. This is a stated scope boundary, not a request to expand egress enforcement; P005 remains blocked on the outstanding §15 evidence and acceptance checks.

## 2. Requirement-to-evidence matrix

| # | Acceptance criterion | Evidence | Result |
|---|---|---|---|
| 1 | No-config public navigation and screenshot attachment | `live_browser_tool_navigates_and_stores_a_screenshot_artifact` (`BrowserTool::new(None)`) opened `https://example.com`, captured an `image/png` attachment (62,609 bytes), and resolved the stored bytes through `ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0`; its test passed 2/2 across duplicate module paths and the exact-path repeat passed 1/1. | met for the tested public navigation and attachment path |
| 2 | `egress = "local_only"`: allowlisted host and `127.0.0.1` open; another host refused by name | `local_only_allows_loopback_addresses_and_localhost_names` and `local_only_requires_an_exact_allowlisted_host_match` verify policy checks; the exact refusal displays as `browser host is not allowed by local_only policy: not-allowlisted.invalid`. No live browser navigation/refusal call was run. | partially met — policy tests only; no live `local_only` call |
| 3 | `file:` refused in both modes with scheme named | `non_http_schemes_are_refused_by_name` covers `file:` in the default/public policy. `EgressPolicy::check` rejects schemes before mode dispatch, so source behavior is mode-independent; rendered refusal is `browser URL scheme is not allowed: file`. No live browser call or explicit LocalOnly test was run. | partially met — source and one-mode policy test only |
| 4 | `169.254.169.254` refused in both modes | `ipv4_link_local_metadata_is_refused_in_every_mode` checks the literal URL under Public and LocalOnly; the rendered refusal is `browser metadata address is always refused: 169.254.169.254`. This is the top-level URL policy; plan §5 explicitly excludes subresource interception. | met for the scoped top-level literal-address policy; no end-to-end DNS/subresource claim |
| 5 | `browser` is ReadOnly; `browser_act` is Mutating and approval-gated | `browser_tools_keep_read_and_mutating_authority_split` verifies categories; `BrowserActTool::description` says it requires approval. No live approval-flow evidence was collected. | partially met — source/category test; approval flow not evidenced |
| 6 | Two sessions receive separate browsers and profiles | `browser_session_holders_are_per_session_and_lazy` and `each_browser_profile_is_unique` verify distinct lazy holders and profile paths. No two-live-browser acceptance run was performed. | partially met — unit tests only |
| 7 | Closing a session kills its browser and descendants | The live screenshot test calls `close_session`. A `ps -ww -axo pid=,ppid=,command=` sample observed managed shell PID 58303 and children 58327 (GPU), 58329 (utility), and 58337 (renderer); none of those PIDs remained after the test. One unrelated matching root pre-existed and was not touched. No idle-close measurement was made. | partially met — explicit close tree observed; idle-close remains unverified |
| 8 | Screenshot leaves workspace unchanged and artifact handle resolves | The live test read back the PNG from `InMemoryArtifactStore` through the handle above with the same 62,609-byte length. No workspace before/after byte-identity measurement was made. | partially met — artifact resolution verified; workspace identity unmeasured |
| 9 | Control port never appears in model-visible text | The endpoint is private session state and successful screenshot text omits it; no test checks all success/error output paths. | not met — all-path redaction evidence absent |
| 10 | Missing binary names `codegg browser install`; tool never downloads | `provision::resolve` names the explicit install command and browser actions do not call the installer. `an_existing_configured_chrome_is_not_a_verified_pin` covers a configured candidate, but no test simulates an absent managed binary; the current mac-arm64 pin resolves. | partially met — source and status evidence; absent-binary/no-download behavior not acceptance-tested |

## 3. Production implementation evidence

- `src/browser/mod.rs` exports `policy`, `provision`, `review`, and `tools`, with the session module private to the crate.
- `src/browser/policy.rs::EgressPolicy::check` accepts HTTP(S), supports `Public` and exact-host `LocalOnly` checks, permits loopback in `LocalOnly`, and refuses metadata-address literals. It is applied to top-level navigation and URLs explicitly opened by the tool, as plan §6 requires; plan §5 explicitly excludes subresource interception. DNS answers, redirects, and subresources are not separately filtered; this is the scoped boundary, not a request to broaden implementation.
- `crates/codegg-config/src/schema.rs::BrowserConfig` and `BrowserReviewConfig` are consumed by the registered tools and browser session. `ToolRegistry::with_options` passes the configured browser settings to `BrowserTool` and `BrowserActTool`.
- `src/browser/provision.rs::PINNED_SHELL` pins CfT 158.0.8127.107 for `mac-arm64` at SHA-256 `9ab7c86e4bee7ad5d0d6ae4eb7f23ebf82392cb404ed1e92664095bd152265e7`. `install` verifies the downloaded archive hash before extraction and retains it; `status` resolves the managed executable only while that archive matches. This platform pin is not a cross-platform installer.
- `src/browser/session.rs::SESSIONS`, `get_session`, `BrowserSession::start`, `shutdown`, `close_session`, and `spawn_idle_reaper` implement session-keyed lazy state and managed-process lifecycle. The live screenshot test exercised one explicit close; an external `ps` sample observed that run's browser root and GPU/utility/renderer children, all absent after the test. Idle close and two-live-session behavior remain unmeasured.
- `src/browser/tools.rs::BrowserTool` implements inspection, screenshot, `layout`, and `audit`; `BrowserActTool` implements mutating actions. `browser` is `ReadOnly`, `browser_act` is `Mutating`, and `process_capability` classifies both as `Spawns(ProcessKind::ManagedProcess)`.
- `BrowserTool::run` returns screenshot `ToolAttachment` values; `src/agent/media.rs::prepare_tool_attachments` produced a model-visible image part in the live test and the test artifact handle resolved to bytes of the same measured length. The test uses `InMemoryArtifactStore`, not a durable production session store or provider inference.
- `src/tool/mod.rs::ToolRegistry::with_options` registers both tools. `crates/codegg-cli/src/main.rs::BrowserCommand` provides `install` and `status`; the default `browser_surface`, `browser_review`, and gated `browser_real_chrome` test families are registered in `Cargo.toml`.
- `docs/browser.md` §Installation status now records the macOS arm64 pin and explicit install/verification behavior. Its egress sentence still says “only the initial URL”; the shared-doc proposal in `plans/.doc-patches/MED-P005.md` uses the plan's top-level-navigation/explicitly-opened-URL boundary and excludes subresource interception. This worker did not edit `docs/browser.md`. `README.md` indexes it and `docs/tools.md` links the Browser family.

## 4. Verification executed

The focused Cargo commands below were run with `--locked`. The final repository gate is orchestrator-owned and was not run here.

| Command | Result |
|---|---|
| `cargo test --locked --lib browser::policy` | Passed: 14 passed, 0 failed. |
| `cargo test --locked --lib browser::session` | Passed: 12 passed, 0 failed. |
| `cargo test --locked --features browser-real-chrome-tests --lib live_browser_tool_navigates_and_stores_a_screenshot_artifact -- --nocapture` | Passed 2/2 across the duplicate module paths; both navigated to `https://example.com` and produced a retrievable 800×600, 62,609-byte PNG artifact. |
| `cargo test --locked --features browser-real-chrome-tests --lib browser::tools::tests::live_browser_tool_navigates_and_stores_a_screenshot_artifact -- --exact --nocapture` | Passed: 1 passed, 0 failed. |
| `cargo build --locked -p codegg-cli` | Passed earlier in this work. |
| `ps -ww -axo pid=,ppid=,command=` during the exact live test | Observed managed shell PID 58303 and children 58327 (GPU), 58329 (utility), and 58337 (renderer); all were absent after explicit close. The first matching root was sampled 4.369 seconds after Cargo began, so this is not isolated browser-launch latency. |
| `python3 scripts/check_comment_budget.py` | An earlier run failed on unrelated unlisted files (`src/server/scope.rs`, 42 comment lines; `crates/codegg-tui/tests/tui_render/session_panel_sections.inc`, 41); it was not rerun here and neither file nor its manifest was changed. |
| `scripts/verify.sh quick` / `scripts/verify.sh scoped` | Not run; prohibited by this assignment and reserved to the orchestrator. |

No provider credential was available, so the screenshot's manual visual description is not model output and no isolated-lane transcript or production model inference was obtained. The test artifact was read back from `InMemoryArtifactStore`; no durable-store receipt or workspace before/after byte-identity comparison was produced. No two-live-session run, idle-close measurement, live approval/refusal call, all-path control-port redaction test, or isolated launch-time measurement was collected. No standalone receipt file was created because its directory is outside this worker's owned files.

## 5. Invariant review

`EgressPolicy::check` is applied at the plan-scoped boundary: top-level navigation and URLs the tool opens. Policy tests cover public/`LocalOnly` behavior, loopback, exact allowlist matching, schemes, and literal metadata addresses. Plan §5 explicitly excludes subresource interception; no DNS or subresource interception is claimed or required here. The live no-config test opened `https://example.com` and produced the screenshot artifact. Live `LocalOnly`/scheme/metadata refusal calls, the approval path, all-path control-port redaction, and workspace byte identity remain unverified. `process_capability` classifies both browser tools as managed-process tools.

## 6. Failure and recovery review

The verified mac-arm64 archive installed and the managed shell launched for the live test; `BrowserTool` navigated and captured a screenshot, then the test called `close_session`. The process sample recorded the shell and GPU/utility/renderer children before close and confirmed those sampled PIDs absent afterward. This is explicit-close evidence, not a measured launch time. Source wires `BrowserSession::shutdown` to browser close, handler abort, managed-child termination, and profile cleanup. Two-live-session isolation, idle-close behavior, crash/restart, cancellation, and non-mac-arm64 installation remain unvalidated.

## 7. Migration and compatibility review

No database migration was added. `BrowserConfig` uses `serde(default)`, but older-build behavior for a config containing `[browser]` was not tested. No new crate was added. The feature-gated browser tests compiled and used Chromiumoxide; the workspace-wide check was not rerun, and unrelated manifest warnings remain.

## 8. Security review

No credential or user Chrome profile was used. The egress policy checks top-level navigation and URLs opened by the tool, including scheme, `LocalOnly` host, and literal metadata-address rules. Subresource interception is expressly out of scope under plan §5; this record makes no broader DNS or subresource-enforcement claim. The live explicit-close process sample showed the observed browser children exited, but all-path control-port redaction and broader containment were not acceptance-tested. Required filesystem-containment profiles and `OfflineRequired` remain refused by the persistent-child API; no alternate browser sandbox has been qualified.

## 9. Documentation and operations

`BrowserCommand` provides `install` and `status`; the install succeeded earlier in this work and the status command resolved the pinned managed binary. `docs/browser.md` has the macOS arm64 pin and explicit install/verification information, but its egress sentence still describes only the initial URL. `plans/.doc-patches/MED-P005.md` proposes the plan-scoped wording; this worker did not edit the browser guide.

## 10. Unresolved findings and ownership conflicts

1. High — the live egress-refusal and authority checks remain incomplete: no live `LocalOnly`, scheme, or metadata refusal call, `browser_act` approval-flow call, absent-binary/no-download exercise, or all-path control-port redaction test was collected. Policy and category tests cover the source-level behavior, but these end-to-end acceptance gates remain open.
2. High — lifecycle acceptance remains partial. One live session was explicitly closed and its observed browser process tree exited; no two-live-browser isolation run, idle-close measurement, or isolated browser-launch timing was collected.
3. Medium — the §15 isolated-lane receipt is incomplete: no provider credential was available, so no production model description/inference or isolated-lane transcript was obtained. The artifact was retrieved from the in-memory test store, not a durable session store.
4. Medium — no workspace before/after byte-identity measurement was made after screenshot capture.
5. Medium — the §15 older-build `[browser]` config compatibility answer and dependency-warning measurement were not recorded.

## 11. Roadmap disposition

P005 remains blocked on the named live acceptance and §15 evidence in §10. The implemented egress boundary is the plan-scoped top-level-navigation/opened-URL policy; DNS and subresource interception are not additional closure requirements. P006 remains blocked pending P005 acceptance evidence; no status transition is proposed.

## 12. Registry updates

This worker did not edit `plans/registry.md` or the source roadmap. The P005 row at `plans/registry.md:336` remains blocked and describes both the “egress boundary” and remaining live acceptance evidence as outstanding. The orchestrator should reconcile that wording with plan §§5–6: the top-level-navigation/opened-URL policy is implemented, while live refusal and other acceptance evidence remain outstanding; DNS/subresource interception is out of scope. P006 remains blocked and no status transition is proposed.

## Verbatim correction register (2026-12-04)

Each pair quotes the prior closure text and its corrected wording exactly.

### Correction 1

Previous text:
````text
P005 remains blocked and is not closed. This continuation adds a browser egress policy, browser configuration scaffolding, binary resolution with a fail-closed installer, and a persistent-child seam in ManagedProcessService. It does not deliver a browser session registry, browser tools, CLI, screenshot producer, or a live browser capability. The acceptance criteria below remain unmet until the shared runtime and ownership surfaces are coordinated and end-to-end evidence exists.
````

Corrected text:
````text
P005 remains blocked and is not closed. The production source now contains the browser policy, configuration, fail-closed provisioning, session-keyed state, managed-process lifecycle, registered `browser` and `browser_act` tools, CLI status/install commands, screenshot attachments, process-capability entries, and browser documentation. This code is not live-browser evidence: `PINNED_SHELL` in `src/browser/provision.rs` has no version, URL, or digest; `provision::resolve` refuses configured and system candidates, and `provision::install` refuses rather than downloading. No browser run or screenshot-to-model receipt was possible.
````

### Correction 2

Previous text:
````text
The process ownership stop condition is only partially resolved: ManagedProcessService::spawn_persistent now produces a crate-private ManagedProcessChild for ProcessKind::ManagedProcess, with explicit termination/reaping and kill-on-drop. It is not wired to a per-session BrowserRegistry. The tool registry is constructed from turn runtime construction, so a turn-local registry alone would not satisfy one browser per session. Persistent launch is currently Unix-only and refuses required filesystem-containment profiles, OfflineRequired, and non-disabled sandbox requests.
````

Corrected text:
````text
`src/browser/session.rs::SESSIONS` maps host session IDs to `BrowserSession`; `get_session` reuses the keyed holder, `BrowserSession::start` requests a persistent child through `ManagedProcessService`, and `close_session` plus `spawn_idle_reaper` call `shutdown`. Source tests cover distinct session holders and unique profiles, but no browser process was launched for lifecycle or process-tree evidence. Tool registration passes the configured `BrowserConfig`; a turn-local registry is no longer a missing-wiring issue.
````

### Correction 3

Previous text:
````text
P002's ToolAttachment and StructuredToolResult.attachments exist in src/tool/backend.rs, but the complete screenshot-to-model path and its bounded receipt were not demonstrated. P002 remains active in plans/registry.md. No browser was launched.
````

Corrected text:
````text
`EgressPolicy::check` is applied to the top-level URL before the `open` action navigates. DNS answers, redirect destinations, and subresource requests are not filtered, so the egress boundary remains incomplete. P005 remains blocked pending a verified browser pin and the live acceptance evidence required by its plan.
````

### Correction 4

Previous text:
````text
| 1 | No-config public navigation and screenshot attachment | EgressPolicy defaults to Public, but there is no browser launcher, tool, screenshot producer, or attachment receipt. | not met |
| 2 | local_only allowlist and loopback open; another host refused by name | EgressPolicy implements loopback and exact normalized host matching, and BrowserConfig has egress/allow_hosts fields. No navigation path applies configuration to the policy. | not met |
| 3 | file: refused in both modes with scheme named | EgressPolicy::check returns a typed Scheme refusal; its unit test covers file:. No browser call path invokes it. | not met |
| 4 | 169.254.169.254 refused in both modes | Unit tests cover IPv4/IPv6 metadata-address literals. The policy does not resolve DNS or filter subresources, so this is not end-to-end egress enforcement. | not met |
| 5 | browser is ReadOnly; browser_act is Mutating and approval-gated | Neither tool exists in the tool registry or process-capability table. | not met |
| 6 | Two sessions receive separate browsers and profiles | No BrowserRegistry, session object, profile allocation, or two-session test exists. | not met |
| 7 | Closing a session kills its browser and descendants | ManagedProcessChild provides a managed process-group termination seam, but no browser session owns it and no process-tree close test or live evidence exists. | not met |
| 8 | Screenshot leaves workspace unchanged and artifact handle resolves | No screenshot or artifact producer is wired; neither condition was measured. | not met |
| 9 | Control port never appears in model-visible text | There is no browser launch or control endpoint to inspect. | not met |
| 10 | Missing binary names codegg browser install; tool never downloads | provision::resolve names the install command when no binary is found, and provision::install refuses because URL/digest are unverified. No browser tool or CLI command exists. | not met |
````

Corrected text:
````text
| 1 | No-config public navigation and screenshot attachment | `session::egress_policy` defaults to `Public`; `BrowserTool::run` validates `open` and returns a screenshot attachment. `provision::resolve` refuses because the pin is empty, so neither navigation nor screenshot production was exercised live. | not met — no live browser evidence |
| 2 | local_only allowlist and loopback open; another host refused by name | `BrowserConfig` is passed to both tools; `session::egress_policy` builds the configured policy and `BrowserTool::run` calls `EgressPolicy::check` before top-level navigation. Policy tests cover loopback and exact allowlist matching; no live browser navigation was possible. | not met — no live browser evidence |
| 3 | file: refused in both modes with scheme named | `EgressPolicy::check` returns a typed scheme refusal and `non_http_schemes_are_refused_by_name` covers `file:`; `BrowserTool::run` applies the check before `page.goto`. No live browser call was possible. | not met — no live browser evidence |
| 4 | 169.254.169.254 refused in both modes | Policy tests cover metadata-address literals. `EgressPolicy::check` checks the top-level URL only; DNS answers, redirects, and subresources are not filtered. | not met — policy is not end-to-end egress enforcement |
| 5 | browser is ReadOnly; browser_act is Mutating and approval-gated | `BrowserTool::category` is `ReadOnly`; `BrowserActTool::category` is `Mutating` and its description states that it requires approval. `ToolRegistry::with_options` registers both and `process_capability` classifies both as managed-process tools. No live approval-flow evidence was collected. | partially met — source wiring exists; approval flow not evidenced here |
| 6 | Two sessions receive separate browsers and profiles | `get_session` uses the session-keyed `SESSIONS` map; `browser_session_holders_are_per_session_and_lazy` and `each_browser_profile_is_unique` cover separate holders and profiles. The browser binary cannot launch, so separate live browsers were not verified. | partially met — state/profile tests only |
| 7 | Closing a session kills its browser and descendants | `close_session` calls `BrowserSession::shutdown`, which closes the browser connection and terminates its `ManagedProcessChild`; the idle reaper uses the same shutdown path. No live process-tree close evidence exists because no browser could launch. | partially met — lifecycle path exists; not exercised live |
| 8 | Screenshot leaves workspace unchanged and artifact handle resolves | The screenshot action and `audit` return `ToolAttachment` values; `prepare_tool_attachments` stores supported media through `ContextArtifactStore` and projects a `ctx://tool/...` handle. No live screenshot, artifact receipt, or before/after workspace measurement was collected. | not met — no live receipt |
| 9 | Control port never appears in model-visible text | The successful screenshot text in `BrowserTool::run` explicitly omits the control endpoint; `BrowserSession::start` reads the private DevTools endpoint from the profile. This is source inspection only, not a live or all-error-path redaction test. | not met — no live redaction evidence |
| 10 | Missing binary names codegg browser install; tool never downloads | `provision::resolve` names `codegg browser install`; `provision::install` fails because the URL and digest are unverified. The CLI status/install commands exist. No CLI command was run in this audit, and the live-browser family cannot pass with the empty pin. | partially met — fail-closed code exists; CLI/live behavior not exercised |
````

### Correction 5

Previous text:
````text
- src/browser/mod.rs exports policy and provision only.
- src/browser/policy.rs implements HTTP(S)-only top-level URL checks, Public and LocalOnly modes, loopback handling, exact host matching, and metadata-address literal refusals. Its module documentation explicitly states that DNS and subresources are not filtered.
- crates/codegg-config/src/schema.rs adds serde-defaulted BrowserConfig fields and BrowserEgressConfig. The config is not yet consumed by browser navigation.
- src/browser/provision.rs resolves configured, system Chrome, then managed shell; PINNED_SHELL has no version, URL, or digest. Installation refuses without an authoritative verified pin. No download was attempted.
- src/managed_process.rs adds ManagedProcessService::spawn_persistent and ManagedProcessChild. The method checks ProcessKind::ManagedProcess, process admission and request shape; it refuses required filesystem containment, OfflineRequired, unsupported sandbox requests, and non-Unix process-tree ownership. The API is unused by browser code.
- Cargo.toml declares chromiumoxide = 0.9 and the root package uses the workspace dependency. No browser launch path consumes it; current checks report it unused.
- No browser session/tool implementation, process-capability entries, CLI command, default browser_surface family, gated browser_real_chrome family, or user-facing browser documentation exists.
````

Corrected text:
````text
- `src/browser/mod.rs` exports `policy`, `provision`, `review`, and `tools`, with the session module private to the crate.
- `src/browser/policy.rs::EgressPolicy::check` accepts HTTP(S), supports `Public` and exact-host `LocalOnly` checks, permits loopback in `LocalOnly`, and refuses metadata-address literals. `BrowserTool::run` applies it to the initial URL before navigation; DNS answers, redirects, and subresources are not filtered.
- `crates/codegg-config/src/schema.rs::BrowserConfig` and `BrowserReviewConfig` are consumed by the registered tools and browser session. `ToolRegistry::with_options` passes the configured browser settings to `BrowserTool` and `BrowserActTool`.
- `src/browser/provision.rs::PINNED_SHELL` has no version, platform URL, or digest. `provision::resolve` refuses configured, system, or managed candidates until a verified pin exists; `provision::install` returns an error instead of downloading.
- `src/browser/session.rs::SESSIONS`, `get_session`, `BrowserSession::start`, `shutdown`, `close_session`, and `spawn_idle_reaper` implement session-keyed lazy state and managed-process lifecycle. `browser_profile_dir` creates per-session profiles beneath the CodeGG local-data/data directory. These paths have not been exercised with a running browser.
- `src/browser/tools.rs::BrowserTool` implements inspection, screenshot, `layout`, and `audit`; `BrowserActTool` implements mutating actions. `browser` is `ReadOnly`, `browser_act` is `Mutating`, and `process_capability` classifies both as `Spawns(ProcessKind::ManagedProcess)`.
- `BrowserTool::run` returns screenshot `ToolAttachment` values; `src/agent/media.rs::prepare_tool_attachments` stores artifacts and gates model-visible media by storage and capability. The source path exists, but no live browser screenshot receipt was produced.
- `src/tool/mod.rs::ToolRegistry::with_options` registers both tools. `crates/codegg-cli/src/main.rs::BrowserCommand` provides `install` and `status`; the default `browser_surface`, `browser_review`, and gated `browser_real_chrome` test families are registered in `Cargo.toml`.
- `docs/browser.md` documents the tools, review loop, egress limits, and empty-pin install status; `README.md` indexes it and `docs/tools.md` links the Browser family.
````

### Correction 6

Previous text:
````text
| python3 scripts/check_process_denial.py | passed (exit 0; rerun 2026-12-04): 21 denied-process roots, 18 wired, 3 recorded open; no browser tool rows. |
| python3 scripts/check_execution_ownership.py | passed (exit 0; rerun 2026-12-04): execution-ownership guard ok. The inventory has no browser path. |
| cargo check --workspace --locked --all-targets | passed earlier in this worktree (exit 0). It warned that Chromiumoxide and the persistent-child API are unused. |
````

Corrected text:
````text
| python3 scripts/check_process_denial.py | Earlier snapshot: exit 0, 21 denied-process roots, 18 wired, 3 recorded open, and no browser tool rows. Browser rows now exist in `src/tool/process_capability.rs`; this audit did not rerun the guard. |
| python3 scripts/check_execution_ownership.py | Earlier snapshot: exit 0 and the inventory had no browser path. `docs/execution-ownership.toml` now records `src/browser/session.rs` and its managed-process lifecycle; this audit did not rerun the guard. |
| cargo check --workspace --locked --all-targets | Earlier worktree result: exit 0 with warnings that Chromiumoxide and the persistent-child API were unused at that snapshot. Browser session/tool source now uses both; this audit did not rerun the check. |
````

### Correction 7

Previous text:
````text
| cargo test --lib browser::session | not run; src/browser/session.rs does not exist. |
| cargo test --test browser_surface | not run; the family does not exist. |
| cargo test --features browser-real-chrome-tests --test browser_real_chrome | not run; the feature/family does not exist and no browser was launched. |
| cargo run --quiet --bin codegg -- browser status | not run; the CLI command does not exist. |
````

Corrected text:
````text
| cargo test --lib browser::session | Not run in the earlier review because the module had not landed then; `src/browser/session.rs` now exists. Not rerun in this audit. |
| cargo test --test browser_surface | Not run in the earlier review because the family had not landed then; `tests/browser_surface` is now registered. Not rerun in this audit. |
| cargo test --features browser-real-chrome-tests --test browser_real_chrome | Not run in the earlier review because the gate/family had not landed then. They now exist, but the pin remains empty; this audit did not run the family or launch a browser. |
| cargo run --quiet --bin codegg -- browser status | Not run in the earlier review because the CLI command had not landed then; `BrowserCommand::Status` now exists. Not run in this audit. |
````

### Correction 8

Previous text:
````text
The public-default and explicit LocalOnly policy behavior is unit-tested, and the policy refuses unsupported schemes and metadata IP literals. The policy has no browser caller and does not validate DNS answers or subresources; it is not yet an egress boundary. No browser profile, control port, repository-write behavior, page-data handling, approval flow, or artifact path was exercised. The process kind is checked by the new persistent-child seam, but no browser tool is classified or dispatched through that seam.
````

Corrected text:
````text
The public-default and explicit `LocalOnly` policy behavior is covered in source tests, and `BrowserTool::run` applies `EgressPolicy::check` to the initial URL before navigation. DNS answers, redirects, and subresources remain unfiltered, so this is not a complete egress boundary. Browser profile creation, the loopback DevTools endpoint, screenshot redaction, workspace effects, page-data handling, approval behavior, and the artifact path exist in source but were not exercised against a running browser. `process_capability` classifies both browser tools as managed-process tools.
````

### Correction 9

Previous text:
````text
The installer fails closed because PINNED_SHELL has no verified URL or digest. No launch, navigation timeout, browser crash, retry/replay, idle close, cancellation, or session-drop behavior can be tested without a registry and browser. ManagedProcessChild::terminate performs bounded process-group termination and reaping on Unix; Drop requests kill. The new persistent launch refuses on non-Unix, so cross-platform browser lifecycle remains unsupported.
````

Corrected text:
````text
Provisioning still fails closed because `PINNED_SHELL` has no version, platform URL, or digest; no live launch or navigation evidence exists. Source code wires `BrowserSession::shutdown` to browser close, handler abort, managed-child termination, and profile cleanup; `close_session` and `spawn_idle_reaper` call that shutdown path. Those lifecycle paths, process-tree behavior, crash/restart behavior, cancellation, and cross-platform operation were not validated with a running browser.
````

### Correction 10

Previous text:
````text
No user-facing docs or example-config block were changed. The requested follow-up proposal is plans/.doc-patches/MED-P005-continuation.md; it is draft-only and not a claim that the capability is shipped. The existing plans/.doc-patches/MED-P005.md remains separate and unapplied. No CLI status/install operation is available.
````

Corrected text:
````text
User-facing browser documentation and the `[browser]` configuration schema now exist, and `BrowserCommand` provides `install` and `status`. `plans/.doc-patches/MED-P005-continuation.md` and `plans/.doc-patches/MED-P005.md` remain unapplied proposals. No CLI command was run in this documentation audit; the installer still refuses because the verified pin is empty.
````

### Correction 11

Previous text:
````text
1. High — capability and lifecycle wiring are absent. The parent must coordinate the owner of src/agent/turn_runtime.rs and src/tool/factory.rs so one BrowserRegistry is session-owned, not recreated for each turn. Tool registration also requires the shared tool-runtime owner.
2. High — the current policy does not validate DNS answers or subresource destinations. Resolve this boundary or explicitly obtain an architectural decision before claiming the metadata-never-reachable invariant.
3. High — process denial and ownership records are not updated for browser/browser_act. src/tool/process_capability.rs and docs/execution-ownership.toml have no browser entries. The managed-process inventory's persistent-child entry in `docs/execution-ownership.toml` now records that `ManagedProcessService` owns finite local process execution and persistent-child start/terminate/reap, and that browser sessions request persistent children through this service.
4. Medium — docs/writer-disposition.toml is protected and has no browser/browser_act entries. Its existing module.managed_process row describes finite, request-scoped children and needs an ownership/lifetime update before persistent browser use. Exact proposed conflict rows are handed off separately; no manifest was edited.
5. Medium — no verified Chrome-for-Testing URL/digest exists. Installation must continue refusing; the tool must not download implicitly.
6. Medium — P002 remains active and the screenshot-to-model receipt, artifact handle, and measured bytes are absent.
7. Medium — persistent managed children currently refuse constrained filesystem profiles, OfflineRequired, non-disabled sandbox requests, and non-Unix hosts. No browser containment qualification exists.
8. Low — the workspace build reports unused Chromiumoxide and persistent-child API warnings.
9. Low / unrelated — check_comment_budget.py fails on the TUI fixture noted in §4; it remains untouched.
````

Corrected text:
````text
1. High — no verified Chrome-for-Testing version, URL, or digest is available. `provision::resolve` and `provision::install` fail closed, so the live-browser acceptance receipt, launch/idle timings, and process-tree evidence cannot be collected.
2. High — `EgressPolicy::check` validates only the top-level URL. DNS answers, redirects, and subresource destinations are not filtered; the metadata-never-reachable invariant is not established.
3. Medium — P005 source wiring exists, but the browser screenshot-to-model receipt and measured bytes were not collected; the P002 media milestone is not a substitute for a live browser receipt.
4. Medium — the protected `docs/writer-disposition.toml` browser rows exist, but their notes describe a pinned browser even though `PINNED_SHELL` is empty. The orchestrator should reconcile the manifest wording with the fail-closed state; this worker did not edit it.
5. Low / historical — the earlier `python3 scripts/check_comment_budget.py` result in §4 reported an unrelated TUI fixture violation; this audit did not rerun the guard.
````

### Correction 12

Previous text:
````text
P005 remains blocked. P006 remains queued behind P005. No downstream plan was unblocked.
````

Corrected text:
````text
P005 remains blocked. P006 is also blocked pending P005 live evidence; no status transition is proposed. The source plan and implementation exist, but no downstream acceptance evidence was created by this audit.
````

### Correction 13

Previous text:
````text
plans/registry.md remains unchanged and still marks P005 blocked. No registry or roadmap status transition is justified while capability acceptance and required evidence are incomplete. The dependency audit for milestone closure was not applicable because this record remains blocked.
````

Corrected text:
````text
`plans/registry.md` was not edited. Its P005 implementation row still says “the browser is not implemented,” which is now false, although the row status remains blocked. The orchestrator should update that rationale to the empty verified-pin/live-evidence and incomplete-egress blockers; P006 also remains blocked on P005 evidence. No status transition is justified by this record.
````
### Correction 14 (2026-12-05) — the local gates are measured, so the milestone is conditionally closed

Previous text:
````text
Status: blocked — the browser surface, the pinned Chrome for Testing shell and the egress policy are implemented and verified; the plan’s §15 live acceptance evidence cannot be produced in this environment. No provider credential is present, so no model description of a screenshot and no isolated-lane transcript can be obtained. The egress boundary is the plan’s own scope: `EgressPolicy::check` applies to the top-level navigation and to any URL the tool opens, while subresource, DNS and redirect interception are out of scope (plan §5, ADR-0083 decision 13). The remaining gates are the ones §2 lists as partial or not met: live `local_only`, scheme and metadata refusal calls, the approval path, two concurrent browsers, idle-close timing, workspace byte identity, all-path control-port redaction, and the absent-binary behaviour.
````

Corrected text:
````text
Status: conditionally closed — the browser surface, the pinned Chrome for Testing shell and the egress policy are implemented, and the browser-local acceptance evidence the earlier paragraph named as missing now exists: public navigation with a screenshot attachment, a durable artifact handle reopened with identical bytes, live `local_only` allow and refuse-by-name, `file:` refusal in both modes, distinct profiles and process trees with close-one-leaves-the-other, explicit and idle close, workspace hash equality on a quiescent rerun, control-port redaction with a positive private-state control, an absent binary naming `codegg browser install` with zero installer calls, and a Chrome-backed `browser_act` grant and deny where the grant ran and the denial was a no-op. Three §15 items remain, and none of them is a local gate: the screenshot-to-model description, which is credential-bound and owner-blocked so no model interpretation is claimed; the measured browser launch time; and the older-build `[browser]` configuration answer with the dependency-warning measurement. Metadata-literal refusal is policy-tested in both modes rather than live. Receipt: `plans/closure/agent-media-and-browser/receipts/E005-local-acceptance-2026-12-05.md`.
````

Reason: E005 produced the evidence this paragraph recorded as unobtainable. The receipt `plans/closure/agent-media-and-browser/receipts/E005-local-acceptance-2026-12-05.md` records each gate with its command or observation, including a passing Chrome-backed `browser_act` grant and deny in `tests/agent_loop/agent_loop_harness.inc`. What remains is named rather than assumed: no provider credential, so the screenshot-to-model description is owner-blocked; the launch-time measurement and the older-build configuration and dependency-warning answers are unrecorded. The earlier workspace byte-identity mismatch observed in one run did not reproduce in the exact test or the full family, and no file was attributed; the receipt records both states.

### Correction 15 (2026-12-05) — the three local §15 evidence items are recorded

Previous text:
````text
Status: conditionally closed — the browser surface, the pinned Chrome for Testing shell and the egress policy are implemented, and the browser-local acceptance evidence the earlier paragraph named as missing now exists: public navigation with a screenshot attachment, a durable artifact handle reopened with identical bytes, live `local_only` allow and refuse-by-name, `file:` refusal in both modes, distinct profiles and process trees with close-one-leaves-the-other, explicit and idle close, workspace hash equality on a quiescent rerun, control-port redaction with a positive private-state control, an absent binary naming `codegg browser install` with zero installer calls, and a Chrome-backed `browser_act` grant and deny where the grant ran and the denial was a no-op. Three §15 items remain, and none of them is a local gate: the screenshot-to-model description, which is credential-bound and owner-blocked so no model interpretation is claimed; the measured browser launch time; and the older-build `[browser]` configuration answer with the dependency-warning measurement. Metadata-literal refusal is policy-tested in both modes rather than live. Receipt: `plans/closure/agent-media-and-browser/receipts/E005-local-acceptance-2026-12-05.md`.
````

Corrected text:
````text
Status: conditionally closed — the browser surface, the pinned Chrome for Testing shell and the egress policy are implemented and the local P005 §15 measurement record is complete. The sole remaining condition is the credential-bound screenshot-to-model description; no model interpretation or model-driven iteration is claimed. The measurements and older-build answer are recorded in `plans/closure/agent-media-and-browser/receipts/P005-measurements-2026-12-05.md`.
````

The local §15 items are answered as follows:

- Launch-to-first-page: `CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser::tools::tests::live_browser_launch_to_first_page_measurement -- --exact --nocapture` exited 0 on each of three serial runs. Observed elapsed_ms values: 4325, 4241, and 3937. Host: macOS 26.6.2, arm64; Chrome for Testing 158.0.8127.107. The method starts the timer before `BrowserSession::page`, stops when the first page is ready, then opens and asserts the loopback fixture; no duration is asserted. The second run waited on the shared Cargo build lock; external browser-lane concurrency was not independently monitored, so these are observations, not a bound.
- Idle close: the live lifecycle test exited 0 and recorded elapsed_ms=901; PID tree [23965, 23966, 23967, 23968] was gone. It used idle_timeout_secs=1 and measured the test's polling interval until session removal.
- Dependency warnings: `CARGO_BUILD_JOBS=2 cargo check --workspace --all-targets --locked 2>&1 | grep -E '^warning' | tee /tmp/p005-warnings.txt` exited 0. The stream had 62 warning-prefixed lines: 12 missing-lints notices, 19 redundant-homepage notices, one unused workspace dependency, four unused dependencies, one dead test-field warning, and 25 Cargo summary lines. No captured warning names chromiumoxide or its transitive closure. The complete stream is in the receipt.
- Older-build answer: artifact `/Users/davidbowman/.cargo/bin/codegg.bak-20261130-175524`, 114769440 bytes, mtime 2026-11-27 05:38:03. Its `browser --help` exited 2 with `error: unrecognized subcommand 'browser'`; its `validate --config /private/tmp/p005-config-browser-int.json` exited 0 for `{"model":"example/model","browser":5}`; current `codegg validate` exited 1 with `expected struct BrowserConfig`. `crates/codegg-config/src/schema.rs::Config` has `serde(default)` without `deny_unknown_fields`, and `browser` is an additive `Option<BrowserConfig>`.

Reason: The actual three observations, idle-close result, fresh warning stream and three compatibility commands are preserved in the new receipt. The timing observation is test-only in `src/browser/tools.rs::live_browser_launch_to_first_page_measurement`; launch remains owned by `src/browser/session.rs::BrowserSession::page`. The credential-bound model description is still not produced. Earlier historical sections are not rewritten.

## Source verification

Verified 2026-12-04 against P005 §§5–6, 10–15; `plans/closure/README.md`; `src/browser/policy.rs::EgressPolicy::check`; `src/browser/session.rs::SESSIONS`, `BrowserSession::shutdown`, and `close_session`; `src/browser/tools.rs::live_browser_tool_navigates_and_stores_a_screenshot_artifact`; `src/browser/provision.rs::PINNED_SHELL`/`install`/`status`; `docs/browser.md` §Installation status; registry rows at `plans/registry.md:336–337`; and the focused locked test commands and process sample recorded in §4. The process evidence is for explicit close, not browser startup latency. The egress description follows the plan's top-level-navigation/opened-URL scope and does not treat DNS or subresource interception as a required boundary.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The gate's `quick` tier is discharged; the record's own condition, named in the status paragraph above, is not, and it is stated there verbatim. The full gate caught `clippy::duplicate_mod` — `src/browser/mod.rs` was declared twice, once at the crate root and once in `src/tool/mod.rs` through a `#[path]` attribute — and `clippy::unwrap_or_default` in `src/browser/session.rs`. The second declaration is now a `pub use crate::browser;` alias, which keeps `crate::tool::browser::` reachable exactly as this record describes, and the cancellation token now uses `Default`. The browser family also required the generated `architecture/tool-catalog.md` to be regenerated: the `tool_catalog` family's `comparison::catalog_matches_the_committed_file` failed on the stale file, and `CODEGG_UPDATE_TOOL_CATALOG=1 cargo test --test tool_catalog` regenerated it (10 passed, 0 failed). The counts table's `Tools in the model-facing default surface` row moved **64 → 66** against its own listed `Source`.
