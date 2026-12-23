# Closure Evidence Completion E003 — Session Panel Readout and Editor Truth

Status: implemented — closed; closure record `plans/closure/closure-evidence-completion-corrective/003-status.md` records E008's discharge of the live condition.
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`, clean tree)

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Source closures: `plans/closure/session-panel-information-and-snippet/001-status.md`, `002-status.md`, `003-status.md`
Long-term requirements: `plans/000-long-term-specification.md#25-tui-target-behavior`
Applicable ADRs: ADR-0081 (snippet store, for the sections this panel lists), ADR-0079 (checkout-scoped preferences; D3 records why the panel's own selection is global), ADR-0042 (Normal-mode key ownership)
Primary class: capability correctness and evidence

## 1. Objective

Make the Session panel's three open claims true:

1. P001 criterion 1 — the optional vitals rows are shown, and the receipt records the projection state that produced them;
2. P002 — the `/mcps` dialog does not present an empty list as the truth;
3. P003 — the section editor's reorder contract is the one the code enforces, and its persistence path runs through the real writer.

## 2. Why this milestone is ready

- The P001 builder already computes every optional row when the snapshot carries a completed turn; the regression this milestone broadened, `turn_completed_projection_envelope_populates_session_vitals` (formerly `completed_turn_metrics_convert_projection_milliseconds_to_seconds`), proves the units, the LAST TURN, cache and speed rows from real projection envelopes. Only the live receipt is missing.
- The P002 panel writer exists (`SidebarWidget::set_mcp_servers`, `commands/mcp_sidebar.rs`); the daemon list DTO exists (`McpServerListDto`). The dialog's dead field is the only broken consumer.
- The P003 dialog and its writer exist (`commit_session_panel_sections`, `restore_session_panel_sections`); D1 was answered on 2026-12-05 as the flat selected-list model, so what remains open is the persistence path, not the ordering model.
- Every dependency is in the tree at the baseline; no ADR or credential is required.

## 3. Current implementation evidence

- `crates/codegg-tui/src/app/render.rs::App::build_session_vitals` takes `self.projection_client.active_snapshot()`; `last_turn_age` requires a `Completed` turn with `updated_at > 0`; `cache` requires `input_tokens > 0`; `speed` requires a positive `updated_at - started_at` and output tokens.
- `crates/codegg-tui/src/components/session_vitals.rs::SessionVitals::paint` omits a `None` row rather than printing a zero.
- The existing test installs a projection subscription with a completed turn (input 64, output 18, cached 16, 2,000 ms) and asserts `LAST TURN` and `9 tok/s`; it does not assert `HIT / READ / NEW`.
- `plans/closure/session-panel-information-and-snippet/001-status.md` records that the live frames omit LAST TURN, HIT/READ/NEW and SPEED, and that the receipt never recorded the in-memory snapshot.
- `crates/codegg-tui/src/app/state/session.rs::SessionState::mcp_servers` is a `Vec<(String, String)>` initialised to `Vec::new()` at two construction sites and never written. `app/modal.rs` builds the `McpDialog` from it.
- `crates/codegg-protocol/src/core.rs` defines `McpServerDto` (name, origin, status, tool_count) and `McpServerListDto` (servers, total_count).
- `crates/codegg-tui/src/components/session_sections.rs::SectionSpec` is `{ id, label, required, default_on }`; `SPECS` is flat. `components/dialogs/session_panel_sections.rs::move_highlighted` swaps two entries in the selected ids vector and clamps at the ends.
- The test `uppercase_j_and_k_reorder_within_the_selected_sections` moves `vitals` past `git` and back. Under D1's flat model adjacency *is* the rule, so this assertion is the contract rather than a weaker stand-in for a block boundary.
- `commands/appearance.rs::commit_session_panel_sections` spawns a preference write; `restore_session_panel_sections` reads `KEY_SESSION_PANEL_SECTIONS`. The existing restart test seeds SQLite directly.

## 4. Invariants that must not regress

- The panel remains one content model: no second painter beside the paragraph builder.
- An absent value is absent, never a zero or a placeholder.
- A required section (Vitals) cannot be hidden; an unknown id is dropped with a log line.
- The whole selection is persisted as one ordered id string; the config seed is the fallback.
- The editor's `Esc` restores the opening order and leaves the store unchanged; `Enter` commits through the writer.
- `e` opens the editor only from a focused panel; Normal-mode key ownership is unchanged.

## 5. Scope

In scope:

- the P001 live receipt and the cache-row render test;
- the `/mcps` dialog's source;
- the recorded ordering decision and its renamed test/criterion;
- the Enter → writer → restore test.

Out of scope:

- a new panel section, a new vitals row, or a new measurement;
- the snippet box (E004);
- the panel's geometry, focus model or theme;
- a projection protocol field for a session turn total (D5 remains open and is not reopened);
- a live daemon restart for the MCP test (a live list is enough for this milestone; the restart case is P002's own condition and is named, not claimed).

## 6. Required changes

### P001 — vitals evidence

- Extend the deterministic lane that produced the P001 frames so its JSON receipt records, at frame time:
  - `snapshot.protocol_version`, `snapshot.event_seq`, `snapshot.generated_at_ms`;
  - the completed turn's `turn_id`, `status`, `started_at`, `updated_at`, `input_tokens`, `output_tokens`, `cached_tokens`;
  - the rendered row labels.
- The lane must wait for the projection installation and then capture, not sleep a fixed interval and hope. If the row is still absent, the receipt must record that it was absent and the snapshot state; an absent row is a finding, not a reason to retry until it appears.
- Add a render test that installs the same completed turn and asserts the cache row paints `HIT / READ / NEW` with the expected values. Keep the existing test's LAST TURN and `9 tok/s` assertions.
- Capture at 150x45 and 240x45.

### P002 — `/mcps` truth

- Choose one source for the dialog. The recommended change is to delete `SessionState::mcp_servers` and build `McpDialog` from the same daemon list the panel uses (`McpServerListDto`), mapping name, status, origin and tool count. If the dialog needs a field the DTO does not carry, render it as unknown rather than as empty.
- The plan's path is to source the dialog from the daemon list. Retiring `/mcps` and the dead field together is the recorded alternative and is **not taken here**: it needs the owner's decision and does not block this milestone, because a dialog that lists the daemon's servers satisfies the criterion either way. Do not leave a live command that always lists nothing.
- Add a test: a configured server appears in the dialog; a no-service answer renders the unavailable sentence, not an empty list; a list response with a server the dialog cannot fully describe still shows its name and status.
- The existing panel tests (`set_mcp_servers`, the unknown-tag refusal, the request-count/forced-refresh test) stay green.

### P003 — ordering model and persistence

- Decision D1 is answered by the owner on 2026-12-05: **the flat selected-list model.** Block metadata is recorded as **not chosen**, so `SectionSpec` gains no `block` field.
  - the editor reorders the selected sections as one list;
  - the test is renamed to `uppercase_j_and_k_reorder_within_the_selected_sections`;
  - §13.3 of the P003 plan is narrowed to the list, and the closure record's “selected-block assumption” is replaced with the recorded decision.
- Replace the direct-SQLite restart test with one that drives `Enter` → `commit_session_panel_sections` → a fresh app → `restore_session_panel_sections`; assert the order. Add a case where `Esc` leaves the stored value unchanged.
- The async write is spawned; the test must wait for the task registry to finish or expose the write completion. Do not assert a sleep.

## 7. Ordered work packages

### A — P001 cache test

Intent: prove the cache row is painted when the data exists.

Acceptance: the render test fails before the change if the row is omitted, and passes after; it covers a completed turn with input 64 and cached 16, so HIT/READ/NEW are distinct.

### B — P001 live receipt

Intent: record the state, not just the frame.

Acceptance: the JSON contains the snapshot fields and the turn fields in §6; the frames show LAST TURN, HIT/READ/NEW and SPEED (TURN) at both widths; if any row is absent, the record says so and names the snapshot state.

### C — `/mcps` source

Intent: one list source, no dead field.

Acceptance: the dialog lists a configured server in a test; the no-service case is unavailable, not empty; the legacy field is removed or written, with no remaining reader of an always-empty vector.

### D — the renamed ordering test

Intent: the test name and the criterion describe the code.

Acceptance: D1 is recorded in the P003 plan and the closure record as the flat model; the test is named `uppercase_j_and_k_reorder_within_the_selected_sections`; the P003 criterion is narrowed to the selected list; no block metadata is introduced.

### E — Persistence round trip

Intent: the real writer and reader are exercised.

Acceptance: Enter → writer → fresh app → restore passes; Esc leaves the stored value unchanged; the test does not seed SQLite directly.

## 8. Failure, cancellation, restart, contention semantics

- The preference write is asynchronous. A failed write leaves the live display changed (the preview is the user's approval) and logs; the test for failure asserts the display and the log path rather than a rollback.
- The projection snapshot is per-session. A stale snapshot must not populate the vitals of a different session; the builder already reads the active subscription, and the test asserts the session id in the receipt.
- The panel list request is deduplicated by binding; a forced refresh replaces the rows and rejects a stale completion. The existing tests cover this; do not weaken them.

## 9. Compatibility and migration

- The section preference keeps its stored grammar and its 512-byte bound; a flat list is the current grammar, so the decided D1 changes no stored value.
- Block metadata is not chosen; had it been, the stored string would not have changed — the block would be derived from the spec rather than persisted, and an older build would ignore the new metadata.
- The `/mcps` dialog's removal or re-source changes no wire request; the daemon list already exists.

## 10. Required tests

- `cargo test -p codegg-tui --lib session_panel`
- `cargo test -p codegg-tui --test tui_render -- session_panel`
- `cargo test -p codegg-tui --lib appearance`
- the new MCP dialog test (TUI library)
- the new vitals cache test (TUI library)
- `cargo test -p codegg-tui --lib mcp_sidebar`
- `python3 scripts/check_test_assertion_quality.py` and `check_test_duplication.py`

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib session_panel
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render -- session_panel
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib appearance
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib mcp_sidebar
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
```

Plus the live lane:
```bash
# isolated HOME/config/data/daemon home; the driver runs the frozen binary and writes receipt.json
target/debug/codegg --help
tui-test --help
```

The exact driver command belongs to the lane that produced the P001 frames; reuse it rather than inventing a second harness.

## 12. Documentation updates

- `architecture/tui.md`: the vitals measurement basis and the section-ordering model.
- `docs/tui.md`: the `e` gesture and the panel's sections; if `/mcps` is retired, remove its command row and say the Session panel is the surface.
- `codegg.example.jsonc`: unchanged; the decided flat model adds no config key.
- The P001, P002 and P003 closure records: the dated corrections and the new evidence.

## 13. Acceptance criteria

1. A render test asserts the cache row for a completed turn; the live frames at 150x45 and 240x45 show LAST TURN, HIT/READ/NEW and SPEED (TURN).
2. The P001 receipt JSON records `protocol_version`, `event_seq`, `generated_at_ms` and the completed turn's token and time fields.
3. `/mcps` lists a configured server in a test, or the command and its dead field are retired together; no always-empty reader remains.
4. D1 is recorded as the flat model; the ordering test is named `uppercase_j_and_k_reorder_within_the_selected_sections`, and the P003 criterion describes the reordering the code enforces.
5. The Enter → writer → restore round trip passes, and Esc leaves the stored value unchanged.
6. The focused suites and the two test guards exit 0.

## 14. Stop conditions

Stop and report rather than improvise if:

- the live lane cannot record the snapshot fields without a new production telemetry surface;
- the optional rows remain absent after a correctly recorded installed snapshot — that is a finding for the parent, not a reason to weaken the criterion;
- `/mcps` has a second source this read did not find;
- the rename would require changing the stored preference grammar — it must not, because a flat list is the current grammar;
- the async preference write cannot be awaited deterministically without changing production behaviour.

## 15. Closure evidence required

- The two frames and the JSON receipt, with the snapshot and turn fields.
- The cache-row test's command and exit code.
- The `/mcps` test or the retirement diff.
- D1's recorded decision and the renamed ordering test.
- The persistence round-trip command and exit code.
- The old and new P001/P002/P003 status paragraphs, quoted.

## 16. Handoff notes

Do not “fix” criterion 1 by adding a sleep or by seeding the frame from a test-only path. The receipt must show the projection state the panel actually read. If the rows are absent with a valid snapshot, the defect is in the delivery or installation path and belongs in the parent's hands, not in a softened criterion.
