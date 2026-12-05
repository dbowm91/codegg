# E005 criterion 10 — two-run transcript artifact

Collected: 2026-12-05

This transcript joins two separate credential-free test runs; it is not a single isolated agent lane. No provider credential was used. The first criterion-10 clause, existence of a transcript artifact, is evidenced here. A single-lane transcript would still require one authorized agent turn to invoke the browser, approve/deny the actual pending action, pass the screenshot attachment to a configured vision-capable provider, capture the provider's description and the model-driven follow-up iteration, and record that complete turn. That model description and iteration remain credential-bound and unclaimed.

## Run 1 — live screenshot artifact

Command:

    CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser::tools::tests::live_browser_tool_navigates_and_stores_a_screenshot_artifact -- --exact --nocapture

Result: exit 0; 1 passed. The live open was https://example.com and the test produced the screenshot attachment named browser-screenshot.png. The same run printed and verified durable artifact handle ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0, 79,208 bytes, SHA-256 5f1c79396d0a770d22f47a9265428ee5de898f8f0093878ed72db24a37695490. The handle was reopened through a reconstructed FileArtifactStore and the bytes matched. The workspace fingerprint was identical before and after.

Observed output excerpt:

    MED-P005 live evidence: url=https://example.com; artifact=ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0; bytes=79208; content_sha256=5f1c79396d0a770d22f47a9265428ee5de898f8f0093878ed72db24a37695490; workspace_equal=true; private_endpoint=confirmed; redaction=passed

## Run 2 — approval harness

Command:

    CARGO_BUILD_JOBS=2 cargo test -p codegg --features browser-real-chrome-tests --test agent_loop --locked -- agent_loop_harness::browser_act_approval_records_grant_deny_and_pending_args --exact --nocapture

Result: exit 0; 1 passed. The real AllowOnce pending event named browser_act with args=None; the grant result was Browser evaluate result: "grant-ran". The real DenyOnce pending event also named browser_act with args=None; the tool result was Tool 'browser_act' denied by user. The follow-up probe returned Browser evaluate result: "not-executed", proving the denied DOM mutation was a no-op.

Observed output excerpt:

    MED-P005 browser_act grant PermissionPending.tool=browser_act args=None
    Browser evaluate result: "grant-ran"
    MED-P005 browser_act deny PermissionPending.tool=browser_act args=None
    Tool 'browser_act' denied by user
    MED-P005 browser_act denied-action probe: Browser evaluate result: "not-executed"

The screenshot run was executed before the approval run. Both used the real managed browser test surface; neither used a model credential. The source symbols are src/browser/tools.rs::live_browser_tool_navigates_and_stores_a_screenshot_artifact and tests/agent_loop/agent_loop_harness.inc::browser_act_approval_records_grant_deny_and_pending_args.
