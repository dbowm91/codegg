# Closure Evidence Completion E005 — Browser Local Acceptance Closure Status

Status: conditionally closed — criteria 1–9 and criterion 10's transcript-artifact clause have local evidence at the scope this record's receipts name. The criterion 10 model-description and model-driven-iteration clause is the single remaining condition, restated on 2026-12-08 in capability terms rather than credential terms: a configured, credentialed model whose `ModelInfo.supports_vision` is true. The active configured connection (`opencodego2`, `other:opencode_go`) is credentialed and publishes 18 models; every persisted `supports_vision` value is false, which `crates/codegg-providers/src/openai_compatible.rs` defines as "not advertised by discovery" and ADR-0082 records as unknown, never incapable. No screenshot-to-model description and no model-driven iteration is claimed. P005's launch, idle-close, dependency-warning and older-build measurements are recorded in `plans/closure/agent-media-and-browser/receipts/P005-measurements-2026-12-05.md`.

Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/005-browser-local-acceptance.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Source P005 closure: `plans/closure/agent-media-and-browser/005-status.md`
Repository baseline reviewed: `612a575c1` (the worktree contains shared uncommitted changes)
Implementation commits: none.
Receipt: `plans/closure/agent-media-and-browser/receipts/E005-local-acceptance-2026-12-05.md`

## 1. Executive finding

The receipt supports local acceptance evidence for criteria 1–9, with policy-only evidence clearly separated from live calls. The live `browser_act` grant and deny path passed; both approval events named `browser_act` and carried `args=None`. The action and current-URL display limitation is separate from execution: the renderer test supplies synthetic args, while the real pending events carry none and the current approval contract has no current-URL field. Criterion 10 remains owner-blocked and is not claimed.

## 2. Eight local gates — criteria 1–8

The browser-suite command below is recorded as passed (30 tests, 0 failed); its numeric exit code was not separately printed in the receipt, and a passing Cargo test is reported as exit 0.

| # | Criterion | Command and exit | Observed result |
|---|---|---|---|
| 1 | Live `local_only` allows the allowlisted host and `127.0.0.1`, and refuses another host by name | `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --lib --features browser-real-chrome-tests browser:: -- --nocapture` — exit 0; 30 passed, 0 failed | Opens at `http://localhost:58512/` and `http://127.0.0.1:58512/`; `blocked.invalid` was refused before browser launch, by name, with no public request. Met for these live calls. |
| 2 | Live `file:` refusal names the scheme in both modes | same suite — exit 0; 30 passed | Public and `local_only` refusals both returned `browser URL scheme is not allowed: file`. Met for the recorded live calls. |
| 3 | `browser_act` is approval-gated; grant runs and denial does not | `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --features browser-real-chrome-tests --test agent_loop -- agent_loop_harness::browser_act_approval_records_grant_deny_and_pending_args --exact --nocapture` — exit 0; 1 passed | Both pending events named `browser_act` with `args=None`; grant included `Browser evaluate result: "grant-ran"`; denial returned `Tool 'browser_act' denied by user`; the post-denial probe returned `Browser evaluate result: "not-executed"`. Met for execution; display is limited separately in §4. |
| 4 | Two live sessions use distinct profiles and trees; closing one leaves the other | browser suite — exit 0; 30 passed | Trees `[43280, 43281, 43282, 43287]` and `[43343, 43344, 43345, 43346]`; closing the first removed its tree and profile and left the second alive. Met. |
| 5 | Idle and explicit close end the process tree, with PIDs recorded | browser suite — exit 0; 30 passed | Explicit close is criterion 4's evidence; idle close recorded `elapsed_ms=840` and tree `[43470, 43471, 43472, 43473]` gone. Met for the recorded close cases. |
| 6 | A screenshot leaves the workspace byte-identical | browser suite — exit 0; 30 passed | Recursive paths, types and contents, excluding only root `.git` and `target`, had the identical fingerprint `135a191a4ab4f116a9d7bbb38c2f784ad0e74589a1c30d2c7eb1b04cb83334d0`. Met for the stated scope. |
| 7 | The control port never appears in success or error text; a positive private-state control proves the endpoint exists | browser suite — exit 0; 30 passed | The endpoint was read from private session state and `DevToolsActivePort`; live open, review, screenshot and file-refusal outputs omitted it, and synthetic success payloads plus launch, navigation and approval-refusal errors were scrubbed. Met for the enumerated surfaces; no broader claim is made. |
| 8 | An absent managed binary names `codegg browser install` and attempts no download | browser suite — exit 0; 30 passed | Refusal text `browser launch is unavailable: no verified managed shell is installed; run codegg browser install`; the installer call count stayed zero. Met. |

## 3. Criteria 9 and 10

**Criterion 9 — a durable artifact handle after reconstruction.** The browser suite (exit 0, 30 passed) records screenshot attachment `browser-screenshot.png`, handle `ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0`, 79,208 bytes and SHA-256 `5f1c79396d0a770d22f47a9265428ee5de898f8f0093878ed72db24a37695490`. A newly constructed `FileArtifactStore` resolved the handle and the test asserted byte-for-byte equality. Met at the store-reconstruction scope the receipt records; no application-process restart is claimed.

**Criterion 10 — the isolated-lane transcript, with the model description named as credential-bound.** Not demonstrated, and no command or exit code is recorded for it: the receipt states that no provider credential was available and that screenshot-to-model description and provider inference were not attempted. The isolated-lane transcript, the model description and the model-driven iteration are the single owner-blocked condition. It is named, not claimed.

Two P005 §15 items beyond this plan's ten criteria are also unrecorded: the measured browser launch time, and the older-build `[browser]` configuration answer with the dependency-warning measurement. Neither is a local gate this milestone could close.

## 4. Approval-detail display limitation

Grant and deny execution is one fact; what the real dialog can display is another. `permission_result_for_level` constructs `PermissionRequest { tool, path, args: None }` for `PermissionLevel::Ask` in `src/permission/mod.rs`, and `PermissionRequest.args` is `Option<serde_json::Value>`. The Chrome-backed events confirmed `None` for both decisions. The renderer command `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg-tui --test tui_render -- tui::browser_act_permission_dialog_renders_tool_and_action_arguments --exact --nocapture` exited 0 with 1 passed, but it supplied synthetic args. `ApprovalRequest` in `src/permission/approval.rs` has no current-URL field, and `BrowserActTool::parameters` in `src/browser/tools.rs` accepts no URL. Showing action args or the current URL would require an approval-contract change; no permission code was changed.

## 5. Verification executed

The receipt also records:

- `CARGO_BUILD_JOBS=2 cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture` — passed, 2 tests; the loopback fixture produced `browser-desktop-1280x800.png` and `browser-mobile-375x812.png`.
- `CARGO_BUILD_JOBS=2 cargo test -p codegg --lib browser::` — passed, 28 tests, 0 failed.
- `python3 scripts/check_test_assertion_quality.py` and `python3 scripts/check_test_duplication.py` — both passed.
- `rustfmt --edition 2021` on `src/browser/tools.rs`, `src/browser/session.rs` and `src/browser/provision.rs`, and `git diff --check` — passed.
- `scripts/verify.sh` — not run by this milestone.

## 6. Invariant review

The receipt's egress statement is scoped to explicit `BrowserTool::run` opens: `EgressPolicy::check` validates the requested top-level URL. It claims no DNS-answer, redirect-destination or subresource filtering, and does not extend the claim to `browser_act` navigation. The only public URL recorded is `https://example.com`; the approval test uses loopback.

## 7. Failure and recovery review

The approval harness waited for the real `PermissionPending` event, answered through the scoped permission registry, then checked the granted result, the denied result and the post-denial DOM probe. No screenshot-to-model or provider-inference outcome is claimed.

## 8. Compatibility and migration review

No compatibility or migration result is claimed by this receipt, and the older-build `[browser]` question is one of the two named §15 gaps rather than a verified answer.

## 9. Security review

The receipt records a positive private-state control for the DevTools endpoint and port omission or scrubbing on the listed live and synthetic surfaces. Its egress claim remains top-level-only, consistent with `EgressPolicy::check`.

## 10. Documentation and operations

The receipt records the revised egress sentence in `docs/browser.md`: each browser-tool `open` checks the requested top-level URL, while DNS answers, redirect destinations and subresources are not filtered. The screenshot description in that guide is unchanged.

## 11. P005 status transition — applied

`plans/closure/agent-media-and-browser/005-status.md` now reads `conditionally closed` and names the three remaining items: the credential-bound screenshot-to-model description, the measured launch time, and the older-build configuration answer with the dependency-warning measurement. Its `### Correction 14 (2026-12-05)` block quotes the previous `blocked` paragraph and the new one verbatim and records the reason. The registry row for P005 carries the same word and the same conditions.

## 12. Registry updates

`plans/registry.md`'s agent-media summary and detail rows now read `conditionally closed` for P005 and P006, with the single credential-bound condition named and the local evidence pointed at this receipt and E006's.

### Correction 1 (2026-12-05) — criterion 10's transcript clause is met; the model condition remains credential-bound

Previous status text:
````text
Status: conditionally closed — criteria 1–9 have local evidence at the scope the E005 receipt records, and criterion 10 is the one owner-blocked, credential-bound condition: no provider credential was available, so no screenshot-to-model description and no model-driven iteration was performed. This condition is named, not claimed. Two further items from P005's own §15 are likewise unrecorded and named: the measured browser launch time, and the older-build `[browser]` configuration answer with its dependency-warning measurement.
````

Corrected status text:
````text
Status: conditionally closed — criteria 1–9 and criterion 10's transcript-artifact clause have local evidence. The criterion 10 model-description and model-driven-iteration clause is the single owner-blocked, credential-bound condition; no provider credential was used and no model interpretation is claimed. P005's launch, idle-close, dependency-warning and older-build measurements are recorded in `plans/closure/agent-media-and-browser/receipts/P005-measurements-2026-12-05.md`.
````

Previous criterion 10 text:
````text
**Criterion 10 — the isolated-lane transcript, with the model description named as credential-bound.** Not demonstrated, and no command or exit code is recorded for it: the receipt states that no provider credential was available and that screenshot-to-model description and provider inference were not attempted. The isolated-lane transcript, the model description and the model-driven iteration are the single owner-blocked condition. It is named, not claimed.
````

Corrected criterion 10 text:
````text
**Criterion 10 — transcript artifact met; model description credential-bound.** The transcript artifact is `plans/closure/agent-media-and-browser/receipts/E010-two-run-transcript-2026-12-05.md`. It names two separate credential-free runs, not one isolated agent lane: the live approval harness recorded the pending `browser_act` events with `args=None`, the grant result and the denial/no-op result; the screenshot run recorded attachment `browser-screenshot.png`, its durable handle, byte size and digest. Met for the transcript-artifact clause. The model description and model-driven iteration remain credential-bound and are not claimed.
````

Reason: The two commands and observed outputs are transcribed in the named receipt. `tests/agent_loop/agent_loop_harness.inc::browser_act_approval_records_grant_deny_and_pending_args` is the approval run; `src/browser/tools.rs::live_browser_tool_navigates_and_stores_a_screenshot_artifact` is the screenshot run. These were two separate runs, not a provider-backed lane. No credential was available or used. Earlier historical sections are not rewritten.

### Correction 2 (2026-12-08) — the credential reason is obsolete; the condition is restated in capability terms

Previous first status line, quoted:

````text
Status: conditionally closed — criteria 1–9 have local evidence at the scope the E005 receipt records, and criterion 10 is the one owner-blocked, credential-bound condition: no provider credential was available, so no screenshot-to-model description and no model-driven iteration was performed. This condition is named, not claimed. Two further items from P005's own §15 are likewise unrecorded and named: the measured browser launch time, and the older-build `[browser]` configuration answer with its dependency-warning measurement.
````

New first status line:

````text
Status: conditionally closed — criteria 1–9 and criterion 10's transcript-artifact clause have local evidence at the scope this record's receipts name. The criterion 10 model-description and model-driven-iteration clause is the single remaining condition, restated on 2026-12-08 in capability terms rather than credential terms: a configured, credentialed model whose `ModelInfo.supports_vision` is true. The active configured connection (`opencodego2`, `other:opencode_go`) is credentialed and publishes 18 models; every persisted `supports_vision` value is false, which `crates/codegg-providers/src/openai_compatible.rs` defines as "not advertised by discovery" and ADR-0082 records as unknown, never incapable. No screenshot-to-model description and no model-driven iteration is claimed. P005's launch, idle-close, dependency-warning and older-build measurements are recorded in `plans/closure/agent-media-and-browser/receipts/P005-measurements-2026-12-05.md`.
````

Previous criterion 10 text, quoted:

````text
**Criterion 10 — transcript artifact met; model description credential-bound.** The transcript artifact is `plans/closure/agent-media-and-browser/receipts/E010-two-run-transcript-2026-12-05.md`. It names two separate credential-free runs, not one isolated agent lane: the live approval harness recorded the pending `browser_act` events with `args=None`, the grant result and the denial/no-op result; the screenshot run recorded attachment `browser-screenshot.png`, its durable handle, byte size and digest. Met for the transcript-artifact clause. The model description and model-driven iteration remain credential-bound and are not claimed.
````

Corrected criterion 10 text:

````text
**Criterion 10 — transcript artifact met; model description restated in capability terms.** The transcript artifact is `plans/closure/agent-media-and-browser/receipts/E010-two-run-transcript-2026-12-05.md`. It names two separate credential-free runs, not one isolated agent lane: the live approval harness recorded the pending `browser_act` events with `args=None`, the grant result and the denial/no-op result; the screenshot run recorded attachment `browser-screenshot.png`, its durable handle, byte size and digest. Met for the transcript-artifact clause. The model description and model-driven iteration are now the exact condition "a configured, credentialed model whose `ModelInfo.supports_vision` is true"; the 2026-12-08 inventory found no such model and records every false as ADR-0082's unknown state. No description is claimed.
````

Reason: The stated reason — no provider credential was available — is obsolete: `codegg auth status` reports an `opencode_go` API-key credential, and the active `opencodego2` connection is credentialed. The condition itself is not discharged. The 2026-12-08 capability inventory found zero rows with `supports_vision = 1` across every configured connection and persisted revision. `crates/codegg-providers/src/openai_compatible.rs` encodes an unadvertised capability as `false`, and `crates/codegg-providers/src/provider_core.rs::ModelInfo::image_discovery` maps only `true` to a positive fact, so ADR-0082's unknown state applies and no model is called incapable. The inventory, its query, and the credential status are in `plans/closure/closure-evidence-completion-corrective/receipts/e012-capability-inventory-20261208.json`. Earlier historical sections are not rewritten.

## Source verification

Verified 2026-12-05 against the E005 implementation plan §§13 and 15; the E005 local-acceptance receipt; `permission_result_for_level` and `PermissionRequest.args` in `src/permission/mod.rs`; `ApprovalRequest` in `src/permission/approval.rs`; `BrowserTool::run`, `BrowserActTool::parameters` and `EgressPolicy::check`; the focused commands and outcomes recorded in the receipt; and the P005 status paragraphs quoted by its Correction 14.
