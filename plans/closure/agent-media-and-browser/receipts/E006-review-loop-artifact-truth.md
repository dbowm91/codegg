# E006 — Review Loop Artifact Truth receipt

Collected: 2026-12-05
Scope: E006 local and live acceptance evidence. No provider credential was used; no screenshot-to-model description or image interpretation is claimed. No architecture, status, or registry file was changed.

## Live pinned-shell audit

Command: `CARGO_BUILD_JOBS=2 cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture` — exit 0; 2 passed.

The test resolved the managed Chrome for Testing shell as BinarySource::Managed and printed Chrome for Testing 158.0.8127.107 at `/Users/davidbowman/Library/Application Support/codegg/browser/chrome-headless-shell-mac-arm64/chrome-headless-shell`. This is the configured managed pin reported by the test; no separate executable `--version` probe is claimed. One audit invocation covered desktop and mobile on the loopback fixture and returned one report with two PNG attachments.

Verbatim live audit report:

```text
Browser review: not passed (1 failed, 0 unmeasured)
- desktop 1280x800: pass
  console errors: 1
  console sample: browser-review fixture console error
  failed request: ./missing-asset.json (HTTP 404)
  screenshot attachment: browser-desktop-1280x800.png
- mobile 375x812: fail — 1 element(s) cross the 375px viewport by up to 8.0px
  offender overflow <div> right=383.0 width=375.0 bottom=219.9 height=100.0
  console errors: 1
  console sample: browser-review fixture console error
  failed request: ./missing-asset.json (HTTP 404)
  screenshot attachment: browser-mobile-375x812.png
```

Attachments: `browser-desktop-1280x800.png` — 24,178 bytes; `browser-mobile-375x812.png` — 18,368 bytes. The fixture identifies the element through `data-codegg-ref="overflow"`; the live report names it as `overflow <div>`, not as a CSS `#overflow` id. The only page served was the local fixture.

The report and attachments prove the tool result, not that a provider received or interpreted the images. Criterion 1's model-visible interpretation remains credential-bound and unverified.

## Capped-viewport output

The in-process test `attachment_cap_keeps_one_withheld_report_for_each_viewport` generated the following report (a temporary test print was removed immediately after capture; the final source tree was hash-measured after restoration):

```text
Browser review: passed (0 failed, 0 unmeasured)
- desktop 400x800: pass
  console errors: 0
  screenshot attachment: browser-desktop-400x800.png
- tablet 401x800: pass
  console errors: 0
  screenshot attachment: browser-tablet-401x800.png
- mobile 402x800: pass
  console errors: 0
  screenshot attachment: browser-mobile-402x800.png
- portrait 403x800: pass
  console errors: 0
  screenshot attachment: browser-portrait-403x800.png
- extra 404x800: pass
  console errors: 0
  screenshot withheld: the screenshot attachment cap of 4 was reached
```

Separate viewport notice: `viewport extra: screenshot withheld because the screenshot attachment cap of 4 was reached`. The test asserts five reports, exactly four attachments, no screenshot attachment on the fifth report, its per-report reason, and the separate notice. The post-review media path is separately covered by `agent::media::tests::withheld_browser_image_reason_is_added_to_its_report_row`, which verifies that a capability-withheld image annotates its screenshot row and adds a media-withheld notice.

## Acceptance evidence

| Criterion | Evidence and result |
|---|---|
| 1. One audit returns one report and two attachments; model receives images when capable | Live test proves one desktop/mobile audit result and two named PNG attachments. Provider delivery/interpretation is not established; this portion remains open. |
| 2. Desktop passes; mobile overflow fails with named offender | Live report above: desktop 1280x800 pass; mobile 375x812 fail by 8.0 px and names reference `overflow`. |
| 3. Unmeasured is never a pass | Pure classifier/reporter tests and the 12-test in-process browser-review family pass; unmeasured remains a distinct outcome and makes the verdict non-passing. |
| 4. Existing background job loop; trailing ampersand refused | Scheduler test starts the loopback Python server through background Bash, observes status=running, cancels, reads terminal output=status cancelled, and confirms listener_closed=true. The focused trailing-ampersand refusal test passes. The schema/doc test checks background mode and supported job actions status/output/cancel (not get). |
| 5. Workspace byte identity after audit | Before and after the live test: 10,221 regular-file/symlink entries; SHA-256 `f1789859d516b2f9f4f2fff0b9756f6bfe72b35a3d9a2dd7152dd867826454a3` both times. The walk hashes relative paths, modes, kinds and file bytes/symlink targets; excludes `.git`, `target`, and this receipt; skips non-regular entries. This is evidence for that measured scope only. |
| 6. Screenshot withholding is explained | The cap test asserts and prints the per-viewport cap reason and separate notice above. The media test verifies the shared capability-withholding annotation. |
| 7. Unknown/over-ceiling viewport requests refuse before navigation | `audit_input_viewports_are_checked_against_the_configured_limit` and `invalid_audit_viewports_refuse_before_creating_a_session` pass; unknown `watch` and a five-viewport request are refused. |
| 8. In-process family needs no browser binary | `browser_review`: 12 passed; the family is pure/in-process and does not resolve Chrome. |
| 9. Guide/schema alignment | Passing schema tests check documented review config keys against `BrowserReviewConfig`, and the documented server recipe against Bash/job schemas and supported action names. |

## Validation run

All commands below passed (exit 0):

- `CARGO_BUILD_JOBS=2 cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture` — 2 passed.
- `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --test browser_review` — 12 passed.
- `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --lib browser::` — 30 passed.
- `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --lib attachment_cap_keeps_one_withheld_report_for_each_viewport -- --nocapture` — 1 passed; generated report captured above using temporary print instrumentation, then restored.
- `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --lib withheld_browser_image_reason_is_added_to_its_report_row` — 1 passed.
- `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --lib background_server_command_refuses_a_redundant_trailing_ampersand` — 1 passed.
- `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --test scheduler_jobs -- browser_review_server_recipe_runs_as_background_job --nocapture` — 1 passed; reachable=true, status=running, cancel=cancelled, output=cancelled, listener_closed=true.
- `python3 scripts/check_test_assertion_quality.py`, `python3 scripts/check_test_duplication.py`, `python3 scripts/rust_test_scan.py --validate`, and `git diff --check` — all passed. Rust test scan residual was 0 for tests/src/crates.

`scripts/verify.sh` was not run. Cargo emitted workspace-manifest and linker warnings during focused tests; they did not fail these commands.

## Owner handoffs — not changed here

- Architecture contract: `architecture/tool.md`, subsection “Browser review actions”, still names `ViewportReport.screenshot` and says per-viewport withholding is unset. Update it to `ViewportReport.screenshot_attachment` (attachment name, not durable handle), document per-viewport `screenshot_withheld` for the local attachment cap, and distinguish that from the shared media path's post-review capability-withholding annotation in `src/agent/media.rs::append_withheld_notice`. Do not imply model receipt or interpretation.
- P006 closure/status: replace the current stale blockers about generic element naming and unverified loop/schema criteria with current evidence. Proposed top status: “Status: conditionally closed — E006’s local and live evidence is complete: the pinned-shell audit reports desktop 1280×800 pass and mobile 375×812 fail by 8 px with offender reference `overflow` and two matching PNG attachments; capped screenshot withholding, media-path annotation, viewport refusals, docs-to-schema, and the background dev-server status/output/cancel lane are covered by passing tests; the source tree was byte-identical before and after the audit. Only the screenshot-to-model description remains credential-bound; no model interpretation is claimed.”
- Registry: reconcile the P006 row at `plans/registry.md` and the aggregate agent-media row: P006's local/live acceptance evidence is now complete apart from the credential-bound screenshot-to-model description; P005 remains blocked, so do not mark the whole six-milestone roadmap closed.

## Source verification

Verified 2026-12-05 against `tests/browser_real_chrome/mod.rs::live_audit_returns_one_report_and_two_managed_chrome_attachments`; `tests/browser_review/checks.inc::browser_review_documented_keys_match_the_config_schema` and `browser_review_server_recipe_matches_bash_and_job_schemas`; `src/browser/tools.rs::record_viewport_report`, `ReviewSettings::apply_input_viewports`, and the viewport refusal tests; `src/browser/review.rs::review_report`; `src/agent/media.rs::append_withheld_notice` and `withheld_browser_image_reason_is_added_to_its_report_row`; `tests/scheduler_jobs/bash_background_m002_routes.inc::browser_review_server_recipe_runs_as_background_job`; `src/tool/bash.rs::background_server_command_refuses_a_redundant_trailing_ampersand`; `architecture/tool.md`’s browser-review subsection; and the commands/transcripts recorded above.
