# Closure Evidence Completion E008 — Projection Checkpoint Delivery

Status: closed — closure record `plans/closure/closure-evidence-completion-corrective/008-status.md`

Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). The worktree carries the uncommitted E001–E007 pass and the 2026-12-05 seam research this plan cites.

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`

Source records: `plans/closure/closure-evidence-completion-corrective/003-status.md` (§5, §7), `plans/closure/session-panel-information-and-snippet/001-status.md`

Source plan: `plans/implementation/session-panel-information-and-snippet/001-panel-vitals-and-truthful-metrics.md`

Applicable ADRs: none required. No protocol, schema, authorization or ownership change: `projection_checkpoint`, its retention policy and its pruning job already exist.

Primary class: infrastructure, with a capability exit. The capability is P001's vitals block reading a completed turn after a late attach; the infrastructure is the checkpoint producer and the seeding read.

## 1. Objective

A client that attaches after a turn has completed is served a snapshot whose `recent_turns` carries that turn, and the retention report stops counting checkpoints it does not write.

## 2. Why this milestone is ready

- The storage half exists and is tested: `crates/codegg-core/src/projection_replay/store.rs::ProjectionReplayStore::write_checkpoint` inserts a row and updates `projection_stream.latest_checkpoint_seq`; `load_checkpoint_at_or_before` reads the newest row at or below a seq; `prune_old_checkpoints` already runs in production.
- The consumer side already exists in the client: `crates/codegg-tui/src/app/render.rs::App::build_session_vitals` reads `active_turn`, else `recent_turns.front()`, and derives both missing rows from it.
- The daemon's snapshot builder can reach the store without a new dependency edge: `CoreDaemon::projection_seam` → `ProjectionPublicationSeam::service` → `ProjectionReplayService::store`.
- The reader that decides whether this milestone worked is written and strict: `scripts/codegg_p001_session_frame.py` already branches on a checkpoint row and already validates the snapshot's keys.
- The gap is one producer and one seeding read. No ADR is required, no migration is added, and no wire shape changes.
- E003's record names this exact condition in its §5 and its §7, so the work is already bounded by a closure record rather than invented here.

## 3. Current implementation evidence

- `CoreDaemon::projection_snapshot_for_session` (`src/core/daemon_refresh.rs`) builds the snapshot from `session_summary`, human-shell runs, tool contracts, subagent nodes, agent runs, worktrees and run groups. It never assigns `active_turn` or `recent_turns`, and `SessionProjectionSnapshot::empty` leaves `recent_turns` empty.
- `recent_turns` has no daemon writer. It is written by `ProjectionReducer`'s `TurnStarted`, `TurnCompleted` and `TurnFailed` arms in `crates/codegg-protocol/src/projection/reducer.rs`, and by the adapters and fixtures in `crates/codegg-protocol/src/projection/{adapters,fixtures}.rs`.
- The reducer's `TurnCompleted` arm requires `snapshot.active_turn` with a matching `turn_id` and otherwise records `orphan_turn_completed`; `TurnStarted { turn }` is the only event carrying `started_at`. A fold that begins after a pruned `TurnStarted` therefore cannot reconstruct the turn. That is the reason this milestone uses the checkpoint table rather than a longer event fold.
- `write_checkpoint` and `load_checkpoint_at_or_before` have test callers only (`tests/projection_replay/storage.inc`, `failpoint.inc`, `retention.inc`); no production path calls either.
- `RetentionPolicy::maintenance_tick` (`crates/codegg-core/src/projection_replay/retention.rs`) compares `events_since_checkpoint` with `checkpoint_event_interval` and then **increments `MaintenanceReport::checkpoints_written` without writing a checkpoint**. `tests/projection_replay/retention.inc::checkpoint_written_when_interval_reached` asserts `report.checkpoints_written > 0` and never reads a row, so the test's own name promises evidence its body cannot produce. `checkpoint_byte_interval` and `checkpoint_min_interval_ms` are read nowhere.
- The P001 reader takes the `read_only_durable_session_projection_event_without_checkpoint` branch when no row exists and records `checkpoint_snapshot_fields.generated_at_ms = None`. Its `checkpoint_snapshot` branch requires `protocol_version`, `event_seq`, `generated_at_ms` and `primary_session_id` in the JSON, requires `checkpoint_seq == latest_checkpoint_seq`, and requires the checkpoint's `projection_version` to equal the snapshot's `protocol_version`.
- Named but out of scope: `ProjectionReplayService::resume` takes `_include_snapshot: bool` and ignores it, every `ResumeOutcome::Resync` construction passes `snapshot: None`, and `ProjectionReplayBatch::snapshot` is `None` on both the `Replayed` and `Empty` arms. `crates/codegg-tui/src/commands/primary_projection.rs::after_event` calls `start_subscription` on `ResyncRequested`, so the TUI's resync path is a fresh subscribe and the subscribe snapshot is the path this milestone fixes.

## 4. Invariants that must not regress

- A checkpoint is written only after the event it covers is durable, and its `checkpoint_seq` never exceeds the stream's high water.
- `projection_stream.latest_checkpoint_seq` equals the newest row's `checkpoint_seq` after every write.
- The seeding read may add turn history; it may not contradict `primary_session`, the shell runs, the tool contracts or the subagents the builder already produced.
- The seed is bounded: one checkpoint row plus at most `MAX_REPLAY_EVENTS` events and `MAX_REPLAY_BYTES` bytes after it.
- No database read is added to any TUI render path.
- No report field may claim work that did not happen. A counter that cannot be made true is removed with its assertion retargeted, never left asserting itself.
- A gap in the durable history is reported as a bounded diagnostic. A turn is never fabricated from a completion event whose start is missing.
- An older daemon's stream has no checkpoint and keeps today's behaviour exactly.

## 5. Scope

### In scope

- the checkpoint producer at a terminal turn;
- seeding `active_turn`, `recent_turns`, `event_seq` and `generated_at_ms` in `projection_snapshot_for_session`, followed by a bounded reduce-forward;
- the maintenance report's `checkpoints_written` and the two unused policy fields;
- one isolated lane and the P001 reader's `checkpoint_snapshot` branch.

### Explicitly out of scope

- the resync bundle and `_include_snapshot` — named in §3, not fixed here;
- any protocol, DTO, schema or migration change;
- any new configuration key;
- any TUI change: none should be needed;
- the P001 receipt script's output format.

## 6. Required production changes

### Core/domain

- `src/core/daemon_refresh.rs::projection_snapshot_for_session` seeds from the newest checkpoint at or below the stream's high water and reduces forward the events in `(checkpoint_seq, high_water]`.

### Storage and migrations

- No migration. The writer uses the existing `write_checkpoint`, which already updates `latest_checkpoint_seq`.

### Protocol and DTOs

- None. `snapshot_json` gains no key the reader does not already require.

### Runtime and concurrency

- The producer runs after the terminal projection event for a turn is durable, at most once per terminal transition.
- `RetentionPolicy::maintenance_tick` reports only the checkpoints it writes, and the two unused interval fields are either wired into that decision or deleted with the doc comment that named them.

### Frontend or operator surface

- None.

### Security and authorization

- None. The snapshot already leaves the daemon on the existing subscription; the checkpoint row is daemon-local.

### Documentation and static guards

- `architecture/projection.md`'s checkpoint paragraph must describe the writer and the seed if it makes a claim about either.
- No guard is added; the tests in §10 are the evidence.

## 7. Ordered work packages

### Work package A — The producer

Intent: make a terminal turn leave one durable checkpoint for its session stream.

Required changes:

- Choose the site by its ability to produce a valid snapshot, not by convenience. The daemon's turn-terminal path can build the snapshot it already knows how to build; the publication seam has the envelope and the seq but no materialised snapshot, and is the fallback only.
- Write once per terminal transition, with `projection_version` from the stream descriptor and `checkpoint_seq` equal to the terminal envelope's `event_seq`.
- Do not write per delta or per message.

Acceptance evidence:

- a test that a completed turn leaves exactly one `projection_checkpoint` row for the session stream, with `checkpoint_seq == projection_stream.latest_checkpoint_seq`;
- the row's `snapshot_json` carries `protocol_version`, `event_seq` equal to the terminal event's seq, a non-null `generated_at_ms` and the session's `primary_session_id`.

### Work package B — The seeding read

Intent: a snapshot built after completion carries the completed turn.

Required changes:

- Resolve the stream with `ProjectionReplayStore::lookup_session_stream`; read `high_water_seq`, `retention_floor_seq` and `latest_checkpoint_seq` from the descriptor.
- Load `load_checkpoint_at_or_before(stream_id, high_water_seq)`, deserialise `snapshot_json`, and copy `active_turn`, `recent_turns`, `event_seq` and `generated_at_ms` into the builder's snapshot.
- Reduce forward the events in `(checkpoint_seq, high_water]` with `ProjectionReducer::apply_all`, bounded by the existing replay caps (`MAX_REPLAY_EVENTS` and `MAX_REPLAY_BYTES`, `pub const` in `crates/codegg-core/src/projection_replay/service.rs` and re-exported from `crates/codegg-protocol/src/projection/replay.rs`). Do not invent a new bound.
- If `checkpoint_seq < retention_floor_seq` and events after the checkpoint are missing, push one bounded `history_gap` diagnostic naming the gap; do not invent a turn and do not fail the attach.
- If no row exists, change nothing: today's behaviour is the fallback.

Acceptance evidence:

- a test that a session whose turn completed before the attach yields `recent_turns.front()` with `TurnStatus::Completed`, the recorded usage and `updated_at == completed_at`, and `active_turn == None`;
- a test that a stream with no checkpoint yields an empty `recent_turns` and no diagnostic;
- a test that a checkpoint older than the retention floor with pruned events yields one `history_gap` diagnostic and no fabricated turn.

### Work package C — The report that reports nothing

Intent: `MaintenanceReport::checkpoints_written` equals the checkpoints the tick wrote.

Required changes:

- If the producer lives outside the tick, the tick reports `0`; keep the field only if something reads it, and retarget `checkpoint_written_when_interval_reached` at the producer's own evidence.
- If the tick writes, the counter reflects its writes.
- Either way the test must read a checkpoint row, not only the counter: a test named "checkpoint written" that cannot see a row is the defect this package removes.
- Decide `checkpoint_byte_interval` and `checkpoint_min_interval_ms`: wire them into the interval decision, or delete them with the doc comment that named them. Do not leave two fields that read like policy and act like comments.

Acceptance evidence:

- the retention test asserts a row after a reported write, or asserts `0` and an unchanged row count when the tick writes nothing;
- no unused-field read remains in `RetentionPolicy` without a stated reason.

### Work package D — The lane and the reader

Intent: P001's criterion 1 live half and construction criterion 2 both flip on measured evidence.

Required changes:

- Run the isolated lane so the turn completes before the attach, then run `scripts/codegg_p001_session_frame.py`.
- The receipt must take the `checkpoint_snapshot` branch and record a non-null `generated_at_ms`.

Acceptance evidence:

- the receipt JSON names the `checkpoint_snapshot` branch, `latest_checkpoint_seq` and the snapshot's `snapshot_bytes`;
- frames at 150×45 and 240×45 paint `LAST TURN` and `SPEED (TURN)`.

## 8. Failure, cancellation, restart, and contention semantics

- **Duplicate terminal event.** A second write at the same `checkpoint_seq` must not duplicate a row. Read the table's identity first; if it has no uniqueness on `(stream_id, checkpoint_seq)`, stop and report rather than adding a migration in this milestone.
- **Restart between event durability and the checkpoint write.** The next terminal turn writes a checkpoint; until then the reader takes the no-checkpoint fallback, which is today's behaviour. No repair loop is added.
- **Retention prunes the checkpoint.** The reader falls back; if events are also gone, one `history_gap` diagnostic is the whole answer.
- **Version drift.** A checkpoint whose `projection_version` differs from the stream's is skipped with one diagnostic; the P001 script already refuses the mismatch on its own path.
- **Concurrent attaches.** Both reads are read-only and independent; no lock is added.
- **Cancellation mid-write.** The write is one statement pair; a crash between them leaves an orphan row, which the seq check on read makes harmless.

## 9. Compatibility and migration

No schema change, no wire change, no configuration change, no migration. A stream written by an older daemon has no checkpoint row, and the reader's behaviour for that stream is exactly today's. An older client ignores fields it does not read. The checkpoint's `snapshot_json` is read only by the daemon and by the P001 script, and both already require the same four keys.

## 10. Required tests

### Focused unit tests

- the producer writes one row per terminal turn, with the keys and seq above;
- the seed copies the turn, the event seq and `generated_at_ms`;
- the reduce-forward applies a terminal event that landed after the checkpoint;
- the gap produces one diagnostic and no turn;
- the no-checkpoint path is unchanged.

### Integration tests

- `cargo test -p codegg --test projection_replay -- retention`, with the retargeted assertion;
- a daemon-level test that `projection_snapshot_for_session` carries the completed turn.

### Restart and recovery tests

- a closed and reopened pool still serves the checkpoint, and the reader's snapshot is identical.

### Contention and cancellation tests

- two concurrent snapshot builds over one stream agree on `event_seq` and `recent_turns`.

### Security and negative tests

- a checkpoint whose `primary_session_id` differs from the requested session is refused, not merged.

### Migration and compatibility tests

- a stream with no checkpoint and a stream whose checkpoint predates the retention floor, both asserted above.

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib --locked projection_replay
CARGO_BUILD_JOBS=2 cargo test -p codegg --test projection_replay --locked -- retention
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked core::daemon
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked turn_completed_projection_envelope_populates_session_vitals
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/projection.md` — the checkpoint sentence, if it states who writes one.
- `plans/closure/closure-evidence-completion-corrective/003-status.md` — a dated block when the lane lands, quoting the criteria rows it changes.
- `plans/registry.md` — the E003 row's condition, in the same pass.

No `docs/` change: no command, flag or configuration key is added.

## 13. Acceptance criteria

1. A completed turn leaves a `projection_checkpoint` row whose `checkpoint_seq` equals the stream's `latest_checkpoint_seq`.
2. A snapshot built after completion carries the completed turn in `recent_turns` and no `active_turn`.
3. The P001 receipt takes the `checkpoint_snapshot` branch and records a non-null `generated_at_ms`.
4. Two frames at 150×45 and 240×45 paint `LAST TURN` and `SPEED (TURN)`.
5. `MaintenanceReport::checkpoints_written` equals the rows the tick wrote, asserted by a test that reads a row.
6. The focused suites and both test guards exit 0.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- the checkpoint table has no uniqueness on `(stream_id, checkpoint_seq)` and a second write at the same seq duplicates a row;
- the only viable producer site cannot build a snapshot without taking on the resync bundle or a protocol change;
- the seed would require a database read on a TUI render path;
- a required assertion cannot be written without a new store accessor — add the accessor, never assert a log line instead;
- the retention change would delete a policy field another surface reads.

## 15. Closure evidence required

- the commands and their results from §11;
- the checkpoint row's `checkpoint_seq`, `snapshot_bytes` and JSON keys;
- the P001 receipt JSON with its branch name and `generated_at_ms`;
- two frames at the two widths;
- a dated block in `003-status.md` moving criterion 1's live half and criterion 2 to Met, with the registry row carrying the same words in the same pass.

## 16. Handoff notes

- `projection_snapshot_for_session` is **defined** in `src/core/daemon_refresh.rs` and only **called** from `src/core/daemon_projection.rs`. Two closure records cite the wrong file; E011 corrects them. Do not copy the old citation.
- The resolver is `self.projection_seam` → `service()` → `store()`; `lookup_session_stream` returns the descriptor with the three seqs this plan needs.
- The P001 script refuses a checkpoint whose seq differs from `latest_checkpoint_seq` and whose `projection_version` differs from the snapshot's `protocol_version`. Both refusals are correct; do not relax them.
- `maintenance_tick` currently loads every event with `usize::MAX` and `u64::MAX`. Do not add a second unbounded read; the seeding read is bounded by the replay caps.
- The receipts tree is 302 MB across three run directories. Any guard that copies the tree is slow for that reason; E011 measures it and forbids deletion of a cited path.
