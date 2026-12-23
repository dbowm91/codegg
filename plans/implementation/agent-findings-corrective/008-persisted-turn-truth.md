# The persisted turn record is truthful (A009)

Status: **closed**. Implemented and observed in a live lane at 150×45 on this environment's daemon and its `opencode_go` connection (`deepseek-v4.1-flash`); closing full gate green on `39cbe3708`. See `plans/closure/agent-findings-corrective/008-status.md`.
Repository baseline: `ab490ee0d` on `feat/auto-20261128-eff72923`.

Source record: the owner's acceptance document
`/Users/davidbowman/projects/screenshots/current_issues.md`. A005's
WP-D lane recorded two persistence facts and the closure record carried them,
not repaired: the persisted assistant text is doubled (`LANE-OKLANE-OK`
for a `LANE-OK` reply), and the persisted tool call carries
`output: null` with `status: pending` for a call that completed.

Prior passes: A005
(`plans/implementation/agent-findings-corrective/004-provential-surface-corrections.md`)
repaired the **client** transcript writer that duplicated a restored
tool-call id. This pass owns the **daemon persistence** side and must not
reopen the client repair.

Applicable contracts: `architecture/session.md` (the durable session
record and the tool-call events), `architecture/tool.md` (tool result and
status), and `architecture/projection.md` (what a frontend receives).

## 0. What this pass covers

| Origin | Claim | State on this tree |
|---|---|---|
| WP-D receipt `wpd-restored-session-lane-20261208T022255Z.json` | the persisted assistant text is doubled | reproducing; recorded, not repaired |
| the same receipt | a completed tool call persists with `output: null` and `status: pending` | reproducing; recorded, not repaired |
| the panel's `CACHE` row | the `write` value reads `–` | a recorded absence, not a broken readout; this pass dispositions it |

## 1. Adjudication

The two persistence facts are observed in the same lane that proved the
restored session continues, so they are not a replay artifact of a failed
turn. The durable part shape is
`crates/codegg-core/src/session/message.rs::PartData`:
`PartData::ToolCall { id, name, input, output, status }`, with
`ToolStatus`. The session event store is
`crates/codegg-core/src/session/store.rs` (`append`,
`append_batch`, `append_idempotent`, `upsert`,
`append_in_tx`) over `crates/codegg-core/src/session/events.rs`. The terminal
event is `SessionEvent::ToolCallFinished`, paired with
`SessionEvent::ToolCallStarted`; `architecture/session.md` documents both and
the `ToolStatus` they carry. The writer that appends the assistant text twice
and the writer that leaves the terminal tool state behind are **not named** by
the existing evidence.
This pass captures them before changing either.

## 2. Objective

A completed turn's durable record carries one copy of the assistant text and
one tool-call part whose terminal status and output are written on completion;
a restored transcript renders the call as completed without a replay filling
it in. The cache-write readout is either sourced or recorded as an accepted
absence.

## 3. Invariants that must not regress

- A tool-call id is unique and appears in one part.
- One writer owns one part; a duplicate delivery does not append a second
  copy.
- The storage-to-DTO conversions stay one-to-one.
- Replay from the event stream does not append; it fills or updates.
- No usage value is fabricated. A field the wire does not carry stays absent.
- A005's `add_tool_call` repair is untouched.
- No new comment-budget ceiling, no weakened guard, no removed or narrowed
  test.

## 4. Scope

### In scope

- The durable writer for assistant text and terminal tool-call parts.
- The cache-write disposition.
- Focused tests, one instrumented capture, one live lane and the closure
  evidence.

### Explicitly out of scope

- The client transcript writer A005 repaired.
- A new wire field, provider capability or protocol version.
- A schema migration unless an additive column is unavoidable, and then only
  with an explicit plan amendment.
- The A005 observations' UI presentation.

## 5. Work packages

### WP-A — capture the writers before repairing

Add a temporary, environment-gated capture at the daemon persistence seam:
every append or update of an assistant text part and of a tool-call part for
one turn, with the part identity, the writer and the event sequence. Run one
turn with the WP-D lane shape and record the trace. Remove the instrumentation
before the commit.

Acceptance evidence: a trace that names the two text writers and the missing
terminal update, or that proves one of the two observations is a read-side
artifact.

### WP-B — one assistant text part

Make the assistant text write idempotent by part identity, or delete the
second writer if the trace shows a duplicate producer. A repeated event or a
replay must not append a second copy.

Acceptance evidence: a test that applies the same completion twice and reads
one text part; a live lane whose durable row reads `LANE-OK` once.

### WP-C — the terminal tool state is written

On `SessionEvent::ToolCallFinished`, update the existing tool-call part's
`output` and `status` in the durable record. Do not append a second part.
Respect the existing output bound and truncation contract.

Acceptance evidence: a completed turn's row carries the call's output and
`status: completed`; a restored transcript renders it completed without
a replay; the call id still appears once.

### WP-D — the cache-write disposition

Determine whether the wire or the projection carries a cache-write token
count. If it does, plumb it to
`crates/codegg-tui/src/components/session_vitals.rs::CacheVitals` and
assert the row. If it does not, record the absence in the closure record and
keep `–`; change no value and invent no field.

Acceptance evidence: either a test that renders a supplied count, or a dated
closure block naming the wire field that does not exist.

### WP-E — the live lane

Run the WP-D lane shape in an isolated HOME and daemon home under
`/private/tmp`: one turn, close the client, keep the daemon, reopen, continue.
Query the durable rows for the assistant text and the tool call.
Capture the restored transcript.

Acceptance evidence: the row dump, the frame and a receipt that records the
clean instrumentation removal.

## 6. Failure, restart and contention semantics

- **Duplicate event delivery:** the second delivery finds the part by identity
  and updates it; it does not append.
- **Replay from zero:** the replay fills the restored part, as A005 proved;
  it does not create a second part.
- **Crash between the tool result and the durable update:** the next replay
  fills the part; the row is not left with a fabricated status.
- **Two turns in one session:** part identity is per turn and per call; the
  second turn does not see the first turn's pending state.
- **A tool that never completes:** its part stays pending, which is truthful.

## 7. Compatibility and migration

The repair writes the fields the shape already carries; no new DTO is needed.
If the durable store needs an additive column, the plan is amended before the
migration and `STORAGE_LAYOUT_VERSION` is raised in the same change. A
reader that predates the repair sees the same shape, with a completed status
instead of a pending one.

## 8. Required tests

### Focused unit tests

- Idempotent assistant text append by part identity.
- Terminal tool-call update on completion.
- A duplicate completion leaves one part and one output.
- `CacheVitals` renders a supplied cache-write count, or the absence
  test if no field exists.

### Integration tests

- One completed turn's durable rows: one text part, one completed tool call
  with output.
- A restored transcript renders the completed call without a replay.

### Restart and recovery tests

- The WP-E lane's restart and continuation.
- A replay after a restart does not duplicate the text.

### Contention tests

- Two completions delivered concurrently update one part and do not append
  twice.

## 9. Required verification

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --locked
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked
CARGO_BUILD_JOBS=2 cargo test -p codegg --test core_daemon --locked
cargo fmt --check
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
scripts/verify.sh quick
```

`scripts/verify.sh full` on the closing commit.

## 10. Documentation updates

- `architecture/session.md` if it states when a tool part becomes
  terminal.
- `architecture/projection.md` if the restored projection's source is
  described.
- The closure record's cache-write disposition.

## 11. Acceptance criteria

- A completed turn's durable assistant text appears once.
- A completed tool call's durable part carries its output and a completed
  status.
- A restored transcript renders the call as completed with no replay fill.
- The cache-write row is either sourced or recorded as an accepted absence.
- No existing variant, DTO field or wire contract is renamed.
- `scripts/verify.sh full` is green on the closing commit.

## 12. Stop conditions

The agent must stop and report rather than improvise when:

- the capture shows the store is already correct and the receipt is stale;
- the duplication is produced only by the client path A005 repaired;
- the repair needs a non-additive migration or a new wire field;
- the cache-write value cannot be sourced without a provider change;
- the lane needs a credential the environment does not have.

## 13. Closure evidence required

- Dated work-package blocks in
  `plans/closure/agent-findings-corrective/008-status.md`.
- The capture trace and its removal.
- The durable row dump and the restored frame.
- The tests and the full-gate result.
- The registry row moved through `active`, `closing` and
  `closed`.

## 14. Handoff notes

- The WP-D receipt is the baseline evidence, not a repro script: it records
  the observation, not the writer. Capture first.
- `PartData::ToolCall` already carries `output` and
  `status`; the defect is that the terminal write does not reach the
  row, not that the shape is missing.
- The cache-write row is the one place where "change nothing" is an acceptable
  outcome, and it must be recorded as such.
