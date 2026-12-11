# Sessionless IDE surface corrective Milestone S005 — An action-created session stays unlisted

Status: implemented — closed by `plans/closure/sessionless-ide-surface-corrective/005-status.md`
Repository baseline: `ad20cdd04` on `feat/auto-20261128-eff72923` (2026-12-11)

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I1), §7 and §12
Long-term requirements: `plans/000-long-term-specification.md`, `plans/001-terminology-and-domain-model.md`
Applicable ADRs: `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted) — §4 rule 4 is the
rule this milestone implements; §7 constrains how it may be implemented
Source milestone and record: `plans/implementation/sessionless-ide-surface-corrective/001-no-action-waits-for-a-session.md`;
`plans/closure/sessionless-ide-surface-corrective/001-status.md` finding **F1**
Primary class: invariant

## 1. Objective (one bounded outcome)

A session the on-demand seam created is reachable by the window that holds it and **absent from every
session list** until it holds a turn, a queue entry, a goal or a share. A session the user explicitly
created is listed exactly as today.

That is the whole milestone. The seam, the converted sites, the guard and the daemon's refusals are not
touched except where recording a create's origin requires it.

## 2. Why this milestone is ready

- S001's conversion is complete and closed to evidence; F1 is its only unclosed finding, and it is a
  missing implementation rather than an unsettled decision.
- ADR-0085 already decides the rule (§4 rule 4) and its implementation constraint (§7). This plan
  implements a decision, it does not make one.
- The mechanism exists: `session` is migrated in `crates/codegg-core/src/session/schema.rs` through
  `migration_version`, the store owns every list query, and `CoreRequest::SessionCreate` is already the
  single create path the seam calls.
- No interface dependency is outstanding: the seam landed at `a45b2501c` and its origin is the only new
  input this plan needs.

## 3. Current implementation evidence

- `crates/codegg-tui/src/commands/session_seam.rs` `with_session` arms `CoreRequest::SessionCreate` for
  the active project and drains a `DeferredAction` queue when the create completes.
- `CoreRequest::SessionCreate` in `crates/codegg-protocol/src/core.rs` carries `directory`, `title`,
  `project_id` and `workspace_id`. Nothing says who asked for the session or why.
- `crates/codegg-core/src/session/store.rs` inserts a session row and has no origin column to fill; the
  project list, the recent list, search and the archived list filter on `time_archived` and
  `time_deleted` only.
- `crates/codegg-tui/src/commands/sessions.rs` renders the `/sessions` dialog from that list and shows a
  per-session message count, so an empty row is not merely present — it is labelled `0msgs`.
- The live evidence is `plans/closure/sessionless-ide-surface-corrective/receipts/s001-sessions-list.svg`:
  `/queue` on a sessionless view bound a session through the seam, the queue box said "no prompts
  queued", and `/sessions` listed the result as `▸Untitled 0msgs`.

### Why S001's verification did not catch it

Three reasons, all of them structural rather than careless:

1. **The guard cannot see it.** `scripts/check_no_session_named_refusals.py` reads Rust source for
   refusal strings. The listing rule is not a string; a session appearing in a list has no source line
   that names it.
2. **The tests assert the action, not the aftermath.** Every seam test ends when the action has run.
   No test asked what a later list would show, because the plan's §13 acceptance criteria named the
   actions and the picker, not the list.
3. **The rule was inherited by assumption.** It is stated in ADR-0085 §4 rule 4 and restated as plan
   001 §4's third invariant, but none of plan 001's work packages A–F claimed it. An invariant that no
   work package owns is a claim, not a task.

## 4. Invariants that must not regress

- **A session that holds content is always listed** (ADR-0085 §7). The rule may never be implemented
  by deleting or hiding rows.
- **An explicit session is unaffected.** `/new`, a resumed session and every existing row keep the
  behaviour they have today, including a `/new` session that holds nothing yet.
- **A bound-but-empty session stays reachable for its own window.** Attach, load and messages-load by
  id must keep working for a session the list does not show.
- **No session-named refusal may be introduced.** Hiding a row is not permission to answer "no active
  session" anywhere, and the guard must keep reporting zero sites.
- **The seam's creation stays daemon-owned.** The frontend may say *why* it is asking; it may not mint
  an id.

## 5. Scope

**In:** one additive protocol field carrying the create's origin; one durable column with a migration;
the store's list predicate; the seam setting the origin; the launch's initial-session selection if it
reads a list; the tests and the live receipt; `architecture/session.md` and the `session-storage` skill.

**Out:** reclaiming, deleting or garbage-collecting empty sessions (the ADR accepts the durable state;
only its visibility is in scope); making the seam lazy instead of eager (ADR-0085 rejected the
ephemeral-session option, and re-deciding that is not this plan's business); changing `/new`; the
desktop's display copy; anything S002 or S003 owns.

## 6. Required production changes

### 6.1 Protocol — say why a session is being created

`CoreRequest::SessionCreate` gains an additive, serde-defaulted origin:

```text
origin: SessionOrigin   // #[serde(default)] — absent means Explicit
```

`SessionOrigin` has exactly two values: `Explicit` (the user asked) and `Action` (a seam-bound action
asked). The default is `Explicit` so every existing caller and every recorded request keeps its
meaning. This is an additive field on an existing request, not a new protocol.

### 6.2 Storage — record it, do not infer it

The next `migration_version` step in `crates/codegg-core/src/session/schema.rs` adds
`session.origin TEXT NOT NULL DEFAULT 'explicit'`, and the store's session insert binds it.

**The default is the trap.** `explicit` is the only safe default: defaulting to `action` would make
every pre-existing empty session vanish from every user's list on upgrade, which ADR-0085's
compatibility section forbids. A migration test must open a database written before the migration and
assert that its empty session is still listed.

### 6.3 The list rule — one predicate, in the store

A single query fragment — call it `LISTED_SESSION` or the store's equivalent — excludes a session whose
origin is `action` and which holds no content, where content is exactly the ADR's list:

- a message (`message.session_id`),
- a queue entry (`user_prompt_queue_entry.session_id`),
- a goal (`goal.session_id`),
- a share (`session_share.session_id`).

Content is **derived, never stamped**: no writer has to remember to promote a session, so no future
content path can forget to. The predicate applies to the project list (`SessionList`), the recent list,
search and the archived list. It does **not** apply to `get`, `attach`, `load`, `messages_load`,
`message_counts` or the scheduler's run lookups — those resolve by id and must keep working.

### 6.4 The seam — set the origin

`with_session`'s `SessionCreate` carries `SessionOrigin::Action`. That is the only line in the seam
that changes.

### 6.5 The launch — do not open an empty action session

A launch chooses an initial session somewhere in the startup path. This plan requires the path to be
identified and to honour the same predicate: a workspace whose newest session is an action-created
empty one must not open on it. If the path already reads a list, the predicate covers it and the work
is a test; if it reads "newest by `time_updated`" directly, apply the predicate there.

## 7. Ordered work packages

### WP-A — the failing test first

Write the store test that proves today's behaviour is wrong: insert an `action` session with no
content, list the project, assert it is absent. Run it, watch it fail for the right reason, and keep the
output. Everything else is implementation.

Acceptance: the test exists, fails before the change, and its failure message names the listed row.

### WP-B — protocol and storage

The origin enum and field (§6.1), the migration and its default (§6.2), the insert, and the `Session`
type carrying the value. Acceptance: a request with the field absent yields `Explicit`; a request with
`Action` persists and reads back; the migration test from §6.2 passes.

### WP-C — the list predicate

The predicate from §6.3 applied to the four list queries, with the id-resolving reads untouched.
Acceptance: the WP-A test passes; one test per content kind proves the session appears once it holds a
turn, a queue entry, a goal or a share; one test proves an `explicit` empty session still lists.

### WP-D — the seam sets the origin

The one-line change in §6.4 plus a test asserting the request the seam arms. Acceptance: the seam test
names the origin, and no other seam behaviour changes.

### WP-E — launch selection

The path from §6.5, identified by symbol, with its test. Acceptance: a launch in a workspace whose only
session is an action-created empty one does not open on it; a launch in a workspace with an explicit
session still opens as today.

### WP-F — the receipt

A `tui-test` receipt in a never-seen directory with an isolated home: `/queue` on a sessionless view,
then `/sessions`, showing no row for the session the seam bound; then a prompt in that session, then
`/sessions`, showing it. Frames under
`plans/closure/sessionless-ide-surface-corrective/receipts/s005-*.svg`.

## 8. Failure, cancellation, restart and contention

- **Two creates at once.** Each carries its own origin; the seam coalesces to one create, so a burst of
  actions yields one `Action` session, which is what `two_immediate_actions_share_one_session_create`
  already pins.
- **A failed create.** No row is written, so nothing is hidden or revealed; the seam's existing toast
  and queue-clear behaviour stands.
- **A restart.** The id is durable and the window re-attaches by id; the list stays filtered. A session
  hidden before a restart is hidden after it — the rule is derived from rows, not from process state.
- **Content arriving later.** The first message, queue entry, goal or share makes the session appear on
  the next list read; nothing has to fire an event.
- **Contention.** The predicate adds subqueries to bounded queries (`LIMIT`/`OFFSET`); it takes no
  locks and never writes. If a list query is measurably slower, the fix is an index on the four
  `session_id` columns, which they already have, not a stamped column.

## 9. Compatibility and migration

- Existing rows migrate to `explicit` and keep listing exactly as they do now, including empty ones.
- Old clients that do not send the field create `explicit` sessions — the behaviour they have today.
- No response shape changes; a hidden session is simply absent from a list it was never part of before.
- The migration is additive and runs inside the existing `migration_version` sequence; there is no
  backfill and no row rewrite.

## 10. Required tests

- Store: an `action` empty session is absent from the project list (the WP-A test); it appears after a
  message, after a queue entry, after a goal, and after a share (four tests, one property each); an
  `explicit` empty session lists; `get`/`attach`/`load` resolve a hidden session by id.
- Migration: a database at the previous version with an empty session still lists it after migrating.
- Seam: the armed `SessionCreate` carries `SessionOrigin::Action`.
- Launch: the §6.5 property, one positive and one negative case.
- Render: the `/sessions` dialog does not paint a row for a hidden session, asserted on the built frame
  rather than on the query alone.

## 11. Required verification commands

```bash
cargo test -p codegg-core --lib session
cargo test -p codegg-tui --lib commands
cargo test -p codegg-tui --lib session_seam
python3 scripts/check_no_session_named_refusals.py
python3 scripts/check_no_session_named_refusals.py --self-test
bash scripts/verify.sh guards plain
bash scripts/verify.sh scoped
```

`scripts/verify.sh full` is the pre-push gate and is not run inside this milestone's session; the
scoped tier plus the named tests are the local evidence, and the plan says so rather than implying a
full sweep.

## 12. Documentation updates

- `architecture/session.md` — the listing rule as a contract: what a list shows, what it does not, and
  that only derived content promotes a session.
- `.opencode/skills/session-storage/SKILL.md` — the same contract at the level an implementer needs,
  with the derivation (never stamp) as the instruction that prevents the defect returning.
- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §12 — S005's row, and S001's row
  noting the corrective landed.
- `plans/registry.md` — the S005 row's status transitions, and S001's row once the corrective closes.

## 13. Acceptance criteria (externally observable)

1. In a never-seen directory, `/queue` on a sessionless view binds a session, and `/sessions` does not
   list it.
2. A prompt typed in that same session makes it appear in `/sessions`.
3. `/new` followed by `/sessions` still lists the explicit session, empty or not.
4. A launch in a workspace whose newest session is an action-created empty one does not open on it.
5. A hidden session still attaches and loads by id — the window that holds it is unaffected.
6. `check_no_session_named_refusals.py` reports zero production sites and passes its self-test.
7. An existing database migrates without losing a single row from any list.

## 14. Stop conditions

Report rather than improvise if:

- the rule cannot be implemented without hiding a session that holds content;
- the daemon cannot learn a create's origin without a breaking change to `SessionCreate`;
- the only workable implementation hides rows rather than deriving the predicate (ADR-0085 §7);
- `/new` cannot keep its current behaviour;
- the launch-selection path cannot be identified or bounded;
- a list query needs a stamped column to stay bounded — that is a design change, not a tuning detail.

## 15. Closure evidence required

The live receipt from WP-F; the store test names and their pass output; the migration test; the four
content-kind tests; the seam test; the launch tests; the render assertion; `guards plain` and the
scoped tier; and a per-surface table saying which lists filter and which resolve by id and therefore do
not. A closure record at `plans/closure/sessionless-ide-surface-corrective/005-status.md` reads them.

## 16. Handoff notes

- Write WP-A first and keep its failing output; a corrective that cannot show the defect is a guess.
- The migration default is the one decision that can silently hide real rows: default `explicit`.
- Do not "fix" the empty rows by deleting them. The ADR accepts the durable state; this milestone makes
  it invisible until it holds something.
- Reuse the S001 receipt's two operational facts: an isolated `HOME` must be given its physical path on
  macOS (`/private/tmp/…`, not `/tmp/…`), and the binary must be rebuilt after the last source commit
  before frames are taken.
- S002 and S003 must not copy the seam's creation path without this rule; if either needs a session
  created on demand, it inherits the origin.
