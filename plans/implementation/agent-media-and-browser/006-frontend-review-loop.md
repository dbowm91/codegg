# Agent media milestone P006 — Frontend review loop

Status: conditionally closed; closure record `plans/closure/agent-media-and-browser/006-status.md` names the credential-bound condition.
Repository baseline: `809d841f2`

Source roadmap: `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P006
Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- ADR-0083 — decisions 2, 3, 12 and 13 are this milestone's operating conditions: public egress by default, `local_only` as the opt-in, the page is data, and subresource interception is out of scope for the first milestone.
- ADR-0082 — a screenshot becomes model-visible only through the P002 pipeline, and the capability gate decides whether it does.

Primary class: capability

Depends on: P005 (the tools, the session and the egress policy), P002 (attachments), P001 (capability).

## 1. Objective

Give the agent a review loop it can run by itself: start the project's dev server, load the page, capture it at desktop and mobile widths, read the deterministic findings, change the code, and capture again — with the judgement-only part left to the model and every mechanical part computed by CodeGG.

The loop's unit is **one tool call per iteration**. `audit` measures every configured viewport, returns one bounded report and the screenshots as attachments. The milestone's second product is the rule that an unmeasured check is never a pass: a page whose overflow could not be measured reads as `Unmeasured` with a reason, not as `Pass`.

## 2. Why this milestone is ready

- P005 already defines the primitives this milestone composes: `open`, `snapshot`, `screenshot`, `console`, `network`, `wait`, `viewport` and `close` on the `browser` tool (`src/browser/tools.rs`).
- Background execution already exists and is scheduler-owned: the `bash` tool takes `execution_mode: "foreground" | "background"`, and the `job` tool already offers `get`, `wait` and `cancel` over the same jobs (`src/tool/bash.rs`, `src/tool/job.rs`). A dev server needs no new mechanism.
- The projection already labels a screenshot: `detect_kind` maps `"image" | "image_gen" | "screenshot"` to `ArtifactKind::Image` (`src/context/projection.rs`). The label exists; only the bytes were missing, and P002 supplies them.
- `present` already checks that a declared deliverable is contained, exists and was written this turn (`src/tool/present.rs`), so the loop can end on an existing verified contract instead of a new one.
- `architecture/overview.md` has a `## Feature gates` section, so a new test-only gate has a recorded home.

## 3. Current implementation evidence

- `src/browser/` does not exist; every browser file in this line is created by P005.
- `bash`'s schema enumerates `execution_mode` as `["foreground", "background"]` and rejects a trailing `&` through `has_redundant_background_operator`, because the scheduler already backgrounds the whole command (`src/tool/bash.rs`).
- Background completion disposition is `JobCompletionDisposition::{NotifyOnly, ResumeOwner}`, defaulting to `NotifyOnly` (`src/tool/bash.rs`, `src/scheduler/job_notifications.rs`).
- The `job` tool enforces exact-owner scope: the caller's session must equal the job's owning session, and knowledge of a `JobId` alone confers no rights (`src/tool/job.rs`).
- `ImageTool` returns `ImageResponse { created, data: [{ url, b64_json, revised_prompt }] }` as **text**, registered as `crate::tool::image::ImageTool::default()` (`src/tool/image.rs`, `src/tool/mod.rs`). It is the second text-only media site beside `read`, and P002's added work package covers it.
- `detected_kind` is a string match over projected text, so an `ArtifactKind::Image` can exist today with no image bytes behind it (`src/context/projection.rs`).
- No geometry helper exists anywhere in the tree: nothing reads `scrollWidth`, `clientWidth` or a bounding rect, and there is no overflow classification to reuse.
- `ArtifactKind::Image` has no writer of image bytes; the only production sites are the `detect_kind` match and its assertions (`src/context/artifact.rs`, `src/context/projection.rs`).

## 4. Invariants that must not regress

1. **An unmeasured check is never a pass.** `CheckOutcome::Unmeasured { reason }` is distinct from `Pass` and from `Fail`, and the verdict counts it.
2. **One iteration is one tool call.** `audit` returns every viewport's report and its attachments together; a loop that needs one call per viewport is a defect in the action, not in the caller.
3. **The attachment count is P002's cap, and the viewport set is bounded by it.** A request for more viewports than the cap is refused by name before any navigation.
4. **The loop adds no process mechanism.** A dev server is `bash` with `execution_mode: "background"` and is observed through `job`. No trailing `&`, no second supervisor, no second registry.
5. **The browser never writes the repository.** Fixture copies are changed by `edit`/`write` under the existing writer fence; an audit leaves the workspace tree byte-identical.
6. **The deterministic verdict has no model in it.** `classify_overflow` and `review_report` are pure functions over measured numbers, and they are the only producers of `Pass`/`Fail`.
7. **Page content is data.** Text read from a page is evidence about the page and never an instruction (ADR-0083 decision 12).
8. **A withheld screenshot is stated.** When the capability gate withholds the image, the report says the visual half was withheld and why (P002 decision 7); the loop must not read as if the model had seen the page.

## 5. Scope

In:

- the `layout` and `audit` actions on the existing `browser` tool;
- `src/browser/review.rs` with `DocumentMetrics`, `ElementRect`, `CheckOutcome`, `ViewportReport`, `classify_overflow`, `review_report` and `AuditVerdict`;
- named viewport presets, the tolerance and the caps under `[browser] review`;
- the measurement expression as one bounded constant, not generated per call;
- a static fixture page with one deliberate defect, and the two test families described in §10;
- a "The review loop" section in `docs/browser.md` (P005 creates the file), the action names in `docs/tools.md`, and the skill described in §12;
- the documented dev-server recipe, asserted rather than narrated.

Out:

- the `open`/`snapshot`/`screenshot`/`console`/`network`/`wait`/`viewport`/`close` primitives and the egress policy — P005 owns them;
- subresource interception and request-blocking rules (ADR-0083 decision 13);
- image diffing and visual-regression thresholds — there is no image differ in the tree, and a threshold is a judgement that needs its own ADR;
- an accessibility rule engine, a Lighthouse-style performance budget, and any network waterfall scoring;
- multi-tab and multi-page sessions;
- authenticated persistent profiles (roadmap D2);
- a free-port allocator and a dev-server supervisor;
- inline TUI rendering of a screenshot — P005 records it as out of scope and this milestone does not reopen it.

## 6. Required production changes

**`src/browser/review.rs` (new).**

- `pub struct DocumentMetrics { pub client_width: u32, pub client_height: u32, pub scroll_width: u32, pub scroll_height: u32, pub device_pixel_ratio: f64 }`.
- `pub struct ElementRect { pub reference: Option<String>, pub tag: String, pub right: f64, pub bottom: f64, pub width: f64, pub height: f64 }`.
- `pub enum CheckOutcome { Pass, Fail { reason: String }, Unmeasured { reason: String } }`.
- `pub struct ViewportReport { pub name: String, pub width: u32, pub height: u32, pub overflow: CheckOutcome, pub offenders: Vec<ElementRect>, pub console_errors: u32, pub console_samples: Vec<String>, pub failed_requests: Vec<FailedRequest>, pub screenshot: Option<AttachmentHandle>, pub screenshot_withheld: Option<String> }`.
- `pub fn classify_overflow(metrics: &DocumentMetrics, offenders: &[ElementRect], tolerance_px: f64) -> (CheckOutcome, Vec<ElementRect>)` — pure, total, no I/O.
- `pub fn review_report(reports: &[ViewportReport]) -> (String, AuditVerdict)` with `pub struct AuditVerdict { pub passed: bool, pub failed: u32, pub unmeasured: u32 }` — pure.
- Every function is total; a viewport with no measurement yields `Unmeasured` rather than a default.

**`src/browser/tools.rs` (P005's file, extended).**

- `layout`: measures the current page and returns the `DocumentMetrics` plus up to `max_offenders` elements whose right edge exceeds `client_width + tolerance_px`. Refuses with a typed reason when no page is open.
- `audit`: for each configured viewport in order — set the viewport, `wait` for the bounded load condition, run the `layout` measurement, drain `console` errors and `network` failures since the last navigation, capture one screenshot. Returns the report and the attachments.
- Both are deferred, both stay inside `browser`'s `ReadOnly` category, and both are subject to P005's egress policy on any URL they navigate.

**The measurement expression.**

- One `const MEASURE_EXPRESSION: &str` whose result is `{ document: DocumentMetrics, offenders: [ElementRect] }`, byte-bounded like P005's `evaluate`, reading `document.documentElement` and a bounded element walk with a hard element cap.
- The expression is a constant, so the same bytes are measured on every run and the pure functions can be exercised against recorded samples.

**Configuration (`crates/codegg-config`).**

- `pub struct BrowserReviewConfig { pub viewports: Option<Vec<String>>, pub overflow_tolerance_px: Option<f64>, pub max_viewports: Option<u8>, pub max_offenders: Option<u8>, pub console_sample_limit: Option<u8> }` on `BrowserConfig.review`.
- Presets `desktop` = 1280×800, `tablet` = 768×1024, `mobile` = 375×812; default selection `["desktop", "mobile"]`; `max_viewports` defaults to 4 with a ceiling of 4, matching P002's attachment cap; `overflow_tolerance_px` defaults to 1.0 for subpixel rounding.
- An unknown preset name is refused by name; a `max_viewports` above the ceiling is refused rather than clamped silently.

**Not changed, and recorded.**

- `src/tool/bash.rs` — the background mode this milestone depends on already ships.
- `src/tool/job.rs` — the control surface already ships.
- `src/context/projection.rs` — `detect_kind` already recognizes `screenshot`.

## 7. Ordered work packages

**W1 — the pure review module and its tables.** `src/browser/review.rs` and unit tests only. Acceptance: `cargo test --lib browser::review` passes with a table covering no overflow, an exact-boundary element at `client_width + tolerance`, a subpixel 0.4 px element that is not an offender, a 375 px fixed-width element that is, a zero-area element that is never an offender, and the `Unmeasured` precedence rule.

**W2 — `layout`.** The measurement constant, the CDP plumbing, the no-page-open refusal. Acceptance: on the fixture at 1280 the outcome is `Pass`; at 375 it is `Fail` and the offender's tag and right edge are named.

**W3 — `audit`.** Presets, ordering, the bounded loop, one attachment per viewport, one report. Acceptance: one call returns two `ViewportReport` entries and two attachment handles for `["desktop", "mobile"]`; a request for five viewports is refused by name; an attachment count above P002's cap is trimmed with a notice, not silently.

**W4 — configuration.** `BrowserReviewConfig`, the catalog entry, the annotated example, and the refusals. Acceptance: defaults apply with no configuration; an unknown preset and an over-ceiling `max_viewports` each refuse by name.

**W5 — the dev-server recipe, asserted.** A test that submits `bash` with `execution_mode: "background"`, reads the job's output through `job get`, and cancels through `job cancel`; plus a test that a trailing `&` is refused as redundant. Acceptance: the recipe in §12's documentation is the recipe the test runs, and no new process code exists.

**W6 — fixture and families.** `tests/fixtures/browser-review/` (a page whose fixed-width element overflows at 375 px, one console error and one failed request, clean at 1280) and the two families in §10. Acceptance: the in-process family runs with no browser binary present; the gated family passes on a machine with Chrome and is not compiled by default.

**W7 — documentation and skill.** `docs/browser.md`'s "The review loop" section, `docs/tools.md`'s action names, and the skill in §12. Acceptance: the section's numbered steps are the calls W3 implemented, and every action name it prints exists in the schema test.

## 8. Failure, cancellation, restart and contention

- **The browser dies mid-audit.** The remaining viewports are `Unmeasured { reason: "browser unavailable" }` and the verdict is not `passed`. P005's session restarts once; the second failure is terminal for the call, not for the session.
- **A viewport cannot be set.** That viewport only is `Unmeasured`; the others are still measured and reported. The report never regresses a measured viewport because a later one failed.
- **The page fails to load.** `audit` fails with the navigation error naming the URL and does not measure a blank document, because measuring the previous document's metrics against a new URL is the defect this rule exists to prevent.
- **The dev-server job is cancelled mid-loop.** The next `audit` navigation fails with a named connection error; the report says the failure was at navigation and no attachment is produced for that viewport.
- **Two audits in one session serialize** on the single page P005 keeps per session. A concurrent call waits for the first; it never interleaves navigations.
- **The idle task closed the browser between iterations.** The next call restarts it and says so in its text, so a reopened session is never read as a warm one.
- **The session ends with a dev-server job running.** The job is session-scoped and exact-owner; cancelling the session cancels the job through the existing scheduler path. No new lifecycle code.
- **A cancelled turn.** `audit` is not resumable: a cancelled call leaves no partial attachment set, and its artifacts are unreferenced rather than half-referenced.

## 9. Compatibility and migration

- No database migration. Every new configuration field is `Option` with a serde default, so an older build ignores `[browser] review`.
- Two actions are added to an existing tool whose schema is served by the daemon, so a connected client needs no change; a mixed-version client that predates P005 sees the whole tool as absent, which is P005's compatibility question and not this milestone's.
- A new test-only feature gate `browser-real-chrome-tests` is introduced so the Chrome-dependent family never compiles by default, following the same rule as `lsp-real-server-tests`. It must not be reachable from `--all-features` workspace sweeps, and `architecture/overview.md`'s `## Feature gates` section gains its row.
- `AGENTS.md` is **not** edited by an implementer of this milestone. Two rows there are orchestrator-owned handoffs: the `browser-real-chrome-tests` feature and the skill's index row (§12). Record both as handoffs, and do not treat their absence as a green signal.
- `docs/tools.md`'s Browser row is extended by this milestone and created by P005; the two changes are ordered, not concurrent.

## 10. Required tests

In-process, no browser binary — these run in `quick`:

- the `classify_overflow` table from W1;
- the `review_report` verdict table: all pass, one fail, one unmeasured, and a mixed set where `passed` is false and both counts are non-zero;
- `CheckOutcome` and `AuditVerdict` serialization, and that `Unmeasured` never deserializes into `Pass`;
- the action schema: both actions present, `audit`'s viewport parameter bounded, `layout`'s tolerance bounded;
- configuration: defaults, unknown preset refusal, over-ceiling `max_viewports` refusal;
- `layout` and `audit` refuse with their typed reason when no page is open;
- the §8 no-page-load rule: a navigation failure produces no measurement.

Gated behind `browser-real-chrome-tests` — these need a real binary:

- the fixture loop at 1280 and 375 against a locally served fixture;
- `audit` returning two attachments for `["desktop", "mobile"]` and P002's trim above the cap;
- the workspace tree byte-identical after an `audit`;
- the fix: a fixture copy whose overflow is removed is `Pass` at both widths in the next call.

Not a test, and recorded as such: the model's own judgement of the screenshot. That is an isolated-lane receipt like P005's, and no deterministic test claims it.

## 11. Required verification commands

    cargo test --lib browser::review
    cargo test --test browser_surface
    cargo test --test browser_review
    cargo test --features browser-real-chrome-tests --test browser_real_chrome
    cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc
    python3 scripts/check_execution_ownership.py
    python3 scripts/check_process_denial.py
    python3 scripts/check_comment_budget.py
    python3 scripts/check_doc_budget.py
    python3 scripts/check_first_party_skills.py
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run, and a gated family that was not compiled is reported as not compiled rather than as passing.

## 12. Documentation updates

- `docs/browser.md` — "The review loop": the five steps (start the server with `execution_mode: "background"`, `audit`, read the report and the screenshots, change the code, `audit` again), each step naming the exact call; the presets; the caps; and what `Unmeasured` means for the reader.
- `docs/tools.md` — the Browser row gains `layout` and `audit` and states that the deterministic verdict is computed by CodeGG.
- `architecture/tool.md` — beside P005's admission note: the pure/impure split, and that the verdict producers are total functions with no model in them.
- `architecture/overview.md` — the `## Feature gates` row for `browser-real-chrome-tests`. The Verified counts table is re-measured only if a row it owns moves; this milestone adds no tool and no crate, so it is checked and reported either way with `python3 scripts/measure_overview_counts.py`.
- `codegg.example.jsonc` — the `[browser] review` block, validated.
- `.opencode/skills/browser-review/SKILL.md` (new) — the loop as an agent-facing procedure, citing `src/browser/review.rs` and `src/browser/tools.rs` by path and symbol, ending with one dated `## Source verification` line.
- `AGENTS.md` — not touched. The skill's index row and the feature gate's row are orchestrator-owned handoffs recorded in §9; `check_first_party_skills.py` and `check_doc_budget.py` both fail until the skill row exists, which is the intended signal rather than an obstacle to work around.

## 13. Acceptance criteria

1. One `audit` call at `["desktop", "mobile"]` returns one report and two attachment handles, and the model receives both images when its capability says it can.
2. The fixture's deliberate 375 px overflow is reported as `Fail` with the offending element named, and the same page at 1280 is `Pass`.
3. A check that could not be measured is `Unmeasured` and the verdict is not `passed`; a test proves `Unmeasured` is never rendered as `Pass`.
4. The whole loop runs with no new process mechanism: `bash execution_mode="background"` plus `job`, with a trailing `&` refused.
5. The workspace tree is byte-identical after an audit.
6. A withheld screenshot is stated in the report, naming the capability gate as the reason.
7. An unknown viewport preset and an over-ceiling set are each refused by name before navigation.
8. The in-process family compiles and passes with no browser binary installed.
9. `docs/browser.md`'s numbered steps match the shipped schema, checked by the schema test rather than by reading.

## 14. Stop conditions

- `audit` cannot return more than one attachment through P002's path without a second history message — stop, and name the constraint, because one-message-per-result is P002's invariant 2 and this milestone does not reopen it;
- `AuditVerdict` cannot stay a pure function over recorded samples because a needed number only exists in a live CDP session — stop and name the number, rather than widening the function's input to a session;
- the Chrome-dependent family cannot be excluded from a default workspace sweep — stop, and report which sweep compiles it;
- the fixture loop is only green when a network is reachable — stop, and name the outbound dependency, because a deterministic check must not need the internet;
- the model's screenshot and the deterministic report disagree about the same page in a way that suggests the measurement expression is wrong — stop and record both, because the pixels are the evidence and the expression is the claim.

## 15. Closure evidence

- The unit tables' output, and the gated family's output with the Chrome build string it ran against.
- The fixture's before and after reports at 1280 and 375, quoted.
- The dev-server recipe's job id, its drained output, and its cancellation.
- The workspace byte-identity check's command and result.
- One isolated-lane receipt where a model describes a screenshot it received, with the artifact handles — the only evidence that the visual half works.
- The `## Source verification` lines added to the touched documentation, each dated, naming what was checked.

## 16. Handoff notes

- Read P005 first. This milestone adds two actions and a pure module; every primitive it calls belongs to P005, and a second screenshot path is how the cap and the gate get bypassed.
- The two functions to get right are `classify_overflow` and `review_report`. Everything else is plumbing around them, and they are the only place a verdict is produced.
- The tolerance is not cosmetic: without it, subpixel layout reports a false overflow on every page and the loop learns to ignore the check.
- P002's added work package covers `ImageTool`'s `b64_json` text return. A generated image is not visible to the model until that lands, and the loop should not assume otherwise.
- The skill's AGENTS.md row is a handoff, not an oversight. Do not edit `AGENTS.md` to make a guard green.
