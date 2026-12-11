# Sessionless IDE surface corrective Milestone S005 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/005-action-sessions-stay-unlisted.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (S005 row), §7 and §12

Authorizing decision:

- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted) — §4 rule 4, the listing rule

Predecessor finding:

- `plans/closure/sessionless-ide-surface-corrective/001-status.md` §10, finding **F1** — "the listing
  rule is not implemented"; its receipt listed `▸Untitled 0msgs` for the session the seam had just bound

Repository baseline reviewed: `d087bfb49` (branch `feat/auto-20261128-eff72923`, 2026-12-11). The
milestone lands as `6cec44eee` (protocol, storage, migration and the predicate), `067897a86` (seam and
launch), `57e83eff2` (receipt and render assertion) and `b511f4795` (documentation and budgets).

Receipt id: `s005-action-session-unlisted-20261211T1851`.

## 1. Executive finding

The listing rule is implemented, and it is implemented where the rows are: `session.origin` records why
a session exists, and one SQL fragment — `listed_session(alias)` in
`crates/codegg-core/src/session/store.rs` — keeps an `action`-origin session out of every list until it
holds a message, a queued prompt, a goal or a share. Content is **derived** from those four tables on
every read and never stamped, so no writer has to remember to promote a session, and no future content
path can forget to.

Nothing was deleted, nothing was hidden by the frontend, and no id-resolving read changed. The S001
defect is closed; S001 itself stays open on its finding F2 (the Goal panel placeholder), which this
milestone does not own.

## 2. Requirement-to-evidence matrix

| Plan requirement | Evidence | Status |
|---|---|---|
| §7 WP-A — a failing test first | `an_action_session_with_no_content_is_absent_from_the_project_list` failed before the predicate existed, naming the row it saw (`§3.1`) | met |
| §7 WP-B — protocol field, migration, insert, `Session` | `SessionOrigin` on `CoreRequest::SessionCreate` (serde default), migration v103, both inserts bind it, `Session.origin` reads back | met |
| §7 WP-C — one predicate on the list queries | `listed_session` applied before `LIMIT` in six queries; the four content-kind tests; the `explicit` control test | met |
| §7 WP-D — the seam sets the origin | `the_seam_arms_an_action_origin_create` records and asserts the armed request | met |
| §7 WP-E — launch selection | the launch reads `SessionList { limit: 1 }`, so the predicate covers it; two tests pin it | met |
| §7 WP-F — the live receipt | five frames, `§3.4` | met |
| §10 — store tests | seven members of `core_session::session_listing` | met |
| §10 — migration test | `v103_defaults_an_existing_empty_session_to_explicit` | met |
| §10 — seam test | `the_seam_arms_an_action_origin_create` | met |
| §10 — launch tests, one positive and one negative | `load_initial_session_continue_skips_a_newer_action_session_with_no_content`, `load_initial_session_continue_opens_nothing_when_only_an_action_session_exists` | met |
| §10 — render assertion on the built frame | `an_active_session_the_list_did_not_deliver_paints_no_row` | met |
| §12 — documentation | `architecture/session.md`, the `session-storage` skill, addendum §12, `plans/registry.md` | met |
| §13.6 — the refusal guard | `check_no_session_named_refusals.py`: zero production sites; `--self-test` passes | met |
| §13.7 — an existing database migrates without losing a row | the migration test's empty session lists after upgrading; the storage catalog regenerates byte-identically | met |

## 3. Production implementation evidence

### 3.1 WP-A — the defect, shown before it was fixed

`crates/codegg-core/tests/core_session/session_listing.inc` was written and run against the unchanged
store. Its first member failed for the right reason:

```text
an action session with no content was listed: [("52abb308-934f-4248-8e91-2ab9906efd7c", "Held for an action")]
test result: FAILED. 0 passed; 1 failed
```

The row's id and title are in the message, so the failure names the row rather than describing a
condition. Everything after this point is implementation.

### 3.2 The predicate, and where it is applied

One free function builds the fragment:

```text
({alias}.origin <> 'action'
 OR EXISTS (SELECT 1 FROM message WHERE message.session_id = {alias}.id)
 OR EXISTS (SELECT 1 FROM user_prompt_queue_entry WHERE user_prompt_queue_entry.session_id = {alias}.id)
 OR EXISTS (SELECT 1 FROM goal WHERE goal.session_id = {alias}.id)
 OR EXISTS (SELECT 1 FROM session_share WHERE session_share.session_id = {alias}.id))
```

It is ANDed into the `WHERE` clause *before* `LIMIT`/`OFFSET` in every user-facing list query, which is
what makes a page fill from rows the reader may see instead of filtering a page that a hidden row had
already shortened. The second launch test is the proof: a newer hidden session would otherwise consume
the launch's single slot.

The migration is `ALTER TABLE session ADD COLUMN origin TEXT NOT NULL DEFAULT 'explicit'`. The default
is the decision that can silently hide real rows — `action` would make every pre-existing empty session
vanish on upgrade — so it is `explicit`, and the migration test opens a pre-v103 database and asserts
both the stored value and the continued listing.

### 3.3 Per-surface disposition

| Surface | Kernel | Behaviour |
|---|---|---|
| `SessionList` (project list) | `list_with_offset` | filters |
| `SessionList { show_archived: true }` (archived list) | `list_by_canonical_project(_, None)` | filters |
| recent list | `list_all_with_offset` | filters |
| title/slug/directory search | `search` | filters |
| body search | `search_all` | filters |
| tag lookup | `find_by_tag` | filters |
| attach, load, `messages_load` | `get` and the message readers | **does not filter** — resolves by id |
| message counts | `message_count` / `message_counts` | **does not filter** — a count is not a list |
| legacy import scan | `list_all_sessions` | **does not filter** — filtering it would drop rows from an import |
| deleted-session list | `list_deleted` | **does not filter** — a recoverable row is not a listed row, and the plan names only the four lists |

The frontend adds no filter of its own. `/sessions` paints what the daemon lists, and the dialog's
active-session exception only *keeps* a row it was given; it cannot invent one. That is why S001's
`Untitled 0msgs` cannot reappear from the frontend side once the list stops sending the row.

### 3.4 The receipt

One continuous `tui-test` run at 130×40, in a directory the tool had never seen
(`/private/tmp/codegg-s005-receipt/repo`), with `HOME=/private/tmp/codegg-s005-receipt/home` and
`CODEGG_DAEMON_HOME=/private/tmp/codegg-s005-receipt/daemon` — physical `/private/tmp` paths, never the
`/tmp` symlink. The provider is the local OpenAI-wire stub on `127.0.0.1:8731`. **The stub's reply text
is a label, not evidence**; the arbiter for every row below is the `session` table, read at each step.

| Step | Frame | `session` table for that directory |
|---|---|---|
| baseline | — | 0 rows |
| `/queue` | `s005-queue-sessionless.svg` | 1 row, `origin=action`, 0 messages, 0 queued |
| `/sessions` | `s005-sessions-hidden.svg` | the same row; the dialog paints `(no sessions loaded)` |
| prompt `hello receipt` | `s005-prompt-turn.svg` | the same row, 2 messages |
| `/sessions` | `s005-sessions-listed.svg` | the same row, painted with `2msgs` |
| relaunch | `s005-relaunch-continues.svg` | the launch continues that same session |

The last row is the plan §8 case "content arriving later": the session is the same row, its origin is
still `action`, and it is now listed and continuable. Every frame was re-read after capture from its own
embedded text, so no frame is cited for a sentence it does not contain.

## 4. Verification executed

Run on 2026-12-11 in the milestone's worktree. The source is final at `4e6d576b6`; every later
commit in the line changes documentation only.

- `cargo test -p codegg-core --test core_session` — 29 passed, 0 failed (includes the seven
  `session_listing` members: `an_action_session_with_no_content_is_absent_from_the_project_list`,
  `an_action_session_appears_once_it_holds_a_message`, `…_a_queued_prompt`, `…_a_goal`, `…_a_share`,
  `a_session_the_user_created_is_listed_without_content`, `a_hidden_session_still_resolves_by_id`).
- `cargo test -p codegg-core --lib session::` — 127 passed, 0 failed.
- `cargo test -p codegg-core --lib session::schema -- migration_upgrade_tests` — every member passed,
  including `v103_defaults_an_existing_empty_session_to_explicit`.
- `cargo test -p codegg-core storage_catalog` — 6 passed; `architecture/storage-catalog.md`
  regenerated with the guard's own command (`CODEGG_UPDATE_STORAGE_CATALOG=1`) and byte-identical on a
  second generation.
- `cargo test -p codegg-tui --lib commands` — 828 passed, 0 failed.
- `cargo test -p codegg-tui --lib session_seam` — 7 passed, 0 failed.
- `cargo test -p codegg-tui --lib load_initial_session` — 8 passed, 0 failed.
- `cargo test -p codegg-tui --lib an_active_session_the_list_did_not_deliver_paints_no_row` — 1 passed.
- `python3 scripts/check_no_session_named_refusals.py` — "no session-named refusal in production
  source", exit 0.
- `python3 scripts/check_no_session_named_refusals.py --self-test` — passed.
- `bash scripts/verify.sh guards plain` — **148 passed, 0 failed in 82.1 s**, re-run after
  `4e6d576b6` rather than carried over from an earlier tree.
- `CARGO_BUILD_JOBS=2 cargo nextest run --workspace --locked --profile ci --no-fail-fast`, with
  `codegg-sandbox-helper` built and copied into `target/debug/deps` where `verify.sh full` puts it —
  **18721 tests run: 18714 passed, 7 failed, 12 skipped** in 497.1 s. The selection is the whole
  workspace because this change touches files outside every member mapping, which makes this run the
  scoped tier's own surface carried to completion instead of to the first failure (`§4.1`).
- `bash scripts/verify.sh scoped` — the guard tier passed inside it (the run reaches the test stage
  only past it), and its test stage is that same workspace pass **without** `--no-fail-fast`, so it
  stopped at 1306 of 18721 tests: **1305 passed, 1 failed, 12 skipped, 17415 not run**. The failure is
  `core::daemon::tests::session_prompt_submit_duplicate_while_active_rejected` with
  `agent_trust_unanswered` (`§4.2`). `poolless_standalone_human_shell_uses_registered_workspace`
  passed inside that same run — the load-sensitivity `§4.1` records, seen a second time.

### 4.1 The first sweep's 58 failures, in four classes

The first workspace sweep of this tree reported 58 failures. None is left unexplained, and the clean
sweep above is the same tree after the first two classes were removed.

| Class | Members | Why it was red | Disposition |
|---|---|---|---|
| **this milestone's own defect** | 5 | v103's bare `ALTER TABLE session ADD COLUMN origin` re-runs over a database already created at the current schema (`§7.1`) | fixed in `4e6d576b6`; all five pass |
| **a method error — the helper was not staged** | 42 | `verify.sh full` builds `codegg-sandbox-helper` and copies it into `target/debug/deps`; a local sweep that skips that step is not the same sweep | staged; all 42 pass |
| **load-sensitive** | 4 | timing assertions under a sweep already failing 58 tests | pass at `d087bfb49` and at HEAD on a quiet machine |
| **long-standing red members** | 7 | reproduced at `d087bfb49` with the same selection (`§4.2`) | not this milestone's; reported, not worked around |

The 42 are exactly the families that drive a contained subprocess: `sandbox_containment` (22),
`python_script::executor` (11), `managed_process` (2), `identity_live_execution_audit` (2),
`contained_worktree_c008` (2), `test_runner` (1), `macos_native_shared_checkout_containment` (1) and
`agent_loop_harness` (1).

The four load-sensitive members were measured on their own rather than inferred from the class:
`core::daemon::tests::poolless_standalone_human_shell_uses_registered_workspace`,
`codegg::tool_programs python_scheduler_execution::structured_python_route_runs_with_accepted_workspace_profile`,
`codegg-cli::cli_protocols node::proxy_auto_start_private_node_runs_lifecycle_and_survives_proxy_death`
and `codegg-cli::cli_protocols node::proxy_recovers_stale_socket_after_daemon_crash`. Each asserts a
delivery or socket window; each passed at base and at HEAD once the machine was idle.

### 4.2 The seven red members are the base commit's seven

`d087bfb49` was checked out detached in this worktree and the same selection run there on the same
machine:

```text
Summary [  10.614s] 51 tests run: 44 passed, 7 failed, 18670 skipped
```

The seven are the same seven, by name and by message:

| Test | At `d087bfb49` | Message, where the run captured it |
|---|---|---|
| `core::daemon::tests::session_prompt_submit_duplicate_while_active_rejected` | fails | `agent_trust_unanswered` for a temp directory |
| `core::daemon::tests::session_prompt_submit_resolves_selection_and_submits` | fails | not captured |
| `core::daemon::tests::the_start_command_is_dispatched_into_a_turn_admission` | fails | not captured |
| `core::daemon::tests::turn_started_emitted_on_submit` | fails | not captured |
| `core::daemon::tests::turn_submit_uses_injected_runtime` | fails | not captured |
| `codegg-tui command_route::command_route_tests::the_models_fold_gives_each_form_its_own_kind` | fails | `the bare form is a frontend effect and must not reach the daemon`, left `Some(("models", "refresh", ""))` |
| `codegg-tui::tui_render tui_main_buffer::an_error_outranks_a_running_phase_so_the_reason_is_never_buried` | fails | `reason must show:` |

The four `not captured` rows are a limit of the run, not a claim: the selection was run through a
40-line tail, so only the last two failures printed their message. What is measured for those four is
that they fail at `d087bfb49` and fail again at HEAD, under the same test name.

The other 44 of the 51 selected members pass at both commits. The tree is red in exactly the places its
base commit is red, with the messages it already had: the trust gate that refuses the five
(`agent_trust_unanswered`, `src/core/daemon_projects.rs`), the `models` route fold and the error row are
present and unchanged at `d087bfb49`, and this milestone adds one additive field and one `WHERE`
fragment. They are reported rather than worked around.

**Correction.** An earlier draft of this record named
`poolless_standalone_human_shell_uses_registered_workspace` as the second base-reproduced failure,
because that is the second member the scoped tier stopped on. The quiet base run shows it passing there:
its assertion is a 24-second delivery window and it expires under a sweep that is already failing, not
under this change. The claim is corrected here rather than left standing.

### 4.3 What was not run

`scripts/verify.sh full` was not run, by the plan's own instruction (§11). No test was skipped to make a
claim here; the seven above were run at base instead of being explained away, and the workspace pass in
`§4` is the nextest stage alone — not `full`'s clippy `-D warnings`, guard self-tests or bounded feature
pass, none of which this milestone claims.

### 4.4 The receipt environment, and its one discarded run

The first attempt answered the project-agent-trust dialog with `Escape` (dismiss) instead of `Yes`. The
daemon refused the turn — `agent trust refused the turn: the directory may not run agents` — and
persisted nothing, while the transcript still painted the prompt. That painted echo is exactly why the
`session` table is the arbiter: `message` held 0 rows. The run and its frames were discarded, the
catalog and daemon home were reset, the dialog was answered `Yes` (the dialog's first option, and the
choice recorded in `project_agent_trust`), and the frames in `§3.4` come from the clean run.

## 5. Invariant review (plan §4)

1. **A session that holds content is always listed.** Each of the four content kinds has its own test;
   the predicate is a disjunction of `EXISTS` subqueries, so any one of them lists the session. Nothing
   deletes or hides a row.
2. **An explicit session is unaffected.** `a_session_the_user_created_is_listed_without_content` proves
   an empty `explicit` session lists, and the migration defaults every pre-existing row to `explicit`.
3. **A bound-but-empty session stays reachable.** `a_hidden_session_still_resolves_by_id` proves `get`
   still returns it; the receipt's `/queue` frame is that session bound and working in its own window.
4. **No session-named refusal was introduced.** The guard reports zero production sites and its
   self-test still passes.
5. **The seam's creation stays daemon-owned.** The frontend sends an origin and no id; the daemon mints
   the id, as before.

## 6. Failure and recovery (plan §8)

- **Two creates at once** still coalesce: `two_immediate_actions_share_one_session_create` passes
  unchanged, so a burst of actions yields one `Action` session.
- **A failed create** writes no row, so nothing is hidden or revealed; the seam's toast and queue-clear
  behaviour is untouched and its tests pass.
- **A restart** changes nothing durable: the rule is derived on every read, not remembered in process
  state. The receipt's relaunch is the live proof.
- **Content arriving later** promotes the session on the next list read with no event, because the
  promotion *is* the row's existence.

## 7. Migration and compatibility (plan §9)

- The migration is additive and inside the existing `migration_version` sequence: no backfill, no row
  rewrite, `STORAGE_LAYOUT_VERSION` 102 → 103.
- A database written before v103 keeps every row listed: the migration test asserts the stored value
  `explicit` and that the empty session still lists.
- A client that does not send the field creates `explicit` sessions: `#[serde(default)]` on both the
  request field and `Session.origin`, and `SessionOrigin::from_stored` treats an unknown stored value
  as `explicit` rather than hiding a row a newer daemon wrote.
- No response shape changed.

Two migration-ladder consequences were findings, not regressions:

1. `STORAGE_LAYOUT_VERSION` is the layout marker the upgrade tests compare against, so bumping the ladder
   failed six pre-existing tests until the constant was bumped with it. The constant was raised; the tests
   were not.
2. `cached_models_composite_key::upgrading_from_the_single_key_shape_preserves_rows_and_lifts_the_constraint`
   stages a partial v69 database and jumps in at 69. No migration between v70 and v102 touched `session`,
   so the fixture never created it; v103 is the first that does. The fixture now carries a minimal
   `session` table, exactly as the v81 fixture in `tests/core_daemon/storage_migrations.inc` already does,
   because every real v69 database has one.

### 7.1 The defect the widened sweep found

The migration first used a bare `ALTER TABLE session ADD COLUMN origin …`. Five tests re-run the ladder
over a database created at the *current* schema — they set `migration_version` back and migrate again —
and v103 then failed with `duplicate column name: origin`:

- `agent_run_transcript::tests::the_migration_applies_to_a_database_that_already_holds_delegated_runs`
- `agent_convergence::tests::sqlite_store_round_trips_spec_cycles_and_terminal_decision`
- `core_context work_plan_foundation::pre_migration_database_gains_empty_tables_without_touching_goals`
- `core_daemon work_orders_m001_foundation::daemon_remigration_is_additive_…`
- `agent_loop long_horizon_trajectory_qualification::legacy_session_without_…`

The fix is the helper this repository already keeps for exactly this case:
`add_column_ignore_duplicate` absorbs the duplicate-column error and propagates anything else, so a
database that already has the column — the same column, with the same default — migrates as a no-op
while a genuine failure still fails. All five tests pass after the change.

The scoped tier did not find this: it is fail-fast, so it stopped on the base commit's red members
before it reached a test this change touches (`§4.2`). The widened sweep did, which is the argument for
running one before claiming a tree is green.

## 8. Budgets

- **Comment corpus — trimmed, not banked.** The comment budget is a ratchet that may only fall, so the
  prose that duplicated the contract now owned by `architecture/session.md` was cut until every file sat at
  or below its recorded ceiling. `docs/comment-budget.toml` is unchanged.
- **Skill corpus — banked, +251 bytes.** The plan (§12) requires the derivation to live in the
  `session-storage` skill at implementer level; `check_first_party_skills.py --bank` recorded the new size
  in `docs/skill-budget.toml`.
- **Test portfolio — banked, 19230 → 19242.** Twelve tests are the evidence the plan requires; the guard's
  own `--bank --reason` recorded them.

## 9. Unresolved findings

None for this milestone. Two notes belong to other owners:

- **The `/sessions` empty-row filter still cannot tell "empty" from "not counted"** when
  `message_counts` comes back empty (`update_cache` in
  `crates/codegg-tui/src/components/dialogs/session.rs`). It no longer matters for this defect — the row is
  never delivered — but the hole is still there for any future caller that lists an empty session.
- **S001 finding F2** (the Goal panel's host never leaves its placeholder) remains open; S005 closes only
  F1.

## 10. Roadmap disposition

S005 is closed. S001 moves from "corrective pass required" to "corrective pass in progress": its F1 is
discharged by this milestone and its F2 remains. No other milestone's status changes.

## 11. Registry updates

`plans/registry.md`: the S005 milestone-detail row and the S005 row of the addendum's §12 table now read
closed with this record; the subsystem rows and S001's milestone-detail row record F1 as discharged.

## Source verification

Verified 2026-12-11 against `listed_session` and the six list queries in
`crates/codegg-core/src/session/store.rs`, `migrate_v103` in
`crates/codegg-core/src/session/schema.rs`, `SessionOrigin` in `crates/codegg-protocol/src/core.rs`,
the seam's `SessionCreate` in `crates/codegg-tui/src/commands/session_seam.rs`,
`load_initial_session_via_core` in `crates/codegg-tui/src/app/mod.rs`, and the five receipt frames under
`plans/closure/sessionless-ide-surface-corrective/receipts/s005-*.svg`.
