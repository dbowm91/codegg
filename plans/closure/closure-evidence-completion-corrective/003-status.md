# Closure Evidence Completion E003 — Session Panel Readout and Editor Truth Closure Status

Status: closed — every criterion this record names is met, and the condition §5 named was discharged on 2026-12-07. See §8 and the dated block below.

Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/003-session-panel-readout-and-editor-truth.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). Uncommitted worktree state.

## 1. Result

Three things changed, and the third is a production defect the milestone found rather than a test to write.

**The reducer dropped the completion time.** `crates/codegg-protocol/src/projection/reducer.rs`'s `ProjectionEvent::TurnCompleted` arm set the turn's status and usage but left `turn.updated_at` at the value `TurnStarted` had written. `crates/codegg-tui/src/app/render.rs::App::build_session_vitals` derives `last_turn_age` and `speed` from `updated_at - started_at`, so a completed turn reported a zero-length span and both rows were absent — on every frontend that reads the projection, not only in the lane. The arm now assigns `turn.updated_at = *completed_at`.

**The vitals regression now drives the reducer.** `crates/codegg-tui/src/app/render.rs::turn_completed_projection_envelope_populates_session_vitals` installs an empty snapshot and sends `TurnStarted` and `TurnCompleted` envelopes through the projection controller before reading the panel. It asserts `LAST TURN` `2h`, `25% / 16 / 48` and `SPEED (TURN)` `9 tok/s` from the rendered block. The earlier test installed a pre-completed `TurnProjection` directly, which is why it passed while the live panel showed nothing: it never exercised the arm that was wrong.

**`/mcps`'s dead reader is retired with its field.** `crates/codegg-tui/src/app/state/session.rs::SessionState::mcp_servers` was a `Vec<(String, String)>` initialised empty at both construction sites and never written, and `app/modal.rs` built the dialog from it. The field is gone. The panel and the dialog now read one daemon-published `McpServerListDto` through `crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::set_mcp_servers` and `mcp_server_list`, and `crates/codegg-tui/src/app/commands.rs` hands that snapshot to both.

## 2. Acceptance criteria

| Criterion | Result | Evidence |
|---|---|---|
| 1. A render test asserts the cache row for a completed turn; the live frames at 150x45 and 240x45 show LAST TURN, HIT/READ/NEW and SPEED (TURN) | Render half met, live half **not met** | `turn_completed_projection_envelope_populates_session_vitals` passes with all four rows; `plans/closure/session-panel-information-and-snippet/receipts/p001-session-frame-20261205T073518Z-68678.json` records `observed_facts.last_turn_age = false` and `whole_turn_speed = false` at both widths. See §5 |
| 2. The P001 receipt records `protocol_version`, `event_seq`, `generated_at_ms` and the completed turn's token and time fields | Partly met | the receipt's `available_projection_event` carries `protocol_version`, `event_seq` 7, `timestamp_ms` and the completed turn with `input_tokens` 64, `output_tokens` 18, `cached_tokens` 16 and `completed_at`; `generated_at_ms` is `null` because the lane's stream has `latest_checkpoint_seq = null` and no `projection_checkpoint` row exists |
| 3. `/mcps` lists a configured server in a test, or the command and its dead field are retired together | Met, by the second branch | no `/mcps` command exists in this tree, so the command and the dead field went together; `configured_daemon_server_is_shown_with_its_summary_fields`, `unavailable_daemon_list_is_not_rendered_as_empty` and `partial_daemon_server_summary_keeps_name_and_status_and_marks_details_unknown` in `crates/codegg-tui/src/components/dialogs/mcp.rs`, plus the `mcp_sidebar` panel tests |
| 4. D1 is recorded as the flat model, the ordering test is named `uppercase_j_and_k_reorder_within_the_selected_sections`, and the P003 criterion describes the reordering the code enforces | Met | the test exists under that name in `crates/codegg-tui/src/components/dialogs/session_panel_sections.rs`; `plans/closure/session-panel-information-and-snippet/003-status.md` gained a dated correction quoting its criterion 3 row and restating it flat |
| 5. The Enter → writer → restore round trip passes, and Esc leaves the stored value unchanged | Met | `crates/codegg-tui/src/commands/appearance.rs::session_panel_sections_commit_through_editor_restore_after_restart_and_escape_does_not_write`, which replaced the earlier record-seeding test |
| 6. The focused suites and the two test guards exit 0 | Met | §4 |

## 3. The four modes, and which one moved

The review's question was whether the missing rows were a render defect, a delivery defect, or a measurement gap. This milestone answers by elimination:

- **Render** was already correct. `SessionVitals::paint` omits a `None` row and prints a present one; the new test renders `LAST TURN`, the context meter and the speed row from the builder's own output.
- **The builder** was correct in units since the P001 corrective and wrong in input: it read `updated_at` that the reducer had not advanced.
- **The reducer** was wrong, and is fixed.
- **Delivery** is still unproven in the lane. A TUI that attaches after the turn completed is served `projection_snapshot_for_session`'s snapshot, which carries no turn history, and no production code calls `ProjectionReplayStore::write_checkpoint` — only tests do. Until one does, a late attach cannot show a completed turn's rows whatever the reducer does.

## 4. Commands and results

All Cargo commands used `CARGO_BUILD_JOBS=2` and `--locked`, and were run by the orchestrator on this tree.

| Command | Result |
|---|---|
| `cargo test -p codegg-tui --lib session_panel` | exit 0; 16 passed |
| `cargo test -p codegg-tui --test tui_render -- session_panel` | exit 0; 22 passed |
| `cargo test -p codegg-tui --lib appearance` | exit 0; 6 passed |
| `cargo test -p codegg-tui --lib mcp_sidebar` | exit 0; 3 passed |
| `cargo test -p codegg-tui --lib turn_completed_projection_envelope_populates_session_vitals` | exit 0; the named test passed, rendering `LAST TURN 2h`, `25% / 16 / 48` and `9 tok/s` |
| `cargo test -p codegg-protocol --lib projection` | exit 0; 116 passed |
| `python3 scripts/check_test_assertion_quality.py` | exit 0 |
| `python3 scripts/check_test_duplication.py` | exit 0 |

The plan's §11 also lists `cargo test -p codegg-tui --lib completed_turn_metrics_convert_projection_milliseconds_to_seconds`. That command now matches nothing: the test was renamed and broadened into `turn_completed_projection_envelope_populates_session_vitals` in this milestone. §6 quotes both bodies.

## 5. The condition

`crates/codegg-tui/src/app/render.rs::App::build_session_vitals` reads `self.projection_client.active_snapshot()`. In the lane, that snapshot came from an attach that happened after the turn completed, and `src/core/daemon_projection.rs::projection_snapshot_for_session` builds it from the durable projection events a session has, not from a replay checkpoint. The receipt records the completed event as available (`event_seq` 7, usage 64/18/16) while the panel painted no LAST TURN and no SPEED, and `checkpoint = None` with `latest_checkpoint_seq = null` on the stream.

So the condition is one of two things, and this milestone could not distinguish them without a new production telemetry surface — which §14 forbids it to add:

1. the envelope reached the TUI and the reducer's `updated_at` fix alone would have made the rows paint, or
2. the envelope never reached the TUI, so nothing in the panel could have painted them.

The reducer fix is necessary under either reading and sufficient under the first. A future lane that records `active_snapshot()` at frame time settles it. The record does not claim the rows would have painted.

### Correction 1 (2026-12-05) — E003 definition and caller attribution

The §5 sentence carried, verbatim:

> In the lane, that snapshot came from an attach that happened after the turn completed, and `src/core/daemon_projection.rs::projection_snapshot_for_session` builds it from the durable projection events a session has, not from a replay checkpoint.

The corrected sentence is:

> In the lane, that snapshot came from an attach that happened after the turn completed, and `src/core/daemon_refresh.rs::projection_snapshot_for_session` (definition) builds it from the durable projection events a session has, not from a replay checkpoint; `src/core/daemon_projection.rs` calls that function.

No projection behavior or closure finding changes with this citation correction.

## 6. The three renamed regressions

Under the constraint that a test is never narrowed or removed, each replacement is quoted against its predecessor.

**`completed_turn_metrics_convert_projection_milliseconds_to_seconds` → `turn_completed_projection_envelope_populates_session_vitals`.** The old body, in `crates/codegg-tui/src/app/render.rs`, pushed a pre-completed `TurnProjection` into `SessionProjectionSnapshot::empty` before installing the subscription, then asserted:

> `assert_ne!(age, "0s");` … `assert_eq!(speed.tokens_per_second, 9);` … `assert!(rendered.iter().any(|line| line.contains("LAST TURN") && line.contains(age)));` … `assert!(rendered.iter().any(|line| line.contains("9 tok/s")));`

The new body installs the same empty snapshot and then sends `ProjectionEnvelope::session_event` carrying `ProjectionEvent::TurnStarted` and `ProjectionEvent::TurnCompleted` through `app.projection_client`, and asserts `LAST TURN` `2h`, `25% / 16 / 48` and `9 tok/s` from the rendered block. Every assertion the old body made survives; the reducer and the envelope path are added.

**`uppercase_j_and_k_reorder_only_inside_the_selected_section_block` → `uppercase_j_and_k_reorder_within_the_selected_sections`.** The rename records D1's flat model: the code swaps entries in one selected list and has no block metadata, so the old name described a boundary the test never asserted. The new name states the contract the code enforces. The test's own move-and-assert body is unchanged.

**`session_panel_sections_restore_the_stored_order_after_restart` → `session_panel_sections_commit_through_editor_restore_after_restart_and_escape_does_not_write`.** The old test wrote the preference through `UserPreferences` and built a fresh app; the new one drives the dialog's `Enter` through the asynchronous writer and then restores, and separately asserts that `Esc` writes nothing. This is the path P003's §11 named as unproven, now proven.

Each rename is also recorded in the owning closure record's dated note: `plans/closure/session-panel-information-and-snippet/001-status.md` and `003-status.md`.

## 7. What this record does not claim

- **No live frame shows the rows.** The two P001 frames remain the evidence, and they show the rows absent. This milestone did not re-run the lane.
- **No checkpoint is written in production.** `crates/codegg-core/src/projection_replay/store.rs::write_checkpoint` has test callers only. That is the delivery half of §5 and it is not fixed here.
- **`generated_at_ms` is still absent from the receipt.** Criterion 2 is partly met by construction: the lane's database has no `projection_checkpoint` row to read it from.
- **The `/mcps` branch is the retirement, not the listing.** No `/mcps` command exists, so there is no listing to test; a reader looking for the command will not find one.
- **The reducer fix is not a lane-measured fix.** It is proven by the protocol suite and by the render test that drives it, not by a captured frame.

## 8. Delivery and measurement closed (2026-12-07)

E008 discharged this record's condition. The producer and the seeding read
landed on 2026-12-05 in `e9d10a166` and the producer's guard was corrected on
2026-12-06 in `99eeec05d`; the live lane this record was waiting on ran on
2026-12-07 against a binary built from this tree.

**Criterion 1's live half is Met.** The two frames at 150×45 and 240×45 paint
every vitals row — `LAST TURN` 0s, `CONTEXT` 0% 64/128k, `read 16 · write – ·
new 48`, `SPEED (TURN)` 23 tok/s. The receipt
`plans/closure/session-panel-information-and-snippet/receipts/p001-session-frame-20261207T055411Z-397.json`
records `criterion_1_met` true with an empty `failures` list and an empty
`missing_rows` list.

**Criterion 2 is Met.** The receipt's `evidence_kind` is
`read_only_durable_session_projection_stream_snapshot`, its
`checkpoint_snapshot.generated_at_ms` is 1796622862632, and the completed
turn's `source` is `checkpoint_snapshot`.

**The three §7 sentences this record wrote are superseded.** They said, in the
record's own words:

> **No live frame shows the rows.** The two P001 frames remain the evidence, and they show the rows absent. This milestone did not re-run the lane.

> **No checkpoint is written in production.** `crates/codegg-core/src/projection_replay/store.rs::write_checkpoint` has test callers only. That is the delivery half of §5 and it is not fixed here.

> **`generated_at_ms` is still absent from the receipt.** Criterion 2 is partly met by construction: the lane's database has no `projection_checkpoint` row to read it from.

Each is now false. `src/core/daemon_refresh.rs::checkpoint_terminal_projection`
writes the row in production, it is wired from `src/core/daemon_control.rs`,
and the lane's database carries a `projection_checkpoint` row at
`checkpoint_seq` 7 with a 11790-byte snapshot. The record's §7 claims that
were not about this milestone's own scope are unchanged; the three above are
the ones this milestone discharges. The closure record is
`plans/closure/closure-evidence-completion-corrective/008-status.md`.

## 9. Header corrected (2026-12-08)

The first status line said, quoted:

````text
Status: conditionally closed — criteria 3, 4, 5 and 6 are met and criterion 1's render half is proven by a test that now drives the reducer, but criterion 1's live half is not met and criterion 2 is only partly met. The condition is §5: the panel reads `ProjectionClient::active_snapshot()`, and a late attach to a daemon whose projection stream has no checkpoint is served a snapshot with no turn history, so the frames cannot show a completed turn's rows. That is a delivery and measurement gap in the product, not a render defect.
````

It now reads:

````text
Status: closed — every criterion this record names is met, and the condition §5 named was discharged on 2026-12-07. See §8 and the dated block below.
````

Reason: §8 records the discharge and cites the same receipt this block names — `plans/closure/session-panel-information-and-snippet/receipts/p001-session-frame-20261207T055411Z-397.json` with `criterion_1_met: true` and empty `failures` and `missing_rows` lists, the lane's `projection_checkpoint` row at `checkpoint_seq` 7 with a 11790-byte snapshot, and the production writer `src/core/daemon_refresh.rs::checkpoint_terminal_projection`. The registry's E003 row already read `closed`; the header was the only word that disagreed. Earlier sections are not rewritten.

## Source verification

Verified 2026-12-05 against `crates/codegg-protocol/src/projection/reducer.rs`'s `TurnCompleted` arm, `crates/codegg-tui/src/app/render.rs::build_session_vitals` and `turn_completed_projection_envelope_populates_session_vitals`, `crates/codegg-tui/src/components/session_vitals.rs::SessionVitals::paint`, `crates/codegg-tui/src/components/sidebar.rs::set_mcp_servers` and `mcp_server_list`, `crates/codegg-tui/src/app/commands.rs`, `crates/codegg-tui/src/app/state/session.rs`, `crates/codegg-tui/src/components/dialogs/mcp.rs`, `crates/codegg-tui/src/commands/appearance.rs`, `src/core/daemon_projection.rs::projection_snapshot_for_session`, `crates/codegg-core/src/projection_replay/store.rs::write_checkpoint`, and the P001 receipt JSON named in §2. The command results in §4 are this session's own runs on this tree. 2026-12-05 (citation re-check): re-read the definition `src/core/daemon_refresh.rs::projection_snapshot_for_session` and confirmed its caller in `src/core/daemon_projection.rs`.
