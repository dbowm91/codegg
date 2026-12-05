# Closure Evidence Completion E006 — Review Loop Artifact Truth

Status: implemented — closed; closure record `plans/closure/closure-evidence-completion-corrective/006-status.md`.
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`, clean tree)

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Source closure: `plans/closure/agent-media-and-browser/006-status.md`
Source plan: `plans/implementation/agent-media-and-browser/006-frontend-review-loop.md`
Applicable ADRs: ADR-0082 (media is a capability-gated tool outcome), ADR-0083 (browser authority)
Primary class: capability correctness and evidence

## 1. Objective

Make the review report name the offending element and state whether its screenshot was withheld, then finish the loop's local criteria. Leave the screenshot-to-model description as the one credential-bound row.

## 2. Why this milestone is ready

- The pure review module, its configuration, its fixture and its integration family are in place.
- The live loopback audit already runs: desktop 1280x800 passes and mobile 375x812 fails by 8 px, with two PNG attachments.
- The three defects are local and narrow: the fixture has no reference for the offender, the report's `screenshot` is an attachment name presented as a handle, and `screenshot_withheld` is never populated.
- The dev-server recipe, the viewport refusals and the docs-to-schema check are tests over existing behaviour.
- Only the model's description of a screenshot needs a provider credential; nothing else does.

## 3. Current implementation evidence

- `tests/fixtures/browser-review/index.html` styles `#overflow` but the element carries no `data-codegg-ref`.
- `src/browser/tools.rs::MEASURE_EXPRESSION` reads `element.getAttribute('data-codegg-ref')` into `reference` and otherwise leaves it null; the report renders the optional reference or `-`.
- The live audit's offender row is `- <div> right=383.0`; the fixture's selector is `#overflow`.
- `src/browser/review.rs::ViewportReport` has `screenshot: Option<String>` and `screenshot_withheld: Option<String>`; its report prints “screenshot: {handle}” and a withheld note when both are present.
- `src/browser/tools.rs::BrowserTool::review` sets `screenshot: Some(handle)` where `handle` is the attachment name `browser-{name}-{width}x{height}.png`, and sets `screenshot_withheld: None` unconditionally.
- When `attachments.len() >= MAX_REVIEW_ATTACHMENTS`, the function sets a text notice but pushes no `ViewportReport` for that viewport; the notice says the viewport is “reported without a screenshot handle”, which is false.
- `docs/browser.md` says the egress policy “checks only the initial URL”; the implementation checks top-level navigation and tool-opened URLs, and ADR-0083 decision 13 excludes subresource, DNS and redirect interception.
- The dev-server loop, the unknown/over-ceiling viewport refusals and the docs-to-schema check are named in P006's plan but not evidenced in its record.

## 4. Invariants that must not regress

- Every verdict is produced by the pure module; the tool does not invent a pass.
- `unmeasured` is not a pass.
- An offender is named by the most specific identity available: the reference if present, else the tag; a reference that is absent prints as `-` rather than a fabricated selector.
- A withheld screenshot is stated in the report and the attachment list; a notice elsewhere does not substitute.
- The review never writes the workspace; the screenshots are attachments.
- The egress boundary stays the plan's scoped top-level boundary.

## 5. Scope

In scope:

- offender identity in the fixture and the measurement;
- the `screenshot_attachment` rename and its consumers;
- `screenshot_withheld` and the capped-viewport report;
- the dev-server recipe, viewport refusals and docs-to-schema tests;
- one live audit receipt.

Out of scope:

- the screenshot-to-model description (owner credential);
- the egress policy's scope (E005 owns the live refusals);
- a new review action, preset or config key beyond the existing schema;
- subresource or redirect interception.

## 6. Required changes

### A — Offender identity

- Add `data-codegg-ref="overflow"` to the fixture's overflowing element. The reference is the chosen identity; a selector fallback — reading the element's `id` and emitting `#id` when no reference exists — is recorded as not chosen, so `MEASURE_EXPRESSION` keeps reading the reference alone and the tag stays the fallback for an element that has none.
- Add a pure test: the report for the fixture contains `overflow` and not only `<div>`.
- Re-run the live audit and record the offender line.

### B — The screenshot field

- Decision D2 is answered by the owner on 2026-12-05: the field is the attachment name. Rename `ViewportReport.screenshot` to `screenshot_attachment`, keep the handle on the attachment, and update `review_report`, the criterion and `docs/browser.md` so the word “handle” is not used for a name.
- A reader must be able to tell that the value names an attachment rather than resolving bytes. The old name-plus-“handle” prose was the defect, and the rename is what removes it.
- Persisting the artifact first and carrying its handle is recorded as **not chosen**. It stays available if a later milestone needs a restart-stable handle, and it needs no decision now.

### C — Withholding and the cap

- When an attachment is dropped at the cap, push a `ViewportReport` for that viewport with `screenshot: None` and `screenshot_withheld: Some(reason)`, so the notice is true.
- Set `screenshot_withheld` for the media path's withholding outcome as well; if the media path withholds after review, the report must carry the reason.
- Test: five viewports with a cap of four produces five reports, four attachments, one withheld report; the text says which viewport was withheld and why.

### D — Loop and schema tests

- Dev-server recipe: a test or a recorded lane that starts the project's server with `bash execution_mode="background"`, reads it with `job get`, stops it with `job cancel`, and asserts a trailing `&` is refused as a redundant background operator.
- Viewport refusals: an unknown preset and a request above `max_viewports` both refuse by name; the existing schema bounds are asserted.
- Docs-to-schema: a test that reads the example/config keys named in `docs/browser.md` and asserts they exist in `BrowserReviewConfig`; a missing key fails.

### E — Live audit

- Re-run the desktop/mobile audit through the pinned shell. The report must name `overflow` and both viewports; the two PNGs attach; the source-tree before/after hash is recorded.
- Assert the report's withholding field is consistent with the attachment list.

### F — Credential-bound description

- Record the one remaining condition: the model's description of a screenshot, with the artifact handle, the byte size and the model's text. No claim is made until an owner credential is available.
- P006's status becomes `conditionally closed` on that row when A–E land, not `blocked`.

## 7. Ordered work packages

### A — Fixture and measurement

Acceptance: the live and pure reports name `overflow`; the tag remains as a fallback for an element with no reference.

### B — D2

Acceptance: D2 is recorded as the attachment name; `screenshot_attachment`, its consumers, the criterion and the user guide use one word for one thing.

### C — Withholding

Acceptance: the capped case has a report per viewport; the withheld reason is in the report; the notice is true.

### D — Loop and schema

Acceptance: the dev-server recipe, the two refusals and the docs-to-schema test pass.

### E — Live audit

Acceptance: the receipt names the reference, the two verdicts, the two attachments and the source hash.

### F — Record

Acceptance: the six rows above are evidenced; the model description is the only open row.

## 8. Failure, cancellation, restart, contention semantics

- A failed audit returns a tool error, not a `fail` verdict; the report is not fabricated.
- A withheld screenshot still yields the report and the verdict; withholding does not change the verdict.
- The dev server is a session-owned job; the recipe stops it on every path, including a failed audit.
- The source-tree hash excludes `.git` and `target` and states the scope; a broader exclusion must be recorded.

## 9. Compatibility and migration

No wire or storage change. Renaming `ViewportReport.screenshot` is internal to the review module and its report; if a consumer outside the module reads it, update that consumer in the same change. No config key is added.

## 10. Required tests

- `cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome`
- the pure family: `cargo test -p codegg --test browser_review`
- the dev-server and viewport-refusal tests
- the docs-to-schema test
- `python3 scripts/check_test_assertion_quality.py` and `check_test_duplication.py`

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test --locked --features browser-real-chrome-tests --test browser_real_chrome -- --nocapture
CARGO_BUILD_JOBS=2 cargo test -p codegg --test browser_review
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib browser::review
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
```

## 12. Documentation updates

- `docs/browser.md`: the offender reference, the `screenshot_attachment` wording, the withholding sentence, and the egress boundary sentence (one edit, shared with E001/E005).
- `architecture/tui.md` or the browser architecture note: the report contract.
- P006's closure record: the dated correction, the gate table and the one credential row.
- The registry: P006 becomes conditionally closed on the model description.

## 13. Acceptance criteria

1. The live audit names the fixture's `overflow` reference, not only `<div>`.
2. D2 is recorded as the attachment name; the field is `screenshot_attachment`, the handle stays on the attachment, and the user guide uses the same word.
3. A capped viewport gets a report with `screenshot: None` and a withheld reason; the notice is true.
4. The dev-server recipe, the unknown/over-ceiling refusals and the docs-to-schema test pass.
5. The live receipt shows desktop pass, mobile fail by 8 px, the two attachments and the source hash.
6. The screenshot-to-model description is named as the only credential-bound condition.
7. P006 is conditionally closed when 1–6 pass.

## 14. Stop conditions

Stop and report rather than improvise if:

- the pinned shell is unavailable and the live audit cannot run;
- adding a reference to the fixture changes what the audit measures (it must not; the reference is metadata);
- the docs-to-schema test would need a doc parser the repo does not have;
- a criterion requires the model description to declare the loop verified.

## 15. Closure evidence required

- The offender line before and after.
- D2's recorded decision, the `screenshot_attachment` rename and the field's consumers.
- The capped-viewport report and the withheld text.
- The dev-server, refusal and schema test commands and exit codes.
- The live audit receipt and the source hash.
- The old and new P006 status paragraphs, quoted.

## 16. Handoff notes

The review loop's deterministic half is already strong. Do not weaken the “unmeasured is not a pass” rule to make a frame green. The only row that legitimately waits for the owner is the model's description; the rest are local.
