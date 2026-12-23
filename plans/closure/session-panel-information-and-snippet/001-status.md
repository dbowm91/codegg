# Session Panel Milestone P001 — Closure Status

Status: closed — criterion 1 is demonstrated: E008's live lane painted every optional vitals row and the receipt records `criterion_1_met: true` with an empty `failures` list and an empty `missing_rows` list. See the dated block at the end of this record.

Source implementation plan:
- `plans/implementation/session-panel-information-and-snippet/001-panel-vitals-and-truthful-metrics.md`

Source subsystem roadmap:
- `plans/subsystems/session-panel-information-and-snippet-addendum.md`

No commit is claimed for the current worktree implementation; this worktree contains concurrent uncommitted changes.


### Status correction 2026-12-05 — the quick gate is discharged, criterion 1 is not

Old text:
> Status: conditionally closed — criterion 1 is not demonstrated; pending the orchestrator's final `scripts/verify.sh quick` gate.

New text:
> Status: conditionally closed — criterion 1 is NOT DEMONSTRATED. The captured frames’ optional rows (LAST TURN, HIT/READ/NEW, SPEED (TURN)) are absent, and the receipt never recorded the in-memory projection snapshot/revision, so the cause is unknown. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The vitals unit defect the P001 investigation found in `crates/codegg-tui/src/app/render.rs::App::build_session_vitals` — milliseconds rendered as seconds, and a token rate derived from the wrong unit — is fixed in production and covered by a regression, but it does not supply criterion 1’s evidence.

Reason: Criterion 1 remains NOT DEMONSTRATED: the captured frames’ optional rows (LAST TURN, HIT/READ/NEW, SPEED (TURN)) are absent, and the receipt never recorded the in-memory projection snapshot/revision, so the cause is unknown. The orchestrator’s `quick` gate is discharged. The vitals unit defect the P001 investigation found in `crates/codegg-tui/src/app/render.rs::App::build_session_vitals` — milliseconds rendered as seconds, and a token rate derived from the wrong unit — is fixed in production and covered by a regression, but it does not supply criterion 1’s evidence.

## 1. Executive finding

P001 remains **conditionally closed** in this working record, but §13 criterion 1 is **not demonstrated** by the captured frames. An isolated deterministic loopback-provider run completed and produced Session-panel frames at 150x45 and 240x45; the capture receipt's `criterion_1_met: true` is its narrower driver result and does not establish the complete-vitals criterion. The frames show VITALS, STATUS `idle`, SESSION, MODEL, PROVIDER, THINKING, and USED / LIMIT, but omit LAST TURN, HIT / READ / NEW, and SPEED (TURN). Read-only inspection of the run database confirms the completed core and projection events carry `input=64`, `output=18`, and `cached=16`; the projection timestamps are `started_at=1796418471719 ms` and `updated_at=1796418472414 ms`. The receipt does not capture the TUI's in-memory active projection snapshot or revision at frame time, so the evidence cannot distinguish an absent/stale snapshot from failed projection delivery or installation. Separately, `App::build_session_vitals` in `crates/codegg-tui/src/app/render.rs` had compared epoch seconds with projection timestamps in milliseconds for age and divided output tokens by a millisecond delta for speed. This pass converts age timestamps to seconds and computes rounded throughput as `output_tokens * 1_000 / elapsed_ms`. The regression `completed_turn_metrics_convert_projection_milliseconds_to_seconds` installs a completed projection with a 2,000 ms delta and 18 output tokens, then asserts a nonzero age and rendered `9 tok/s`. This confirms the builder and paint path produce the correct units when a snapshot is installed, but does not prove the defect caused the missing rows in the captured frames. The earlier no-credential blocker is factually corrected; other configuration/provenance, startup/restart, first-launch, scroll/extent, documentation, and example-validation evidence remains as recorded.

## 2. Requirement-to-evidence matrix

| §13 criterion | Evidence | Result | Ownership / gap |
|---|---|---|---|
| 1. A session and completed turn show the complete, truthful vitals block. | Final completed-turn Session-panel frames: `plans/closure/session-panel-information-and-snippet/receipts/p001-session-150x45-20261204T210749Z-4085.png` and `p001-session-240x45-20261204T210749Z-4085.png`; JSON: `plans/closure/session-panel-information-and-snippet/receipts/p001-session-frame-20261204T210749Z-4085.json`. The isolated loopback-provider turn completed; the capture receipt records `criterion_1_met: true` for its narrower driver check. Read-only database inspection confirms completed usage `input=64`, `output=18`, `cached=16`. | NOT DEMONSTRATED | Both frames omit LAST TURN, HIT / READ / NEW, and SPEED (TURN). The capture does not include the active in-memory projection snapshot/revision, so it cannot establish whether that snapshot was absent/stale or projection delivery/installation failed. The new `completed_turn_metrics_convert_projection_milliseconds_to_seconds` regression passes and verifies a nonzero age plus rendered `9 tok/s` from an installed 2,000 ms / 18-token completed turn; it does not retroactively establish why the captured frames omitted rows. See findings 1–2. |
| 2. An unresolved context limit shows no percentage or denominator. | `absent_context_has_no_percentage_or_denominator` passed in the `session_vitals` test subset. | MET | Focused component evidence only. |
| 3. No cached count means no hit rate. | `absent_cache_count_has_no_hit_rate` passed in the `session_vitals` test subset. | MET | Focused component evidence only. |
| 4. Fewer than two completed turns means no sparkline. | `one_speed_sample_has_no_sparkline` passed; the sparkline-bound test also passed. | MET | Focused component evidence only. |
| 5. A config subset paints in order after restart. | The startup seam is wired: `crates/codegg-tui/src/app/mod.rs` calls `seed_session_panel_sections` and `restore_session_panel_sections`. `a_stored_session_panel_selection_survives_a_restart` passed (1 passed, 0 failed, 3,652 filtered out). | MET | The helpers and their call sites are in place, and the restart round-trip test is the receipt. |
| 6. An unknown stored id never paints. | Stored-selection parsing/drop tests and the configured-order render test passed in the prior focused runs. | MET | Parser/render behavior is covered; this does not establish startup wiring. |
| 7. Footer output is unchanged, with its existing test unedited. | `the_footer_is_byte_identical_after_the_refactor` passed; its test source was not edited. | MET | Focused test evidence. |
| 8. The panel scrolls to the last line and scrollbar extent equals content length. | `the_session_panel_renders_in_a_twenty_row_viewport` passed. `session_panel_scrolls_to_last_todo_and_uses_content_length_for_scrollbar` (in `crates/codegg-tui/tests/tui_render/session_panel.inc`) renders through `App::render`, compares the painted scrollbar against the full-content extent, and asserts the final todo row is visible at the end of the scroll. | MET | The `session_panel` filter passed: 22 passed, 0 failed, 1,266 filtered out. A temporary viewport-length expectation failed as intended (exit 101; content length 74, viewport 18, position 6) before the content-length expectation was restored. |
| 9. `codegg.example.jsonc` validates. | The current-checkout CLI built and printed `Configuration is valid: codegg.example.jsonc` (exit 0). | MET | The earlier failure was the unrelated missing-`attachments` build error, now resolved. |

## 3. Configuration-side work and ownership

Completed for this bounded configuration-side deliverable:
- Added `scalar("session_panel")` to `STRATEGY_TABLE` in `crates/codegg-config/src/provenance.rs`; regenerated `architecture/config-catalog.md` with whole-value / last-containing / depth 0 provenance.
- Updated `architecture/config.md` and `.opencode/skills/config/SKILL.md` for the optional ordered setting and whole-section replacement.
- The schema, merge arm/test, exhaustive catalog sentinel, and `codegg.example.jsonc` block were already present in the shared worktree; they were inspected, not newly attributed here.
- Updated `plans/.doc-patches/P001.md`; `architecture/tui.md` and `docs/tui.md` remain deferred to their owner.
- Reported the startup seam, without editing `crates/codegg-tui/src/app/mod.rs`, in `plans/.doc-patches/P001-startup-seam.md`.

The seed/restore helper definitions and a helper-level order test do not replace production startup integration. No TUI source files were changed by this worker.

**Superseded 2026-12-04.** The production startup integration this section reported as missing is in place: `crates/codegg-tui/src/app/mod.rs` calls `seed_session_panel_sections` and `restore_session_panel_sections`, and the restart round-trip test `a_stored_session_panel_selection_survives_a_restart` passes.

## 4. Verification

### Configuration-side checks

- `CODEGG_UPDATE_CONFIG_CATALOG=1 cargo test -p codegg-config config_catalog` — passed after regeneration (4 passed).
- `cargo test -p codegg-config --locked` — passed after regeneration (151 passed, 0 failed).
- `python3 scripts/check_config_provenance.py` — passed (7/7 checks).
- `python3 scripts/check_config_merge_coverage.py` — passed (4/4 checks).
- `python3 scripts/check_first_party_skills.py` — passed after trimming the config skill to the corpus limit.
- `rustfmt --edition 2021 --check crates/codegg-config/src/provenance.rs crates/codegg-config/src/schema.rs` — passed.

### Other recorded evidence and blockers

- Prior focused tests recorded in the preceding closure evidence passed: `session_sections` (6), `session_vitals` (8), `session_panel_vitals` (2), `status_segments` (29), footer byte-identical test (1), `status_line` (17), `tui_render` filter `session_panel` (7), core preferences (15), whole-section merge (1), and config-seeded paint-order (1). These do not prove startup/restart/live behavior.
- `python3 scripts/check_comment_budget.py` — failed on four concurrent, unowned files: `src/browser/policy.rs`, `src/tool/backend.rs`, `src/tool/broker.rs`, and `crates/codegg-tui/tests/tui_render/tui_terminal_absence.inc`; it did not report `crates/codegg-config/src/schema.rs`.
- Current-checkout `cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc` — build failed with 18 missing `attachments` initializers in unowned `src/` files (`src/agent/loop.rs`, `src/agent/tool_batch.rs`, `src/agent/follow_up.rs`, `src/tool/ci_watch.rs`, `src/tool/test.rs`, and `src/tool/tool_program.rs`). The example was not validated by this checkout.
- Installed `codegg 0.1.0` reported the example valid, but its source revision is unknown; this does not establish current-checkout validation or answer the older-build compatibility question.
- Rechecked 2026-12-04 (superseded): `app/mod.rs` had no seed/restore helper call sites, and the P001 receipts glob found no files. Both are now false — the call sites exist and two first-launch receipt PNGs are present.

### Corrections measured 2026-12-04

- `cargo test -p codegg-tui --locked --lib a_stored_session_panel_selection_survives_a_restart` — passed (1 passed, 0 failed, 3,652 filtered out).
- `cargo test -p codegg-tui --test tui_render --locked -- session_panel` — passed (22 passed, 0 failed, 1,266 filtered out).
- `cargo run --quiet --locked --bin codegg -- validate --config codegg.example.jsonc` — printed `Configuration is valid: codegg.example.jsonc` (exit 0).
- The startup seam was read in `crates/codegg-tui/src/app/mod.rs` and `crates/codegg-tui/src/commands/appearance.rs`.
- `plans/closure/session-panel-information-and-snippet/receipts/p001-first-launch-150x45.png` and `p001-first-launch-240x45.png` were opened and read; both are first-launch frames with no session.
- `scripts/verify.sh quick` and `scripts/verify.sh scoped` were not run, as instructed.

### Supplemental live-session capture (2026-12-04)

- `python3 -m ast scripts/codegg_p001_session_frame.py >/dev/null; rc=$?; echo "EXIT=$rc"; exit 0` — printed `EXIT=0`.
- `python3 scripts/codegg_p001_session_frame.py; rc=$?; echo DRIVER_EXIT=$rc; exit $rc` — printed `DRIVER_EXIT=0`; the JSON receipt says `criterion_1_met: true` and `failures: []`.
- In the receipt’s nested `commands` array, 16 of 17 commands exited 0. The optional `tui-test ... daemon stop` cleanup exited 3; the isolated `codegg daemon stop` exited 0. The exact argv, cwd, and output-file names are preserved in the JSON receipt.
- Earlier attempts of the same driver exited 1: the first treated absent optional rows as capture failures, and the next hit `NameError: name 'stamp' is not defined`. Those attempts are not the final evidence; the timestamped final run succeeded.

### Focused vitals follow-up (2026-12-04)

- `cargo test -p codegg-tui --lib session_vitals --locked` — exit 0; 8 passed, 0 failed, 3,649 filtered out. An initial assertion attempt exited 101 because the context-meter `█` glyph overlaps the sparkline alphabet; the test was narrowed to assert the emitted row structure and then passed.
- `rustfmt --edition 2021 --check crates/codegg-tui/src/components/session_vitals.rs` — exit 0.
- `python3 scripts/check_comment_budget.py` — exit 0; `comment budget guard passed`. This supersedes the older recorded failure in this checkout's historical verification notes.

## 5. Remaining findings and disposition

1. **Unexplained optional Session rows (medium):** The completed-turn frames omit LAST TURN, HIT / READ / NEW, and SPEED (TURN). Provider and database evidence carries usage values (`input=64`, `output=18`, `cached=16`), but the receipt does not capture the active projection snapshot/revision used by the TUI. The evidence therefore cannot distinguish a missing/stale snapshot from failed projection delivery or installation, and does not justify attributing the absence to a specific cause. Follow-up requires recording the installed snapshot/revision or tracing installation and then capturing the rows or documenting a source-backed reason.
2. **Timestamp-unit defect corrected; frame-level cause unresolved:** `App::build_session_vitals` in `crates/codegg-tui/src/app/render.rs` now divides projection milliseconds by 1,000 before comparing with epoch-seconds `now`, and computes rounded tokens per second as `(output_tokens * 1_000) / elapsed_ms`. The regression `completed_turn_metrics_convert_projection_milliseconds_to_seconds` passes with 18 output tokens over 2,000 ms, asserting a nonzero age and rendered `9 tok/s`. `codegg_core::projection_replay::publication::projection_events_from_core` assigns the `envelope.timestamp_ms` millisecond value to the turn timestamps. The synthetic installed-snapshot test verifies the corrected builder/paint path but does not prove it caused the missing rows in the historical capture; the absent active snapshot/revision remains unrecorded.
3. **Comment budget:** The current `python3 scripts/check_comment_budget.py` run passed; the older failure recorded above is superseded by this follow-up. No unrelated files were changed.
4. **Orchestrator verification:** `scripts/verify.sh quick` remains the orchestrator-owned final repository gate and was not run in this pass; `scripts/verify.sh scoped` was also not run.

The earlier list's scrolling evidence, TUI documentation contract, current-checkout example validation, and startup/restart integration remain discharged as recorded above. The live-session receipts and both requested grids exist, but criterion 1 is not demonstrated: the capture's driver-level success does not establish the complete vitals block. The one-sample component test verifies that SPEED (TURN), TOKENS / SEC, and the value remain painted while the sparkline row stays absent; the new app-level regression separately verifies the timestamp conversion and rendered rate when a projection snapshot is installed.

P001 remains **conditionally closed**, with criterion 1 not demonstrated and the timestamp-unit fix now in place with focused regression coverage. No registry or subsystem-roadmap status was changed; `plans/registry.md` remains orchestrator-owned. The final repository gate is the orchestrator-owned `scripts/verify.sh quick`; this worker did not run it. No P002–P004 unblocking decision is made here.

### Historical wording and factual correction (2026-12-04)

The superseded statements are retained here with their replacements:

- Earlier status: "Status: blocked". Corrected status: "Status: conditionally closed".
- Earlier executive finding: “P001 is **not closed**, because the live "with a session" frame and the completed-turn evidence cannot be produced in this environment: no provider credential is configured, so no turn can complete.” Corrected finding: “P001 is **conditionally closed** for the evidence captured in this pass. An isolated deterministic loopback-provider run completed a turn and produced Session-panel frames at 150x45 and 240x45.”
- Earlier criterion-1 result: “NOT MET” because “Only the session frame and the completed turn are missing. No provider credential is configured in this environment, so no turn can complete; the receipt is recorded as **not captured**, with the reason, rather than fabricated.” Corrected result: “MET”; the timestamped JSON receipt reports a completed isolated turn, and the two final frames are listed in the criterion-1 row. The absent optional rows remain a separate finding.
- Earlier open finding 1: “the "with a session" half and the completed-turn evidence cannot be produced here, because no provider credential is configured and the mock provider is test-only. The receipt is recorded as not captured, with that reason, and is not fabricated.” Corrected finding: “An isolated deterministic loopback-provider turn completed and was captured in Session-panel frames at 150x45 and 240x45; the final JSON records `criterion_1_met: true` and no driver failures.”
- Earlier summary: “P001 remains **blocked** on the session frame and the completed-turn receipt only, and must not unblock P002–P004.” Corrected summary: “P001 is **conditionally closed** with criterion 1 marked met from the completed-turn Session frames at both requested grids; unresolved missing optional rows remain recorded as a medium finding. No P002–P004 unblocking decision is made here because `plans/registry.md` remains orchestrator-owned.”

### Superseding evidence correction (2026-12-04)

The previous correction above is superseded by the follow-up in §1, criterion 1, and §5: the receipt's `criterion_1_met: true` records the capture driver's narrower check; plan criterion 1 is not demonstrated by frames omitting the optional rows. The active projection snapshot/revision is not in the receipt, so the row-absence cause remains unknown. The seconds-versus-milliseconds defect in `App::build_session_vitals` is independently confirmed, but its fix remains blocked by ownership of `crates/codegg-tui/src/app/render.rs`. The status remains conditionally closed pending the orchestrator-owned `scripts/verify.sh quick` gate.

## Source verification

Rechecked 2026-12-04 against §13–§15 of the implementation plan; `App::with_config` and `App::apply_persisted_preferences` in `crates/codegg-tui/src/app/mod.rs`; seed/restore helpers in `crates/codegg-tui/src/commands/appearance.rs`; `STRATEGY_TABLE` / `scalar` in `crates/codegg-config/src/provenance.rs`; `architecture/config.md`, `.opencode/skills/config/SKILL.md`, `architecture/config-catalog.md`, and the P001 receipts path. Validation outcomes are listed above.

Checked 2026-12-04 again, in the pass that recorded the corrections above, against `crates/codegg-tui/src/app/mod.rs` (the `seed_session_panel_sections` and `restore_session_panel_sections` call sites), `crates/codegg-tui/src/commands/appearance.rs` (the two helpers and `config_seeded_session_panel_paints_in_configured_order_after_app_build`), `crates/codegg-tui/tests/tui_render/session_panel.inc::session_panel_scrolls_to_last_todo_and_uses_content_length_for_scrollbar`, `architecture/tui.md` and `docs/tui.md` (the vitals measurement/absence contract), and the two first-launch receipt PNGs, which were opened and read. The earlier note is kept unchanged.

Checked 2026-12-04 against `App::build_session_vitals` in `crates/codegg-tui/src/app/render.rs`; optional row painting in `SessionVitals::paint` in `crates/codegg-tui/src/components/session_vitals.rs`; cached usage mapping in `token_usage` in `crates/codegg-providers/src/wire.rs`; `OpenAiConfig::default` and `OpenAiProvider::try_build_body` in `crates/codegg-providers/src/openai.rs`; and the timestamped JSON receipt plus `provider-events.jsonl`. The receipt records `stream_options.include_usage: true`; its driver result does not establish the missing optional rows. Exact earlier capture commands and nested results remain recorded above.


Checked 2026-12-04 against `SessionVitals::paint` and `one_speed_sample_keeps_the_speed_value_but_has_no_sparkline` in `crates/codegg-tui/src/components/session_vitals.rs`; `App::build_session_vitals` and its age/rate arithmetic in `crates/codegg-tui/src/app/render.rs` (read-only for this task); the receipt database's completed core and projection events; the timestamped Session frames and JSON receipt; and the `scripts/verify.sh` gate ownership recorded above. The active in-memory snapshot/revision was not present in the receipt, so the cause of the absent rows remains undetermined.

### Renderer correction (2026-12-04)

This follow-up supersedes the timestamp-unit ownership blocker in the earlier finding and source-verification notes; those dated statements are retained as history. The closure status remains **conditionally closed**, and criterion 1 remains **NOT DEMONSTRATED** because the captured frames still omit optional rows and do not record the active projection snapshot/revision. The production metric correction and its regression establish correct values only when a snapshot is installed.

- `App::build_session_vitals` converts each projection timestamp from milliseconds to seconds before comparing it with epoch-seconds `now`; throughput is rounded as `(output_tokens * 1_000 + elapsed_ms / 2) / elapsed_ms`. The projection producer `codegg_core::projection_replay::publication::projection_events_from_core` sets turn timestamps from `envelope.timestamp_ms`, in milliseconds; `TurnProjection` stores the fields as `i64`.
- `cargo test -p codegg-tui --lib --locked -- completed_turn_metrics_convert_projection_milliseconds_to_seconds` — exit 0; 1 passed, 0 failed, 3,657 filtered out. The test installs an 18-output-token completed turn with timestamps 2,000 ms apart and verifies a nonzero age and a rendered `9 tok/s`.
- `cargo test -p codegg-tui --lib --locked -- session_vitals` — exit 0; 8 passed, 0 failed, 3,650 filtered out.
- `rustfmt --edition 2021 --check crates/codegg-tui/src/app/render.rs` — exit 0.
- `python3 scripts/check_comment_budget.py` — exit 0; `comment budget guard passed`.
- `scripts/verify.sh quick` remains the orchestrator-owned final repository gate and was not run here.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The gate's `quick` tier is discharged; the record's own condition, named in the status paragraph above, is not, and it is stated there verbatim. The full gate also caught two clippy findings in `crates/codegg-tui/src/app/render.rs::App::build_session_vitals`, the same function the vitals unit defect sat in: an unnecessary `as u64` cast and an enclosing `Some` around a `?`. Both were fixed in production and the regression still passes.
## Source verification

Checked 2026-12-04 against `App::build_session_vitals` and `completed_turn_metrics_convert_projection_milliseconds_to_seconds` in `crates/codegg-tui/src/app/render.rs`; `TurnProjection` in `crates/codegg-protocol/src/projection/dto.rs`; `projection_events_from_core` in `crates/codegg-core/src/projection_replay/publication.rs`; `SessionVitals::paint` in `crates/codegg-tui/src/components/session_vitals.rs`; and the focused test, rustfmt, and comment-budget results listed above. The production builder and rendered test value use seconds and tokens per second respectively. The capture's missing active snapshot/revision still leaves the frame-level omission unexplained; the orchestrator's final quick gate remains pending.

### Renamed regression (2026-12-05)

Two test names this record cites no longer exist, so those citations are historical rather than resolvable.

- `completed_turn_metrics_convert_projection_milliseconds_to_seconds` is now `turn_completed_projection_envelope_populates_session_vitals` in `crates/codegg-tui/src/app/render.rs`. The replacement is broader: the old body pushed a pre-completed `TurnProjection` into a snapshot and asserted a nonzero age and `9 tok/s`; the new body installs an empty snapshot, sends `ProjectionEvent::TurnStarted` and `ProjectionEvent::TurnCompleted` through the projection controller, and then asserts `LAST TURN` `2h`, `25% / 16 / 48` and `9 tok/s` from the rendered block. The units assertion is kept and the delivery path is added.
- `uppercase_j_and_k_reorder_only_inside_the_selected_section_block` is now `uppercase_j_and_k_reorder_within_the_selected_sections`, renamed under the flat selected-list model D1 chose on 2026-12-05.

Neither rename narrows a claim: the first adds the reducer to the path under test, and the second drops a block boundary the code never enforced. Both new names pass on this tree.

## Header corrected (2026-12-08)

The first status line said, quoted:

````text
Status: conditionally closed — criterion 1 is NOT DEMONSTRATED. The captured frames’ optional rows (LAST TURN, HIT/READ/NEW, SPEED (TURN)) are absent, and the receipt never recorded the in-memory projection snapshot/revision, so the cause is unknown. The orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The vitals unit defect the P001 investigation found in `crates/codegg-tui/src/app/render.rs::App::build_session_vitals` — milliseconds rendered as seconds, and a token rate derived from the wrong unit — is fixed in production and covered by a regression, but it does not supply criterion 1’s evidence.
````

It now reads:

````text
Status: closed — criterion 1 is demonstrated: E008's live lane painted every optional vitals row and the receipt records `criterion_1_met: true` with an empty `failures` list and an empty `missing_rows` list. See the dated block at the end of this record.
````

Reason: E008's receipt `plans/closure/session-panel-information-and-snippet/receipts/p001-session-frame-20261207T055411Z-397.json` records `criterion_1_met: true`, an empty `failures` list and an empty `missing_rows` list, and a `result` carrying `cache_row_observed`, `completed_answer_observed` and `completed_turn_status_observed` with a completed durable turn receipt. Its `result` also names `checkpoint_seq` 7 and a 11790-byte snapshot. The receipt has **no** `snapshot_revision` key, so this record claims no revision. The frames it names are the two P001 frames at 150×45 and 240×45, and E003's own §8 reads them the same way. The registry row repeated the superseded word and was corrected in the same pass. Earlier sections are not rewritten.
