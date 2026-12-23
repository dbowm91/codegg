# E005 browser local-acceptance receipt

Collected: 2026-12-05
Scope: browser-local acceptance evidence only. No screenshot-to-model description or provider inference was attempted. The only public URL opened was the pinned https://example.com used by the live screenshot acceptance; other live checks used an in-process loopback server.

## Local acceptance transcript

- Managed binary: Chrome for Testing 158.0.8127.107 at /Users/davidbowman/Library/Application Support/codegg/browser/chrome-headless-shell-mac-arm64/chrome-headless-shell.
- Command CARGO_BUILD_JOBS=2 cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture: passed, 2 tests. The integration fixture is served on loopback and returned desktop/mobile PNG attachments browser-desktop-1280x800.png and browser-mobile-375x812.png.
- Command CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --lib --features browser-real-chrome-tests browser:: -- --nocapture: passed, 30 tests, 0 failed. Recorded live outputs:
  - local-only opens: http://localhost:58512/ and http://127.0.0.1:58512/;
  - blocked local-only host: blocked.invalid (refusal before browser launch; no public request);
  - public-mode and local-only file refusal: browser URL scheme is not allowed: file;
  - absent binary: browser launch is unavailable: no verified managed shell is installed; run codegg browser install; installer call count remained zero;
  - concurrent process trees before close: first [43280, 43281, 43282, 43287], second [43343, 43344, 43345, 43346]. The test asserted distinct profiles/trees; closing the first removed its tree/profile and left the second's PID/profile alive, then closing the second removed its tree/profile;
  - idle close: elapsed_ms=840; tree [43470, 43471, 43472, 43473] was gone;
  - public screenshot: https://example.com/, tool attachment browser-screenshot.png; durable artifact handle ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0; 79,208 bytes, SHA-256 5f1c79396d0a770d22f47a9265428ee5de898f8f0093878ed72db24a37695490. The test read the handle after constructing a new FileArtifactStore and asserted byte-for-byte equality with the original screenshot;
  - workspace fingerprint scope: recursive workspace paths/types/content, excluding only root .git and target; before and after both 135a191a4ab4f116a9d7bbb38c2f784ad0e74589a1c30d2c7eb1b04cb83334d0;
  - review result: Browser review: passed (0 failed, 0 unmeasured); file refusal after startup still named file.
- Redaction checks passed: the private endpoint was positively read from session state and its profile's DevToolsActivePort file. Actual open/review/screenshot/file-refusal outputs omitted the port. Synthetic success payloads (text, structured JSON, media type and attachment name) and port-bearing launch/navigation/approval-refusal error variants were scrubbed. The receipt records the positive control as private_endpoint=confirmed, not the port value.
- Chrome-backed agent-loop command `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --features browser-real-chrome-tests --test agent_loop -- agent_loop_harness::browser_act_approval_records_grant_deny_and_pending_args --exact --nocapture`: exit 0; 1 passed, 0 failed (576 filtered out). The `AllowOnce` `PermissionPending` event reported `tool=browser_act`, `args=None`; its result included `Browser evaluate result: "grant-ran"`. The `DenyOnce` event likewise reported `tool=browser_act`, `args=None`; its tool result was `Tool 'browser_act' denied by user`. The post-denial probe returned `Browser evaluate result: "not-executed"`, confirming the denied DOM mutation was a no-op. The test records only args presence and does not compare a payload.
- TUI renderer command `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg-tui --test tui_render -- tui::browser_act_permission_dialog_renders_tool_and_action_arguments --exact --nocapture`: exit 0; 1 passed, 0 failed (1289 filtered out). It verifies the renderer displays the `browser_act` title and action/target when synthetic args are supplied; this does not demonstrate that the real pending event supplies args.
- Metadata literal refusal is covered by the passing browser unit tests, including ipv4_link_local_metadata_is_refused_in_every_mode; no separate live metadata navigation was attempted.
- Base unit command CARGO_BUILD_JOBS=2 cargo test -p codegg --lib browser:: passed, 28 tests, 0 failed.
- Commands python3 scripts/check_test_assertion_quality.py and python3 scripts/check_test_duplication.py: both passed. rustfmt --edition 2021 src/browser/tools.rs src/browser/session.rs src/browser/provision.rs and git diff --check also passed. scripts/verify.sh was not run.

## Acceptance status and limits

| Gate | Result |
|---|---|
| Public navigation, screenshot attachment, durable handle/restart | Passed; evidence above. |
| Egress refusal: local-only, schemes, metadata literal | Live local-only allow/refusal and public/local-only `file:` refusal passed. Metadata-literal refusal is covered by policy tests in both modes; no live metadata navigation was attempted. |
| `browser_act` grant/deny execution | **Passed.** Both real pending events named `browser_act` and carried `args=None`; grant returned `Browser evaluate result: "grant-ran"`, denial returned `Tool 'browser_act' denied by user`, and the follow-up probe returned `Browser evaluate result: "not-executed"`. Approval-display limitations are separate below. |
| Separate profiles/process trees, explicit close, idle close | Passed; PID evidence above. |
| Workspace byte identity | Passed in the final focused and full-family runs with the specified exclusions; no exclusions were broadened. An earlier run failed this assertion (aa3ff2b63dc2f8a4ee7d389255330099d5e09de8846903228463fe4c0a5d384e before, eb20faf28baa7cabeafcef3ce5dabb4ea33cb3d397d7124d901eb3484775ad9b after). The later exact test and full suite passed with identical hashes; the earlier mismatch was not attributed to a specific file. |
| Control-port redaction | Passed for the live outputs and success/error surfaces described above, with a positive private-state control. |
| Missing binary/no implicit installation | Passed; install command named, installer call count unchanged. |
| Screenshot model description / credential-bound transcript | Explicitly excluded; no provider credential or model description was used. The §15 isolated-lane transcript remains outstanding. |

## Approval display limitation (separate from grant/deny execution)
Both live permission events carried no action args. `permission_result_for_level` constructs `PermissionRequest { tool, path, args: None }` for `PermissionLevel::Ask` (`src/permission/mod.rs:222-234`); the `PermissionRequest.args` field is `Option<serde_json::Value>` (`src/permission/mod.rs:287-292`). The synthetic-args TUI test proves rendering only when args are supplied. `ApprovalRequest` has fields `tool`, `path`, `args_summary`, `escalation_reasons`, `effect_metadata`, `policy_revision`, `session_id`, and `turn_id` (`src/permission/approval.rs:57-68`); `browser_act` accepts `action`, `target`, `text`, `value`, `path`, and `expression` (`src/browser/tools.rs:825-838`), with no current-URL field. Showing the action args or current URL in approval would require an approval-contract change; no permission code was changed.

## Documentation sentence

Old: The browser egress policy checks only the initial URL; DNS answers, redirects, and subresource requests are not filtered.

New: Each browser-tool open action checks the requested top-level URL; DNS answers, redirect destinations, and subresource requests are not filtered.

Source re-verification: `BrowserTool::run` applies `EgressPolicy::check` to the parsed URL for `action == "open"`; `BrowserActTool::run` does not apply that check. The sentence is scoped to the explicit browser-tool open path and is not evidence of egress filtering for navigation caused by `browser_act`. The screenshot description in docs/browser.md was left unchanged.

## Source verification

Verified 2026-12-05 against `EgressPolicy::check` in `src/browser/policy.rs`; `BrowserTool::run` and `BrowserActTool::parameters`/`run` in `src/browser/tools.rs`; `permission_result_for_level` and `PermissionRequest.args` in `src/permission/mod.rs`; `ApprovalRequest` in `src/permission/approval.rs`; `PermissionDialog::render` and the focused renderer test; the live browser acceptance tests in `src/browser/tools.rs`; `FileArtifactStore::get_media_bytes` in `src/context/artifact.rs`; and the exact focused test output recorded above.