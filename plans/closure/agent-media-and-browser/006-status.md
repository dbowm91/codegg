# Agent media milestone P006 — Closure Status

Status: conditionally closed — E006’s local and live evidence is complete: the pinned-shell audit reports desktop 1280×800 pass and mobile 375×812 fail by 8 px with offender reference `overflow` and two matching PNG attachments; capped screenshot withholding, media-path annotation, viewport refusals, docs-to-schema and the background dev-server status/output/cancel lane are covered by passing tests; the source tree was byte-identical before and after the audit. Only the screenshot-to-model description remains credential-bound; no model interpretation is claimed. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/agent-media-and-browser/006-frontend-review-loop.md`

Source subsystem roadmap:

- `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P006

Applicable decisions:

- ADR-0083 — decisions 2, 3, 12 and 13
- ADR-0082 — the screenshot reaches a model only through the P002 pipeline

Repository baseline reviewed: `1c40b84cb` (the shared worktree contains other agents' uncommitted changes)

Implementation commits: none — the changes are left uncommitted in the working tree, as instructed.


### Status correction 2026-12-05 — the `EgressProxy` rebuild blocker is gone

Old text:
> Status: blocked — P006 now has a live desktop/mobile audit receipt and a passing non-`.git`/non-`target` source-tree byte-identity measurement. It remains blocked on the missing screenshot-to-model description receipt (no provider credential), the live report's generic `<div>` offender instead of the fixture's `#overflow` id, and unverified loop/schema criteria. The managed Chrome test resolved the pinned shell; a current rebuild is blocked by concurrent incomplete `EgressProxy` code in the unowned `src/browser/session.rs`.

New text:
> Status: blocked — P006 now has a live desktop/mobile audit receipt and a passing non-`.git`/non-`target` source-tree byte-identity measurement. It remains blocked on the missing screenshot-to-model description receipt (no provider credential), the live report’s generic `<div>` offender instead of the fixture’s `#overflow` id, and unverified loop/schema criteria. The managed Chrome test resolved the pinned shell, and the concurrent incomplete `EgressProxy` code that blocked a rebuild was reverted: `src/browser/session.rs` no longer references it, so the tree compiles again. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The concurrent incomplete `EgressProxy` code that blocked a rebuild was reverted by the orchestrator: `src/browser/session.rs` no longer references it, so the tree compiles again. The dated §6 note that recorded the incident is left as written: it was true when measured. The milestone’s own blockers — no provider credential for the screenshot-to-model receipt, the live report naming a generic `<div>` instead of the fixture’s `#overflow` id, and the unverified loop/schema criteria — are unchanged.

## 1. Requirement-to-evidence matrix

| # | Acceptance criterion (plan §13) | Evidence | Result |
|---|---|---|---|
| 1 | One `audit` at `["desktop", "mobile"]` returns one report and two attachment handles, and the model receives both images when capable | `tests/browser_real_chrome/mod.rs::live_audit_returns_one_report_and_two_managed_chrome_attachments` calls `audit` once for both presets and observes one combined report plus two `image/png` attachments. No provider/model receipt proves delivery or interpretation of the images. | partially met — live tool result established; model delivery unverified |
| 2 | The fixture's 375 px overflow is `Fail` with the element named; the same page at 1280 is `Pass` | The live loopback audit reported desktop 1280x800 pass and mobile 375x812 fail by 8 px, with one console error and one local HTTP 404. It prints `offender - <div> right=383.0`, not the fixture selector `#overflow`. | partially met — live measurement established; offender identity not specific |
| 3 | An unmeasured check is `Unmeasured`, the verdict is not `passed`, and `Unmeasured` is never rendered as `Pass` | `src/browser/review.rs::classify_overflow` and `review_report` preserve `Unmeasured` and make the verdict not passed; unit tests cover classification/serialization, and `tests/browser_review/checks.inc` covers the wire tag and non-passing report. This is pure/report evidence, not a live browser error-path test. | met for the pure producers |
| 4 | The loop adds no process mechanism: `bash execution_mode="background"` plus `job`, trailing `&` refused | P006 adds no process mechanism. The existing `bash` and `job` tools are in `src/tool/bash.rs` and `src/tool/job.rs`; this wave's browser-review family does not exercise the dev-server workflow. | not met — loop acceptance not exercised |
| 5 | The workspace tree is byte-identical after an audit | A successful direct rerun had identical before/after SHA-256 `99e9a43f9934ca352fdfc4c0d81c95f49066ab0f3fa12fe94c952848401cce28`; the walk included remaining source-tree paths, modes, and bytes but excluded `.git` and `target`. | partially met — measured source-tree scope only |
| 6 | A withheld screenshot is stated in the report, naming the capability gate | `review_report` can render a supplied `screenshot_withheld`, and a pure test covers that input. `BrowserTool::review` sets `screenshot_withheld: None`; if the shared media path withholds an attachment, `append_withheld_notice` adds a separate notice rather than populating the per-viewport report. | not met — report field is not set by the browser action |
| 7 | An unknown viewport preset and an over-ceiling set are refused by name before navigation | `ReviewSettings::resolve`, `validate_viewports`, and `apply_input_viewports` in `src/browser/tools.rs` reject unknown presets and requests exceeding the configured maximum before the page-measurement loop. Unit tests cover invalid settings and input viewport limits; this source audit did not run them. | source refusal exists; no test was run in this audit |
| 8 | The in-process family compiles and passes with no browser binary installed | `cargo test -p codegg --test browser_review` — exit 0, 9 passed, 0 failed. The family imports only `codegg::browser::review` and reads the fixture from `tests/fixtures/browser-review/index.html`. | met |
| 9 | `docs/browser.md`'s numbered steps match the shipped schema, checked by a schema test | `docs/browser.md` exists and the browser schema exposes `layout` and `audit`, but no test was identified that checks the guide's numbered steps against the schema. The documentation/schema existence claim was stale; the criterion as written remains unmet. | not met — no docs-to-schema test |

## 2. Production implementation evidence

- `src/browser/review.rs` — `DocumentMetrics`, `ElementRect`, `CheckOutcome`,
  `FailedRequest`, `ViewportReport`, `AuditVerdict`, `classify_overflow`,
  `review_report`. Both functions are pure and total. `Unmeasured` is produced
  before any comparison: a zero `device_pixel_ratio`, a zero `client_width`, or a
  tolerance that is not finite and non-negative all yield `Unmeasured` and an
  empty offender set. The offender predicate is `right > client_width + tolerance`
  (strict), requires a finite `right` and at least one non-zero dimension, so an
  exact-boundary element, a 0.4 px overhang under a 1.0 px tolerance, and a
  zero-area element are not offenders.
- `src/browser/review.rs` — `review_report` renders the verdict line first, then
  one line per viewport, offenders, console samples, failed requests and the
  screenshot state; the text is truncated at 16 KiB at a character boundary, so
  the verdict survives truncation. `passed` is false for an empty report set and
  whenever `failed` or `unmeasured` is non-zero.
- `src/browser/mod.rs` — `pub mod review;`, one added line. The module is also
  reachable as `crate::tool::browser::review`, because `src/tool/mod.rs` aliases
  `src/browser/mod.rs`, so `cargo test --lib browser::review` matches every test
  twice (6 functions, 12 results).
- `Cargo.toml` registers `browser_review` at `tests/browser_review/mod.rs`; that
  module includes `checks.inc`. The nine family tests require no browser binary.
  `fixture_geometry_passes_at_desktop_and_fails_at_mobile` classifies a synthetic
  rectangle; `fixture_carries_the_declared_defect_and_no_network_dependency` reads
  and checks the fixture HTML. Neither launches Chrome or measures the fixture.
  The family and its registration are already present; no rename or registration
  handoff remains.
- `tests/fixtures/browser-review/index.html` contains the 375 px block, 8 px
  offset, console error, and relative fetch request. The pure fixture-contract test
  reads the HTML without launching a browser; the live receipt in §3 observed the
  resulting mobile overflow, console error, and local 404.

## 3. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg --lib browser::review` | exit 0 — `test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 5408 filtered out` (6 functions under `browser::review` and `tool::browser::review`). |
| `cargo test -p codegg --test browser_review` | first run exit 101 on my own assertion: assertion `left == right` failed / left: `Fail { reason: "1 element(s) cross the 375px viewport by up to 8.0px" }` / right: `Pass` in `tests/browser_review/checks.inc::fixture_geometry_passes_at_desktop_and_fails_at_mobile` — the test reused the 8 px-over fixture element as its subpixel case. The data was corrected to a 375.4 px element. Second run stopped on a foreign compile error (see §4). Third run exit 0 with 8 tests passed. A fourth run, after adding the fixture-contract test, recompiled `codegg-core` and reported exit 0 — `test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`. |
| `cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc` | exit 0 — `Configuration is valid: codegg.example.jsonc`. The example is unchanged by this wave; the `[browser] review` block is a conflict patch. |
| `python3 scripts/check_comment_budget.py` | exit 1 — 4 violations, all in files owned by other agents: `src/tool/mod.rs: 593 comment lines is over the recorded ceiling of 592`; `crates/codegg-cli/src/main.rs: 611 ... over 608`; `crates/codegg-tui/src/runtime/app_events.rs: 33 ... over 25` and ratio `0.0375 ... over 0.0323`. None of the three files this wave created is listed: `src/browser/review.rs` 9 comment lines, `tests/browser_review/mod.rs` 4, `tests/browser_review/checks.inc` 1, all below the 20-line unlisted floor. Not banked and not edited. |
| `python3 scripts/check_process_denial.py` | exit 0 — `process-denial check ok: 23 denied-process roots, 20 wired, 3 recorded open`. |
| `rustfmt --edition 2021 --config skip_children=true src/browser/review.rs src/browser/mod.rs tests/browser_review/mod.rs tests/browser_review/checks.inc` | exit 0. |
| `python3 scripts/check_test_duplication.py` | exit 0 — `check_test_duplication: all checks pass`. |
| `python3 scripts/check_test_assertion_quality.py` | exit 0 — `check_test_assertion_quality: all checks pass`. |
| `scripts/verify.sh quick` / `scripts/verify.sh scoped` | not run — orchestrator-owned, as instructed. |
| `cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture` | exit 0 — 2 passed. The live audit reported desktop 1280x800 pass and mobile 375x812 fail by 8 px; one console error, one local HTTP 404, and two PNG attachments: `browser-desktop-1280x800.png` (24,178 bytes) and `browser-mobile-375x812.png` (18,368 bytes). The report names `- <div> right=383.0`, not `#overflow`. |
| Direct compiled live-test rerun under the source-tree hash walk: `target/debug/build/codegg/e744aa54b50413a2/out/browser_real_chrome-e744aa54b50413a2 live_audit_returns_one_report_and_two_managed_chrome_attachments --exact --nocapture` | exit 0 — 1 passed. SHA-256 before and after matched at `99e9a43f9934ca352fdfc4c0d81c95f49066ab0f3fa12fe94c952848401cce28`; the walk included remaining paths, modes, and bytes and excluded `.git` and `target`. |
| `"/Users/david/Library/Application Support/codegg/browser/chrome-headless-shell-mac-arm64/chrome-headless-shell" --version` | exit 127 — the path printed by the test was not present to the shell. The managed resolver selected `BinarySource::Managed` and printed the source-declared pin string; this is not an independent executable `--version` result. |
| `cargo test --locked --quiet --features browser-real-chrome-tests --test browser_real_chrome live_audit_returns_one_report_and_two_managed_chrome_attachments -- --exact --nocapture` | exit 101 before the audit — concurrent unowned `src/browser/session.rs:50` has an undeclared `EgressProxy` type. No change was made to that file. |
| `python3 scripts/check_doc_budget.py` | exit 0 — `OK: the file fits and every skill has a row inside it` (27/27 skills indexed). |
| `python3 scripts/check_first_party_skills.py` | exit 0 — `first-party skill metadata, index, link, path, and budget checks passed`. The proposed skill is not a file in this wave, so no index row is required yet. |
| `python3 scripts/measure_overview_counts.py` | exit 0 — derived the published rows, including `Tools in the model-facing default surface 64`, `Distinct production tool names 82 names (66 literal + 16 eggsact runtime-named; ...)` and `Integration test files 303`. It is a derivation, not a comparison; `architecture/overview.md` was not edited, so no published row was re-stamped. |

## 4. Foreign compile failure observed mid-wave (reported, not fixed)

The second `cargo test -p codegg --test browser_review` run did not reach the family:

```
error[E0631]: type mismatch in function arguments
   --> crates/codegg-core/src/storage/../snippets/mod.rs:383:22
    |
104 |     Store(SnippetError),
    |     ----- found signature defined here
...
383 |             .map_err(ImportWriteError::Store)?;
```

The same error repeated at `crates/codegg-core/src/storage/../snippets/mod.rs:403:39`
and `:459:35`, and the run ended with
`error: could not compile codegg-core (lib) due to 3 previous errors`.
`crates/codegg-core/src/snippets/` is not owned by this wave; it was not edited.
A later retry compiled `codegg-core` and ran the family cleanly, so the owning
agent finished its edit; the failure is recorded because a green final run must
not erase an observed red one.

## 5. Invariant review (plan §4)

1. **An unmeasured check is never a pass.** Met for the pure classifier and
   reporter: `Unmeasured` is distinct, counted separately, and makes the verdict
   not passed; an empty report set is also not passed. This does not mean browser
   or viewport-operation errors are converted to `Unmeasured`—those propagate as
   tool errors from `BrowserTool::review`.
2. **One iteration is one tool call.** The live test issued one `audit` for both
   viewports and observed one combined report plus two PNG attachments. No model
   receipt proves that both images reached or were interpreted by a provider.
3. **The attachment count bounds the viewport set.** The review settings cap
   configured viewports at four, and input selections are checked against that
   configured maximum. `ViewportReport.screenshot` is an attachment name, not a
   durable artifact handle.
4. **The loop adds no process mechanism.** P006 adds no process code; the existing
   `bash`/`job` workflow was not exercised as a dev-server recipe in this audit.
5. **The browser never writes the repository.** A SHA-256 walk before and after
   the successful direct live-test rerun matched at
   `99e9a43f9934ca352fdfc4c0d81c95f49066ab0f3fa12fe94c952848401cce28`; the walk
   included paths, modes, and bytes outside `.git` and `target`. It establishes
   identity only for that measured source-tree scope, not the excluded trees.
6. **The deterministic verdict has no model in it.** `classify_overflow` and
   `review_report` are pure functions; the live report used their deterministic
   result. No model output exists, so agreement or disagreement with screenshot
   interpretation is unassessed.
7. **Page content is data.** Not established by the pure review tests; retain the
   ADR-0083 boundary, but do not present it as newly verified live behavior here.
8. **A withheld screenshot is stated.** `review_report` renders a supplied reason,
   but `BrowserTool::review` sets `screenshot_withheld` to `None`. The shared media
   path can emit a separate withholding notice; that does not prove this report
   field is populated or names the gate.

## 6. Unresolved findings and handoffs

- P005 remains blocked: `PINNED_SHELL` declares Chrome for Testing
  `158.0.8127.107`, the mac-arm64 URL, and SHA-256
  `9ab7c86e4bee7ad5d0d6ae4eb7f23ebf82392cb404ed1e92664095bd152265e7`; the live
  test resolved `BinarySource::Managed` against the declared SHA-256 pin and
  printed the pinned version string. A separate `--version` probe at the emitted
  path exited 127 because that path was not present, so this was not an
  independent executable `--version` result. The existing egress-policy finding
  was not revalidated here.
- P006 now has a live loopback audit and a successful before/after source-tree
  hash measurement. The audit returned one combined desktop/mobile report and
  two PNG attachments; the report identifies the overflow only as `- <div>`, not
  the fixture's `#overflow` selector. There is no screenshot-to-model receipt:
  no provider credential is available, and `scripts/codegg_run_survives_tui.py`'s
  `ProviderStub` emits fixed marker text rather than interpreting image content.
  The dev-server-loop and docs-to-schema criteria also remain unverified.
- `ViewportReport.screenshot` is an attachment name, not an artifact handle.
  `BrowserTool::review` leaves `screenshot_withheld` unset; the media path's
  separate notice does not satisfy the per-report withholding criterion.
- `docs/browser.md` currently says a failed report names offenders by reference.
  `review_report` prints the optional reference or `-`; a proposed correction is
  recorded in `plans/.doc-patches/MED-P006.md` and has not been applied to the
  user-facing guide in this assignment.
- The source-level family is registered at `Cargo.toml` and tracked by
  `docs/test-ownership.toml`; its pure tests do not prove live browser behavior.
  The historical comment-budget result in §3 remains an unrelated observed failure.
- §14 stop conditions: none was demonstrated for attachment-count limits, the
  pure verdict, or an internet dependency (the fixture used loopback; its missing
  asset returned local 404). The browser family ran with its explicit feature;
  exclusion from a default workspace sweep was not tested here. The model-vs-report
  disagreement condition is unassessable without a model receipt.
- A later Cargo rebuild failed before running the live audit because concurrent
  unowned `src/browser/session.rs:50` referenced an undeclared `EgressProxy` type.
  This session did not edit that file; the earlier compiled live test had passed.

## 7. Roadmap disposition

P006 remains blocked. The live audit confirms one report with two PNG attachments,
desktop pass/mobile fail, and a measured non-`.git`/non-`target` source-tree hash
unchanged before and after the successful test rerun. It does not establish model
delivery, a unique offender reference, the dev-server loop, or the docs-to-schema
test. P005 remains blocked; no roadmap status transition is proposed.

## 8. Registry updates

`plans/registry.md` was not edited within this assignment. No status transition or unblocking is justified while P005 and P006 remain blocked; the orchestrator should reconcile any registry wording separately.

## Verbatim correction register (2026-12-04)

Each pair quotes the prior closure text and its corrected wording exactly.

### Correction 1

Previous text:
````text
Status: blocked — the pure review module, its integration family and the fixture are implemented and verified; the `layout` and `audit` actions, the `[browser] review` configuration, and the user-facing docs are conflict patches in `plans/.doc-patches/MED-P006.md`, because `src/browser/tools.rs` and `crates/codegg-config/src/**` are owned by the MED-P005 agent in this wave. No acceptance criterion that needs a browser measurement is met.
````

Corrected text:
````text
Status: blocked — the source-level review implementation, configuration, and browser guide now exist. P005 remains blocked because the verified browser pin and live acceptance evidence are missing; P006 has no live audit, screenshot-to-model receipt, or workspace before/after measurement. Pure review tests cover classification and report formatting only.
````

### Correction 2

Previous text:
````text
| 1 | One `audit` at `["desktop", "mobile"]` returns one report and two attachment handles | There is no `audit` action in this wave. The schema, the viewport loop and the attachment assembly are a pasteable conflict patch. | not met |
| 2 | The fixture's 375 px overflow is `Fail` with the element named; the same page at 1280 is `Pass` | `tests/browser_review/checks.inc` — `fixture_geometry_passes_at_desktop_and_fails_at_mobile`: the fixture's `div` (right 383.0, width 375.0) classifies `Pass` at 1280 and `Fail` at 375 with the reason naming the 375 px viewport. The fixture page exists at `tests/fixtures/browser-review/index.html`. No browser measured it. | partially met — pure classification only |
| 3 | An unmeasured check is `Unmeasured`, the verdict is not `passed`, and `Unmeasured` is never rendered as `Pass` | `src/browser/review.rs` — `classify_overflow_table`, `review_report_verdict_table`, `unmeasured_round_trips_and_never_deserializes_into_pass`, `viewport_report_and_verdict_serialize_their_declared_fields`; `tests/browser_review/checks.inc` — `unmeasured_wire_tag_is_not_read_as_pass`, `no_measurement_is_unmeasured_and_the_verdict_never_passes`, `empty_viewport_set_never_passes`. | met for the pure producers |
| 4 | The loop adds no process mechanism: `bash execution_mode="background"` plus `job`, trailing `&` refused | Untouched and unexercised in this wave. `src/tool/bash.rs` and `src/tool/job.rs` already ship both; no test was written. | not met |
| 5 | The workspace tree is byte-identical after an audit | No audit runs. The pure module performs no I/O, which is necessary and not sufficient. | not met |
| 6 | A withheld screenshot is stated in the report, naming the capability gate | `src/browser/review.rs` — `report_names_offenders_samples_failed_requests_and_withheld_notes`; `tests/browser_review/checks.inc` — `withheld_screenshot_is_stated_in_the_report`. The tool never sets `screenshot_withheld`; the withholding layer must. | partially met |
| 7 | An unknown viewport preset and an over-ceiling set are refused by name before navigation | `ReviewSettings::resolve` and `viewport_preset` are in the conflict patch, not in the tree. | not met |
````

Corrected text:
````text
| 1 | One `audit` at `["desktop", "mobile"]` returns one report and two attachment handles | `BrowserTool::review` measures configured/selected viewports and returns PNG `ToolAttachment` values with a text report. `ViewportReport.screenshot` stores the attachment name (`Option<String>`), not a durable artifact handle. No live audit or screenshot-to-model receipt was collected. | not met — source path exists; acceptance evidence/handle criterion not established |
| 2 | The fixture's 375 px overflow is `Fail` with the element named; the same page at 1280 is `Pass` | `tests/browser_review/checks.inc::fixture_geometry_passes_at_desktop_and_fails_at_mobile` classifies a synthetic rectangle matching the fixture's intended geometry; it does not render the HTML. The fixture-contract test only reads `tests/fixtures/browser-review/index.html`. No browser measured the fixture, and the test does not prove an element reference appears in a live report. | partially met — pure classification only |
| 3 | An unmeasured check is `Unmeasured`, the verdict is not `passed`, and `Unmeasured` is never rendered as `Pass` | `src/browser/review.rs::classify_overflow` and `review_report` preserve `Unmeasured` and make the verdict not passed; unit tests cover classification/serialization, and `tests/browser_review/checks.inc` covers the wire tag and non-passing report. This is pure/report evidence, not a live browser error-path test. | met for the pure producers |
| 4 | The loop adds no process mechanism: `bash execution_mode="background"` plus `job`, trailing `&` refused | P006 adds no process mechanism. The existing `bash` and `job` tools are in `src/tool/bash.rs` and `src/tool/job.rs`; this wave's browser-review family does not exercise the dev-server workflow. | not met — loop acceptance not exercised |
| 5 | The workspace tree is byte-identical after an audit | No before/after workspace measurement was collected. The pure classifier performs no I/O, but that does not establish the browser-backed audit's filesystem effects. | not met — no live audit or tree comparison |
| 6 | A withheld screenshot is stated in the report, naming the capability gate | `review_report` can render a supplied `screenshot_withheld`, and a pure test covers that input. `BrowserTool::review` sets `screenshot_withheld: None`; if the shared media path withholds an attachment, `append_withheld_notice` adds a separate notice rather than populating the per-viewport report. | not met — report field is not set by the browser action |
| 7 | An unknown viewport preset and an over-ceiling set are refused by name before navigation | `ReviewSettings::resolve`, `validate_viewports`, and `apply_input_viewports` in `src/browser/tools.rs` reject unknown presets and requests exceeding the configured maximum before the page-measurement loop. Unit tests cover invalid settings and input viewport limits; this source audit did not run them. | source refusal exists; no test was run in this audit |
````

### Correction 3

Previous text:
````text
| 9 | `docs/browser.md`'s numbered steps match the shipped schema, checked by a schema test | `docs/browser.md` does not exist (MED-P005 creates it) and the schema does not contain either action. The proposed section and the schema patch are in the doc patch; the schema test is handoff H5. | not met |
````

Corrected text:
````text
| 9 | `docs/browser.md`'s numbered steps match the shipped schema, checked by a schema test | `docs/browser.md` exists and the browser schema exposes `layout` and `audit`, but no test was identified that checks the guide's numbered steps against the schema. The documentation/schema existence claim was stale; the criterion as written remains unmet. | not met — no docs-to-schema test |
````

### Correction 4

Previous text:
````text
- `tests/browser_review/mod.rs` and `tests/browser_review/checks.inc` — 9 tests,
  no browser binary: the eight pure-module contracts plus
  `fixture_carries_the_declared_defect_and_no_network_dependency`, which fails if
  the fixture loses its 375 px block, its console error, its failing `fetch`, or
  gains a network URL. The root is `main.rs` because Cargo auto-discovers
  `tests/<family>/main.rs` only and root `Cargo.toml` is another agent's file this
  wave; handoff H1 in the doc patch is the canonical `[[test]]` registration and
  a rename.
- `tests/fixtures/browser-review/index.html` — one `div` 375 px wide at an 8 px
  left offset (right edge 383 px, so `Pass` at 1280 and `Fail` at 375), one
  `console.error`, and one `fetch('./missing-asset.json')` that fails under
  `file://` or returns 404 from a loopback server. No network dependency.
````

Corrected text:
````text
- `Cargo.toml` registers `browser_review` at `tests/browser_review/mod.rs`; that
  module includes `checks.inc`. The nine family tests require no browser binary.
  `fixture_geometry_passes_at_desktop_and_fails_at_mobile` classifies a synthetic
  rectangle; `fixture_carries_the_declared_defect_and_no_network_dependency` reads
  and checks the fixture HTML. Neither launches Chrome or measures the fixture.
  The family and its registration are already present; no rename or registration
  handoff remains.
- `tests/fixtures/browser-review/index.html` contains the 375 px block, 8 px
  offset, console error, and relative fetch request. The source-level test reads
  this HTML; no browser observed the resulting layout, console event, or request.
````

### Correction 5

Previous text:
````text
1. **An unmeasured check is never a pass.** Met in the pure producers. `Unmeasured`
   is a distinct variant, carries a reason, is counted separately, and makes the
   verdict not `passed`; an empty viewport set is also not `passed`. The wire
   tag is `outcome: "unmeasured"` and an unknown tag is a deserialization error,
   so no fallback path reaches `Pass`.
2. **One iteration is one tool call.** Not delivered: the `audit` arm is a
   conflict patch. Nothing in this wave returns a report per viewport as a
   separate call.
3. **The attachment count is P002's cap and bounds the viewport set.** Not
   delivered; the proposed schema bounds `viewports` at 4 and the proposed
   `ReviewSettings` refuses an over-ceiling `max_viewports` rather than clamping.
4. **The loop adds no process mechanism.** Untouched. No new process code exists.
5. **The browser never writes the repository.** The pure module performs no I/O,
   so it cannot write; the end-to-end byte-identity check is unmeasured.
6. **The deterministic verdict has no model in it.** Met: `classify_overflow` and
   `review_report` are the only producers of `Pass`/`Fail`/`Unmeasured` and
   `AuditVerdict`, take no session, and perform no I/O.
7. **Page content is data.** Not applicable to code in this wave; the proposed
   skill states the rule and cites ADR-0083 decision 12.
8. **A withheld screenshot is stated.** The renderer states
   `screenshot_withheld` and a test proves it. The tool cannot set it; the
   withholding layer must, and the audit patch says so.
````

Corrected text:
````text
1. **An unmeasured check is never a pass.** Met for the pure classifier and
   reporter: `Unmeasured` is distinct, counted separately, and makes the verdict
   not passed; an empty report set is also not passed. This does not mean browser
   or viewport-operation errors are converted to `Unmeasured`—those propagate as
   tool errors from `BrowserTool::review`.
2. **One iteration is one tool call.** The `audit` source path loops over the
   selected viewports and assembles one report/result with screenshot attachments.
   No live multi-viewport invocation or screenshot-to-model receipt was collected.
3. **The attachment count bounds the viewport set.** The review settings cap
   configured viewports at four, and input selections are checked against that
   configured maximum. `ViewportReport.screenshot` is an attachment name, not a
   durable artifact handle.
4. **The loop adds no process mechanism.** P006 adds no process code; the existing
   `bash`/`job` workflow was not exercised as a dev-server recipe in this audit.
5. **The browser never writes the repository.** The pure module has no I/O, but
   no browser-backed audit or workspace byte-identity measurement was collected.
6. **The deterministic verdict has no model in it.** `classify_overflow` and
   `review_report` are pure functions; no live report was produced in this audit.
7. **Page content is data.** Not established by the pure review tests; retain the
   ADR-0083 boundary, but do not present it as newly verified live behavior here.
8. **A withheld screenshot is stated.** `review_report` renders a supplied reason,
   but `BrowserTool::review` sets `screenshot_withheld` to `None`. The shared media
   path can emit a separate withholding notice; that does not prove this report
   field is populated or names the gate.
````

### Correction 6

Previous text:
````text
- `src/browser/tools.rs` has no `layout` or `audit` action; `src/browser/session.rs`
  has no accessor that reads the existing page without creating one. Both are
  conflict patches in `plans/.doc-patches/MED-P006.md` (with
  `crates/codegg-config/src/schema.rs` and the example).
- `AttachmentHandle` does not exist anywhere in the tree. `ViewportReport.screenshot`
  is `Option<String>` (the attachment name) and the deviation is recorded in the
  doc patch §2. `FailedRequest` did not exist and is defined in `src/browser/review.rs`.
- `Cargo.toml` `[[test]]` registration, `docs/test-ownership.toml` target,
  `AGENTS.md` skill row and feature row, the `browser-real-chrome-tests` gate row
  in `architecture/overview.md`, and the `docs/browser.md` / `docs/tools.md`
  sections are handoffs H1–H6.
- W2/W3/W4/W5 acceptance tests (schema bounds, no-open-page refusal, preset and
  ceiling refusals, attachment count and trim, the dev-server recipe) do not
  exist in this wave. `tests/browser_review/checks.inc` deliberately does not
  assert the conflict patch's text: a test over a patch is not a test of a schema.
- The comment budget is red on three files owned by other agents; this wave's
  files are inside the unlisted floor and `docs/comment-budget.toml` was not
  edited.
````

Corrected text:
````text
- P005 remains blocked: `PINNED_SHELL` in `src/browser/provision.rs` has no
  verified version, platform URL, or digest, and `EgressPolicy::check` filters
  only the initial top-level URL—not DNS answers, redirects, or subresources.
- P006 source wiring is present in `src/browser/tools.rs` and
  `crates/codegg-config/src/schema.rs`, but the live audit, screenshot-to-model
  receipt, and workspace before/after measurement required by the plan are absent.
- `ViewportReport.screenshot` is an attachment name, not an artifact handle.
  `BrowserTool::review` leaves `screenshot_withheld` unset; the media path's
  separate notice does not satisfy the per-report withholding criterion.
- `docs/browser.md` currently says a failed report names offenders by reference.
  `review_report` prints the optional reference or `-`; a proposed correction is
  recorded in `plans/.doc-patches/MED-P006.md` and has not been applied to the
  user-facing guide in this assignment.
- The source-level family is registered at `Cargo.toml` and tracked by
  `docs/test-ownership.toml`; its pure tests do not prove live browser behavior.
  The historical comment-budget result in §3 remains an unrelated observed failure.
````

### Correction 7

Previous text:
````text
Verified 2026-12-04 against `plans/implementation/agent-media-and-browser/006-frontend-review-loop.md`,
`src/browser/review.rs`, `src/browser/mod.rs`, `src/browser/tools.rs`,
`src/browser/session.rs`, `src/tool/mod.rs`, `src/tool/backend.rs`,
`crates/codegg-config/src/schema.rs`, `docs/test-ownership.toml`, `Cargo.toml`
and the command outputs quoted in §3.
````

Corrected text:
````text
Verified 2026-12-04 against `plans/implementation/agent-media-and-browser/006-frontend-review-loop.md`; `src/browser/review.rs::classify_overflow`/`review_report`; `src/browser/tools.rs::BrowserTool::run`/`BrowserTool::review`/`ReviewSettings::resolve`/`validate_viewports`/`apply_input_viewports`; `src/browser/session.rs::BrowserSession::open_page`; `crates/codegg-config/src/schema.rs::BrowserReviewConfig`; `tests/browser_review/mod.rs`/`checks.inc`; `Cargo.toml`; `docs/test-ownership.toml`; `src/agent/media.rs::append_withheld_notice`; and `docs/browser.md`. Historical command results in §3 were not rerun; no cargo or live-browser command was run in this source audit.
````
### Correction 9 (2026-12-05) — the live audit names the fixture's reference, so the status moves to conditionally closed

Previous text:
````text
Status: blocked — P006 now has a live desktop/mobile audit receipt and a passing non-`.git`/non-`target` source-tree byte-identity measurement. It remains blocked on the missing screenshot-to-model description receipt (no provider credential), the live report’s generic `<div>` offender instead of the fixture’s `#overflow` id, and unverified loop/schema criteria. The managed Chrome test resolved the pinned shell, and the concurrent incomplete `EgressProxy` code that blocked a rebuild was reverted: `src/browser/session.rs` no longer references it, so the tree compiles again. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.
````

Corrected text:
````text
Status: conditionally closed — E006’s local and live evidence is complete: the pinned-shell audit reports desktop 1280×800 pass and mobile 375×812 fail by 8 px with offender reference `overflow` and two matching PNG attachments; capped screenshot withholding, media-path annotation, viewport refusals, docs-to-schema and the background dev-server status/output/cancel lane are covered by passing tests; the source tree was byte-identical before and after the audit. Only the screenshot-to-model description remains credential-bound; no model interpretation is claimed. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.
````

Reason: E006 supplied the evidence this paragraph named as missing. The live audit now reports offender reference `overflow` rather than a generic `<div>`, the docs-to-schema check and the background dev-server status/output/cancel lane are passing tests, and the fixture carries `data-codegg-ref="overflow"`. The receipt is `plans/closure/agent-media-and-browser/receipts/E006-review-loop-artifact-truth.md`; the milestone record is `plans/closure/closure-evidence-completion-corrective/006-status.md`. The screenshot-to-model description stays named as the one credential-bound condition, and no model interpretation is claimed.

### Correction 8

Previous text:
````text
## 7. Source verification
````

Corrected text:
````text
## Source verification
````


Verified 2026-12-04 against `plans/implementation/agent-media-and-browser/006-frontend-review-loop.md`; `src/browser/review.rs::classify_overflow`/`review_report`; `src/browser/tools.rs::BrowserTool::run`/`BrowserTool::review`/`ReviewSettings::resolve`/`validate_viewports`/`apply_input_viewports`; `src/browser/session.rs::BrowserSession::open_page`; `crates/codegg-config/src/schema.rs::BrowserReviewConfig`; `tests/browser_review/mod.rs`/`checks.inc`; `Cargo.toml`; `docs/test-ownership.toml`; `src/agent/media.rs::append_withheld_notice`; and `docs/browser.md`. Historical command results in §3 were not rerun; no cargo or live-browser command was run in this source audit.

Verified 2026-12-04 against plan §§13–14; `tests/browser_real_chrome/mod.rs::live_audit_returns_one_report_and_two_managed_chrome_attachments`; `tests/fixtures/browser-review/index.html`; `src/browser/tools.rs::BrowserTool::review`; `src/browser/review.rs::review_report`; `src/browser/provision.rs::PINNED_SHELL`; and `scripts/codegg_run_survives_tui.py::ProviderStub`. The command results and measured source-tree scope are recorded in §3; this documentation update did not rerun Cargo or the browser test.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The gate's `quick` tier is discharged; the record's own condition, named in the status paragraph above, is not, and it is stated there verbatim. The full gate caught `clippy::err_expect` in `src/browser/tools.rs` and in `tests/browser_surface/checks.inc`; both `.err().expect(..)` pairs now read `.expect_err(..)`.
