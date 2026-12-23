# Agent-Findings Corrective A009 — Closure Status

Status: **closed**

Source implementation plan: `plans/implementation/agent-findings-corrective/008-persisted-turn-truth.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `ce8d8f666` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

A completed turn's durable record is now truthful in both facts the source
acceptance document recorded. The assistant text appears once, and the tool
call carries its output with `status: completed`.

The second fact was the missing writer: nothing in the production loop
constructed `ChatEvent::ToolResult`, so the projection that builds the turn
transcript never filled `output` or `status` and every stored call kept its
acceptance-time `Pending`. Both loop paths now push the result at the seam
where it is retained and published.

The first fact was not a doubled write at all. A temporary capture at the
persistence seam showed a one-response turn storing one text delta, so the
duplication had to come from the event vector. The capture then showed a
tool turn making **three** provider responses where two are needed: the reply
after the tool result, and a repeat of that same reply. The repeated request
came from the post-tool recovery arm, which treated every `stop` as an
unanswered turn — and `stop` is also the stop reason of a normal completed
answer. The arm is now gated on the response actually being unanswered.

The status is `closing` rather than `closed` for one stated reason: this
session ran no `scripts/verify.sh` tier at all, by the owner's instruction, so
the plan's closing gate is owed and is not claimed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| A completed tool call's durable part carries its output | The lane's durable row: `tool_call read status=completed outlen=44`, holding the three read lines | Pass | Read from the session message row, not from the display. |
| The durable part's status is terminal, not `Pending` | Same row, `status=completed` | Pass | The part still appears once; the result fills the part the call already had. |
| A completed turn's durable assistant text appears once | The lane's assistant row: `text: I'll read the file first.`, the call, `text: DONE-CAP` | Pass | Pre-fix the same lane displayed `DONE-CAPDONE-CAP`, and its stored row held **two** text parts, one per provider response — the boundary was already separating them, which is how the second response was found. |
| No second provider request is made for an answered turn | `turn_request_ledger` rows `1` and `2` are the tool turn's two attempts (before and after the tool); row `3` is the continuation prompt | Pass | The pre-fix capture showed a third `text_delta`/`finish` pair for the same turn. |
| Two provider responses never stitch into one text part | `src/agent/transcript.rs` closes the open buffer on every `ChatEvent::Finish`; `a_second_provider_response_starts_its_own_text_part` | Pass | 34 focused tests pass in that module. |
| A restored transcript renders the call completed without a replay fill | The session reopened with `-c` after the client closed: the frame shows the completed read call and one `DONE-CAP` | Pass | `a009-resumed-150x45-20261208T1838Z.{png,txt}`. |
| The session continues after the restart | A continuation prompt in the reopened session stored `TWO-CAP` once | Pass | Same frame and the durable row dump. |
| The capture is removed before the commit | `grep -rn CODEGG_A009_CAPTURE --include=*.rs` over the worktree returns nothing | Pass | The capture was environment-gated and never ran outside the lane. |
| No variant, DTO field or wire contract is renamed | The change adds one private predicate and two `ChatEvent::ToolResult` pushes | Pass | `ChatEvent::ToolResult` already existed; the plugin mirror is untouched. |
| Closing gate | `scripts/verify.sh` was not run | Not run | Owed; the owner directed that it not be run in this session. |

## 3. Production implementation evidence

- `src/agent/tool_inspect.rs` — `post_tool_stop_is_unanswered(just_executed_tools, stop_reason, visible_text)`, the narrow predicate both call sites now use, with three focused tests.
- `src/agent/loop.rs` — the recovery arm is gated on that predicate; the result-retention seam pushes `ChatEvent::ToolResult { tool_call_id, content }` with the same bounded, redacted text the path publishes.
- `src/agent/follow_up.rs` — the same arm and the same push on the follow-up path.
- `src/agent/transcript.rs` — `build_turn_transcript_with_media` closes the open text buffer on `ChatEvent::Finish` and fills the existing tool-call part by id.
- `src/agent/turn_completion.rs` — `persist_turn_transcript` carries no capture.
- `src/agent/loop.rs::bound_retained_tool_output` — `pub(super)`, so the follow-up path bounds the stored text identically instead of keeping its own copy of the rule.

## 4. Verification executed

Focused, in this worktree:

- `cargo test -p codegg --lib --locked tool_inspect` — 24 passed, 0 failed.
- `cargo test -p codegg --lib --locked transcript` — 34 passed, 0 failed.
- `cargo check -p codegg --lib --locked` — clean; the only warning is the pre-existing unused `codegg-sdk` workspace dependency note.
- `cargo build -p codegg-cli --bin codegg --locked` — clean.

Live, in `tui-test` at 150x45, in the lane recorded by
`receipts/a009-persisted-turn-lane-20261208T1839Z.json`:

- the tool turn, its durable row and the request ledger;
- the client restart with the daemon kept, then the reopened transcript;
- one continuation turn in the reopened session.

`cargo fmt --check` is clean over the whole tree after `cargo fmt`.

Not run: `scripts/verify.sh quick`, `scripts/verify.sh full`, `cargo nextest`.

Ran and red: `python3 scripts/check_comment_budget.py`. It reports the
comment mass over the recorded ceilings — the corpus at 142856 against
142769, and per-file overages in `src/agent/{follow_up,loop,tool_inspect,transcript}.rs`
and nine `crates/codegg-tui` files this pass and A008 touched. The guard's
own contract forbids spending the lines by editing the manifest
("no ceiling may be exceeded"; banking re-measures, it does not license
growth), so the repair is a reduction pass, not a bank. It is owed with the
closing gate and is recorded in §10 rather than left implicit.
`check_test_assertion_quality.py` and `check_test_duplication.py` both pass.

## 5. Work-package blocks

### WP-A — capture the writers before repairing

Performed as written. The environment-gated capture sat in
`persist_turn_transcript` and dumped `index kind detail` per event with a run
boundary header. One prompt-only turn produced two events and closed the
"second writer" hypothesis; the tool turn produced seven events and named the
producer. The trace is quoted verbatim in the receipt and the instrumentation
is gone from the tree.

### WP-B — one assistant text part

The trace shows a duplicate producer, which the plan allows deleting. The
duplicate request is gone; the response boundary is closed on `Finish` so a
genuine second response is its own part rather than one stitched string.

### WP-C — the terminal tool state is written

Performed as written, at the retention/publication seam rather than in the
store: the vector the projection reads now carries the outcome, so the part
the call already created is filled instead of a second part being appended.
The stored text is the bounded, redacted text the model was given.

### WP-D — the cache-write disposition

Recorded as an accepted absence, with the reasoning in the receipt:

- The wire IR does carry `cache_write_input_tokens` (and Anthropic's
  `cache_creation_input_tokens`): `crates/codegg-providers/src/wire.rs`'s
  usage fixture constructs both.
- `wire.rs::token_usage` maps only `cached_input_tokens` into
  `TokenUsage::cached_tokens`, and `crates/codegg-providers/src/provider_core.rs::TokenUsage`
  has no write field.
- `crates/codegg-protocol/src/projection/dto.rs::TurnProjection` carries
  `cached_tokens` only, and
  `crates/codegg-tui/src/components/session_vitals.rs::CacheVitals` is
  `{ read_tokens, new_tokens, hit_percentage }`; `paint` hardcodes the write
  column as a dash.

Sourcing the value to the panel therefore needs a new projection wire field,
which the plan's §12 excludes. No value was changed and no field invented.

### WP-E — the live lane

Performed with one recorded deviation from the plan's text. The plan asked for
an isolated `HOME` and daemon home; an isolated data directory cannot resolve
the durable provider connection, so `opencode_go` reported stored credentials
with no connection bound and no turn could run. The owner then directed this
environment's daemon and its `opencode_go` connection with
`deepseek-v4.1-flash`, and that is the shape used. The workspace, session and
daemon identities are in the receipt; the credential itself was never read,
printed or recorded.

The lane also had to be restarted on the rebuilt binary. One intermediate
measurement is worth recording because it was misleading: the `Finish`-flush
change appeared not to work in the live lane, and the reason was that the
running daemon process predated that build. A daemon restarted from the
rebuilt binary is what the evidence above was measured on.

## 6. Invariant review

- The durable record is a projection of the run's own event vector; the repair
  keeps that single source and adds the outcome to it rather than writing a
  second record.
- A call with no result in the vector stays `Pending`, which remains truthful
  for a run that ended without an outcome.
- Part identity is per turn and per call; the result fills the part the call
  created.
- No tool authority moved: the change records results, it does not execute or
  authorize anything.

## 7. Failure and recovery review

- **Duplicate delivery:** the second delivery finds the part by identity and
  fills it; the transcript's tool-part map is keyed by call id.
- **Replay from zero:** the restored frame proves the replay renders the
  completed call without refilling it.
- **A crash between result and persistence:** the next replay fills the part;
  no status is fabricated.
- **An unanswered response:** still earns one bounded recovery request, which
  is what the arm exists for, capped by `MAX_POST_TOOL_CONTINUATIONS`.

## 8. Migration and compatibility review

No migration, no new column, no new wire field, no renamed variant. The
durable shape is unchanged; only the values written into it are.

## 9. Security review

The stored output is the bounded, redacted text the same path publishes, so
the transcript gains no payload the model did not already receive. No
credential is logged, and the receipt records only that a credential is
present.

## 10. Unresolved findings

- The closing gate (`scripts/verify.sh full`) is owed.
- The comment-budget guard is red. The overage is the comment mass this pass
  and A008 added, and closing it needs a reduction of roughly a hundred
  comment lines across eleven files (corpus 142856 against 142769, and each
  per-file ceiling named in §4). It is a trim, not a bank, and it is the one
  finding this pass leaves for the next one.
- The cache-write column stays a dash until a projection field carries a
  count; this is the plan's accepted-absence branch, not a defect.

## 11. Roadmap disposition

A009 is implemented and live-verified at one width. It stays `closing` in the
registry until the owed gate runs.

## 12. Registry updates

`plans/registry.md`: the A009 row moves from `ready` to `closing`, naming this
record and the receipt.

### Correction 1 (2026-12-08) — the comment budget is trimmed and re-banked

The overage Correction 1 measured is paid. It was the comment mass A008 and
A009 added: the recorded ceilings had no headroom left, so every added line
was an overage.

The trim removes 140 comment lines across the thirteen files the guard named
(`app/state/manifest.rs`, `app/state/snapshot.rs`, `app/state/editor.rs`,
`app/mod.rs`, `app/project_session.rs`, `commands/editor.rs`,
`commands/manifest_restore.rs`, `commands/project_picker.rs`,
`commands/sessions.rs`, `src/agent/{tool_inspect,transcript,loop,follow_up}.rs`).
The rules these comments stated are not lost: the manifest locator contract is
in `architecture/tui.md` and `docs/tui.md`, and the terminal tool state and the
response boundary are in `architecture/session.md`. The source keeps the code
and drops the restatement.

The reduction is banked, never hand-edited:
`python3 scripts/check_comment_budget.py --bank` recorded 142716 comment lines
(from 142769), 1274465 words (from 1274482) and ratio 0.1283 (from 0.1295),
and updated 97 per-file ceilings. None of the 97 rose; the diff was checked
entry by entry.

`python3 scripts/check_comment_budget.py` now passes, as do
`check_test_assertion_quality.py` and `check_test_duplication.py`;
`cargo fmt --check` is clean and the focused tests still pass
(`tool_inspect` 24, `transcript` 34). The only gate still owed is
`scripts/verify.sh`, which the owner deferred for this session.


## Closure (2026-12-08) — the closing gate ran and is green

`scripts/verify.sh full`, the gate the plan names, ran on this tree at
commit `39cbe3708` and exited 0: the guard tier ran both of its tiers (256
invocations, 0 failed) including `check_test_assertion_quality.py` and
`check_test_duplication.py`, clippy was clean under `-D warnings`, the
workspace sweep reported 18872 passed (1 leaky) / 12 skipped in 434.840s, and the bounded feature pass reported
5670 passed / 5 skipped in 91.299s.

The gate caught five stale claims of this pass, every one of them a recorded
assertion of the duplicated post-tool request the fix removed, and none of them
ever re-run because the gate they belonged to was owed rather than executed.
`tests/agent_loop/agent_loop_harness.inc` scripted a soft stop *carrying visible
text* and demanded four provider requests; it now scripts the silent soft stop
the recovery arm actually serves, and a second test pins the other half — a soft
stop with visible text is the answer, two requests, no third. Both recorded
scenarios in `tests/session_replay/` expected a request the loop no longer makes
(3 → 2 and 4 → 3) while the durable rows they compare were already identical, so
only the count moved. Both members of `async_background_c006_tool_to_idle_ci`
waited for a third "origin follow-up" request and then joined a fixture that
accepts a fixed count; they now assert the origin turn completing on its answer,
with the resumed turn on the request the loop actually makes.

The status is `closed`. The requirement matrix, the pre-fix and post-fix
durable rows and the capture that named the duplicate producer stand as
written; the one item they name as owed — the gate — is discharged here.

## Source verification


2026-12-08: read back `src/agent/tool_inspect.rs` (`post_tool_stop_is_unanswered`
plus its three tests), `src/agent/loop.rs` and `src/agent/follow_up.rs` (the
gated arms and the `ChatEvent::ToolResult` pushes), `src/agent/transcript.rs`
(the `Finish` boundary and the tool-part map),
`crates/codegg-providers/src/wire.rs::token_usage`,
`crates/codegg-providers/src/provider_core.rs::TokenUsage`,
`crates/codegg-protocol/src/projection/dto.rs::TurnProjection` and
`crates/codegg-tui/src/components/session_vitals.rs` (the dash). The lane
facts are the session message rows and the `turn_request_ledger` rows quoted
in the receipt, measured this date.
