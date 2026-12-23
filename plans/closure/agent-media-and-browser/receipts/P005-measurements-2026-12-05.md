# P005 browser measurement receipt

Collected: 2026-12-05
Scope: P005 §15 local measurements and compatibility answer. No provider credential was used; no screenshot-to-model description or model-driven iteration is claimed.

## Launch and idle close

Host state: macOS 26.6.2, Darwin 25.6.0, arm64; managed Chrome for Testing 158.0.8127.107 at /Users/davidbowman/Library/Application Support/codegg/browser/chrome-headless-shell-mac-arm64/chrome-headless-shell. The test starts its timer immediately before BrowserSession::page and stops after the first page and bounded diagnostics script are ready; it then opens a loopback fixture and asserts the page title/body. It prints the managed PID tree. There is no duration assertion. The three invocations were serial; the second waited on the shared Cargo build-directory lock. No other real-Chrome lane was started by this worker; external agent/browser concurrency was not independently monitored, so these are observations, not a bound.

Command (each invocation exited 0):

    CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser::tools::tests::live_browser_launch_to_first_page_measurement -- --exact --nocapture

| Run | elapsed_ms | PID tree |
|---|---:|---|
| 1 | 4325 | [21460, 21461, 21462, 21463] |
| 2 | 4241 | [22780, 22781, 22782, 22783] |
| 3 | 3937 | [22858, 22859, 22860, 22861] |

The separate idle-close observation used this command (exit 0):

    CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser::tools::tests::live_local_only_and_browser_lifecycle_acceptance -- --exact --nocapture

Observed idle close: elapsed_ms=901; PID tree [23965, 23966, 23967, 23968] -> gone. The test configured idle_timeout_secs=1 and measured from just before polling for session removal until the session disappeared.

## Fresh dependency-warning measurement

Command (exit 0; pipeline exit preserved with pipefail):

    CARGO_BUILD_JOBS=2 cargo check --workspace --all-targets --locked 2>&1 | grep -E '^warning' | tee /tmp/p005-warnings.txt

The capture contains 62 lines beginning with warning. Breakdown: 12 missing [lints] inheritance notices, 19 redundant package.homepage notices, one unused workspace dependency (codegg-sdk), four unused dependencies (arboard, dirs, regex, tracing), one test dead-code warning for TestSessionState fields profile_path/process_id/control_port, and 25 Cargo manifest summary lines. The summary lines are included in the 62-line count, not counted as separate underlying lint findings. No captured warning names chromiumoxide or its transitive closure.

Complete captured warning list:

    warning: unused workspace dependency `codegg-sdk`
    warning: workspace (manifest) generated 1 warning
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-protocol` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-sdk` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `egggit` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-sandbox-helper` (manifest) generated 2 warnings
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-sandbox` (manifest) generated 1 warning
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-cli` (manifest) generated 1 warning
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-host-protocol` (manifest) generated 2 warnings
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-document` (manifest) generated 1 warning
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-core` (manifest) generated 1 warning
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-client` (manifest) generated 1 warning
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-tui` (manifest) generated 1 warning
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `eggcontext` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-git` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `egglsp` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `eggsentry` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-config` (manifest) generated 2 warnings
    warning: missing `[lints]` to inherit `[workspace.lints]`
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-providers` (manifest) generated 2 warnings
    warning: `package.homepage` is redundant with `package.repository`
    warning: `codegg-node-protocol` (manifest) generated 1 warning
    warning: fields `profile_path`, `process_id`, and `control_port` are never read
    warning: `codegg` (lib test) generated 1 warning
    warning: unused dependency `arboard`
    warning: `codegg` (manifest) generated 1 warning
    warning: unused dependency `dirs`
    warning: `codegg-client` (manifest) generated 1 warning
    warning: unused dependency `regex`
    warning: `codegg-providers` (manifest) generated 1 warning
    warning: unused dependency `tracing`
    warning: `codegg-sdk` (manifest) generated 1 warning

## Older-build [browser] answer

Artifact: /Users/davidbowman/.cargo/bin/codegg.bak-20261130-175524; size 114769440 bytes; mtime 2026-11-27 05:38:03. The test config was /private/tmp/p005-config-browser-int.json with content {"model":"example/model","browser":5}; it contained no credential.

- /Users/davidbowman/.cargo/bin/codegg.bak-20261130-175524 browser --help — exit 2; stderr: error: unrecognized subcommand 'browser'.
- /Users/davidbowman/.cargo/bin/codegg.bak-20261130-175524 validate --config /private/tmp/p005-config-browser-int.json — exit 0; stdout: Configuration is valid: /private/tmp/p005-config-browser-int.json.
- codegg validate --config /private/tmp/p005-config-browser-int.json — exit 1; stderr: Error: Config(Parse("/private/tmp/p005-config-browser-int.json: invalid type: integer `5`, expected struct BrowserConfig")).

Structural explanation verified in crates/codegg-config/src/schema.rs::Config: the config uses serde(default) without deny_unknown_fields, and browser is an additive Option<BrowserConfig>. The older shape ignores the unknown wrong-typed key; the current shape parses it as BrowserConfig and rejects the integer.

## Related focused verification

- Screenshot case: CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser::tools::tests::live_browser_tool_navigates_and_stores_a_screenshot_artifact -- --exact --nocapture — exit 0, 1 passed; attachment bytes 79,208, SHA-256 5f1c79396d0a770d22f47a9265428ee5de898f8f0093878ed72db24a37695490, handle ctx://tool/med-p005-live-browser-receipt/0/live_browser_screenshot_media_0, workspace hash equal before/after.
- Approval harness: CARGO_BUILD_JOBS=2 cargo test -p codegg --features browser-real-chrome-tests --test agent_loop --locked -- agent_loop_harness::browser_act_approval_records_grant_deny_and_pending_args --exact --nocapture — exit 0, 1 passed.
- Required real-Chrome integration family: CARGO_BUILD_JOBS=2 cargo test -p codegg --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture — exit 0, 2 passed.
- Required browser library family: CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked --features browser-real-chrome-tests browser:: — exit 0, 33 passed.
- python3 scripts/check_test_assertion_quality.py — exit 0; python3 scripts/check_test_duplication.py — exit 0.
- rustfmt --edition 2021 src/browser/tools.rs — exit 0.
- CARGO_BUILD_JOBS=2 scripts/verify.sh quick was not run, as explicitly prohibited for this in-flight shared worktree.

Source symbols rechecked: src/browser/tools.rs::live_browser_launch_to_first_page_measurement, src/browser/tools.rs::live_local_only_and_browser_lifecycle_acceptance, src/browser/tools.rs::live_browser_tool_navigates_and_stores_a_screenshot_artifact, src/browser/session.rs::BrowserSession::page, and crates/codegg-config/src/schema.rs::Config.
