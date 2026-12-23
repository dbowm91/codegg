# Closure evidence completion corrective E008 — Closure Status

Status: closed
Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/008-projection-checkpoint-delivery.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md`
Repository baseline reviewed: `9729c5ab5`
Implementation commits: `e9d10a166` — the checkpoint producer, the seeding read and the retention report; `99eeec05d` — the producer's guard corrected to the shape a live turn actually stores.

## 1. Executive finding

The milestone was registered as `ready` in the belief that the producer and the seeding read were unbuilt. They were built on 2026-12-05 by `e9d10a166`, and the producer's guard was corrected on 2026-12-06 by `99eeec05d`. What was missing was the **live lane**: the milestone's own work package D, and the registry row that said the code did not exist.

The lane has now run on this tree. The receipt takes the `checkpoint_snapshot` branch with a non-null `generated_at_ms`, and both frames paint every vitals row.

## 2. Requirement-to-evidence matrix

| WP | Requirement | Evidence | Status |
|---|---|---|---|
| A | The producer | `src/core/daemon_refresh.rs::checkpoint_terminal_projection`, wired from `src/core/daemon_control.rs`. It writes one row per terminal transition, at the terminal envelope's own `event_seq`, and refuses a conflicting envelope id while accepting an absent one — the shape the durable log actually stores (`99eeec05d`). | Met |
| B | The seeding read | `src/core/daemon_refresh.rs::seed_projection_turn_history`: loads the newest checkpoint at or below high water, copies `active_turn`, `recent_turns`, `event_seq` and `generated_at_ms`, and reduces forward within `MAX_REPLAY_EVENTS` / `MAX_REPLAY_BYTES`. A gap becomes one bounded `history_gap` diagnostic and no fabricated turn. | Met |
| C | The report that reports nothing | `crates/codegg-core/src/projection_replay/retention.rs` no longer increments `checkpoints_written` without writing. The tick writes nothing, so the counter reads zero; `tests/projection_replay/retention.inc::checkpoint_row_is_readable_and_maintenance_reports_only_writes` asserts the counter against the **row count delta** and reads the row. `checkpoint_byte_interval` and `checkpoint_min_interval_ms` were deleted with the doc comment that named them (`e9d10a166`). | Met |
| D | The lane and the reader | `plans/closure/session-panel-information-and-snippet/receipts/p001-session-frame-20261207T055411Z-397.json`: `evidence_kind` `read_only_durable_session_projection_stream_snapshot`, `checkpoint_seq` 7, `snapshot_bytes` 11790, `generated_at_ms` 1796622862632, turn `source` `checkpoint_snapshot`, `criterion_1_met` true, `failures` empty, `missing_rows` empty. Frames at 150×45 and 240×45, 211278 and 229693 bytes. | Met |

## 3. Production implementation evidence

No production code changed for this milestone. The producer, the seeding read and
the retention report all landed before it was handed off; this record and the
lane are what it owed.

`projection_snapshot_for_session` is **defined** in
`src/core/daemon_refresh.rs` and only **called** from
`src/core/daemon_projection.rs`. Two earlier records cite the wrong file;
E011 corrects them.

## 4. Verification executed

The live lane, on this tree, with the binary built from it:

```
python3 scripts/codegg_p001_session_frame.py
```

The script runs a loopback-only OpenAI-compatible stub provider under an
isolated home, submits one turn, waits for the durable accepted-then-completed
receipts, captures the frame at 150×45 and at 240×45, and reads the
`projection_checkpoint` row back out of the lane's own database.

The row is not a fixture: `checkpoint_seq` 7 equals the stream's
`high_water_seq` 7 and its `maximum_event_seq` 7, and the snapshot's
`primary_session_id` is the session the lane ran. The P001 script refuses a
checkpoint whose seq differs from `latest_checkpoint_seq` and whose
`projection_version` differs from the snapshot's `protocol_version`; both
refusals stayed in place and neither fired.

The observed rows, identical at both widths: `LAST TURN` 0s, `CONTEXT` 0%
64/128k, `read 16 · write – · new 48`, `SPEED (TURN)` 23 tok/s.

## 5. Invariant review

- A checkpoint is written only after its event is durable, and its
  `checkpoint_seq` never exceeds the stream's high water.
- `projection_stream.latest_checkpoint_seq` equals the newest row's
  `checkpoint_seq` after every write — the P001 script asserts this and the
  lane passes it.
- The seed may add turn history; it does not contradict the session identity,
  and the checkpoint's `primary_session_id` is checked against the requested
  session before the seed is merged.
- No database read was added to a TUI render path.
- `MaintenanceReport::checkpoints_written` equals the rows the tick wrote.

## 6. Stop conditions, and why none fired

- **Uniqueness on `(stream_id, checkpoint_seq)`.** The table declares
  `PRIMARY KEY(stream_id, checkpoint_seq)` in
  `crates/codegg-core/src/session/schema.rs`, so a second write at the same
  seq cannot duplicate a row and no migration was needed.
- **The producer site can build a snapshot.** The daemon's turn-terminal path
  builds the snapshot it already knows how to build; no resync bundle and no
  protocol change were pulled in.
- **The seed does not read the database on a render path.** It is a daemon-side
  snapshot builder.

## 7. Documentation and operations

`architecture/projection.md` already describes the writer
(`src/core/daemon_refresh.rs::checkpoint_terminal_projection`) and the seed
(`src/core/daemon_refresh.rs::projection_snapshot_for_session`). No `docs/`
change: no command, flag or configuration key was added.

## 8. What this record does not claim

- **The resync bundle is untouched.** `ProjectionReplayService::resume` still
  takes `_include_snapshot: bool` and ignores it, and
  `ProjectionReplayBatch::snapshot` is still `None` on both arms. E008's
  scope names these as out of scope.
- **No `/models` or provider claim.** This milestone says nothing about
  connection selection.
- **The lane is a stub provider.** Its usage counters are the stub's
  deterministic values, not metering from an external model service, and the
  receipt says so in its `usage_caveat`.

## 9. Registry updates

- E008 moves from `ready` to `closed` with this record.
- E003's row moves criterion 1's live half and criterion 2 to Met.
- The closure-evidence subsystem summary counts E008 among the closed
  milestones.
- Unblock audit: E008's soft dependency on E003 is discharged — E008 amends
  E003's record, and E003's own remaining condition is E009's.

## Source verification

2026-12-07: re-read `src/core/daemon_refresh.rs::checkpoint_terminal_projection`
and `seed_projection_turn_history`, confirmed the producer's only production
caller in `src/core/daemon_control.rs`, confirmed
`crates/codegg-core/src/session/schema.rs` declares
`PRIMARY KEY(stream_id, checkpoint_seq)` on `projection_checkpoint`, and
re-read the receipt and both frames named in §2. The lane was re-run on this
tree rather than inherited from the 2026-12-06 run: that run's receipt took the
same branch but its frames were captured before the panel fix landed and
recorded `criterion_1_met` false with all nine vitals facts missing at both
widths.
