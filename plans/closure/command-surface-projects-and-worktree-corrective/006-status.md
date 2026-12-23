# M006 — Deleting a worktree: implemented, awaiting owner acceptance

Status: **implemented — awaiting owner acceptance.** Branch `feat/auto-20261128-eff72923`,
on top of `M001`–`M005`. Not self-closed. **§4's daemon half is implemented and fires**:
the live receipt found the gate keyed on a workspace id the launch path fills with the
*source* workspace, and the owner's corrective keys the gate — and the frontend's refusal
and the list — on the checkout instead (§7 of the live receipts). The rule is the owner's,
chosen after this record first reported the daemon check missing — see the daemon-rule
section below, which the live receipts amend.

## Work package A — the writer disposition: it already exists

Read, not assumed. `docs/writer-disposition.toml` already carries the surface that
performs this filesystem effect:

```
id = "module.worktree_service"
path = "crates/codegg-core/src/worktree_service.rs"
mediation_markers = "CheckoutWriterSink::ManagedWorktreeCleanup,CheckoutWriterSink::ManagedWorktreeArchive"
note = "Creates and removes worktrees. The C004 gate refuses the cleanup and archive
        requests while a live agent-run group holds the checkout, so a reserved
        checkout is not removed underneath its owner."
```

The picker does not add a writer surface: it sends `CoreRequest::ManagedWorktreeCleanup`,
and the effect stays in `worktree_service.rs`, which is already recorded and already
gated by `src/core/checkout_mediation.rs` (`CheckoutWriterSink::ManagedWorktreeCleanup`).
**No manifest entry was added**, because none was missing — adding one to "make the guard
pass" would have recorded a second claim about one surface. Guard receipt:
`check_writer_disposition.py` → `ok: 66 declared roots, 18 writer tools, 36 writer modules`.

## Work package B — the declaration: no form and no action

`check_frontend_action_set.py`'s closure rule requires a declared action only for a
**catalog form** classified `FrontendEffect`; its rule 4 forbids a declared action
serving a `DaemonEffect` form. So the question is only whether this milestone adds a
form. It does not: the owner asked for deletion **from the box** ("as well as ...
deleting them"), and §6 of the plan prefers the picker issuing `ManagedWorktreeCleanup`
directly. Nothing in the catalog changed, so the guard had nothing to require and the
closure rule was not bent. The `DaemonEffect` fallback in §6 was not needed, and it would
have been wrong anyway: `serves_form("worktree", ..)` is false since M007-017, so a
`DaemonEffect` form routes to `CommandRoute::NotServed`.

Catalog version is unchanged at 18, as §9 allows when no form is added.

## Requirement-to-evidence matrix

- **Removal takes two presses and names its target.**
  `the_first_delete_press_arms_and_removes_nothing` asserts the arm, the absence of a
  request, and that the notice names the checkout; `the_second_delete_press_sends_and_disarms`
  asserts the arm is spent rather than kept.
- **The request carries the observed lease generation.**
  `the_cleanup_carries_the_generation_the_row_reported` drives the factored
  `cleanup_request(&row)` and asserts the row's generation reaches the request.
- **The checkout this session stands on is refused.** A session is bound to one
  workspace, so the row's `workspace_id` is compared with
  `active_workspace_id()`: `the_checkout_this_session_stands_on_is_refused` asserts the
  refusal text **and** that nothing is armed or sent.
- **`Esc` cancels the confirmation without closing the box.**
  `escape_cancels_an_armed_removal_and_keeps_the_box`.
- **A row the daemon is not calling `ready` is refused in words.**
  `an_unready_row_is_refused_rather_than_removed`, same rule M004 applied to launching.
- **Every other refusal is the daemon's own wording.** The answer carries
  `CoreResponse::Error { code, message }` through unchanged:
  `a_refused_removal_keeps_the_row_and_shows_the_daemons_words` asserts the row survives
  and the text is what the daemon said, so a stale generation, a live lease and an
  unclean checkout each say which condition applied without the frontend inventing a
  translation.
- **A successful removal re-reads the list.** `a_successful_removal_starts_a_re_read`
  asserts a fresh request id, `loading`, and the confirmation line. The confirmation is
  written **after** the read because `begin_load` clears the notice — the first
  implementation wrote it first and the operator never saw it; the test caught that.
- **A late answer is dropped.** `a_stale_cleanup_answer_is_dropped`.
- **The daemon's own checks are unchanged and are the authority** for external
  worktrees, stale generations, live leases (`owner_run_id.is_some()`), unclean health
  and paths that are not CodeGG checkouts, with a re-check after taking the repository
  lock (`worktree_service.rs` `cleanup`). This milestone added no second rule for any of
  them.

## The daemon-side standing-on refusal is now the daemon's own rule

§4 requires that the worktree backing the current session be refused "in the frontend
**and again in the daemon's own check**". This record first reported the second half as
missing, because it cannot be expressed the way §4 words it:

- `CoreRequest::ManagedWorktreeCleanup { worktree_id, lease_generation }` carries no
  session or caller identity, so the daemon cannot compare the target with "the
  checkout this caller is standing on".
- The daemon's refusals were the **lease**, not the session: a checkout whose agent run
  is live holds `owner_run_id` and is refused, but a session that is merely open holds no
  lease — `session_launch.rs` records that a launch deliberately does not take one.

Two expressible answers were put to the owner. On 2026-12-01, in this session, the owner
chose the second: **a daemon-side rule refusing the cleanup of any checkout whose
`workspace_id` is bound to an open session.** That is the decision this section records;
it is the owner's, not this line's. It is implemented as:

- `WorktreeSessionBindings` — a `codegg-core` seam the daemon supplies from its own
  pool (`src/core/worktree_session_bindings.rs`), the same shape
  `WorktreeOwnerResolver` already uses for the run store.
- `WorktreeService::open_session_gate`, called by `cleanup` **after** the lease check (an
  active writer outranks a standing one) and **before** the repository lock (the answer
  needs no Git work, so a refusal costs nothing).
- `SELECT COUNT(*) FROM session WHERE workspace_id = ? AND time_archived IS NULL AND
  time_deleted IS NULL` — the predicate delegated reuse already applies in
  `scheduler/executors.rs`, plus the soft-delete filter.

Three properties are load-bearing:

- **It is broader than §4's wording, deliberately.** The request has no caller identity,
  so a rule about "this caller's checkout" could only stop a caller from removing its
  own and would leave every *other* client free to remove it. Asking about the checkout
  instead of the caller closes the case the owner cares about, and it needs no wire
  change, so §6 is not bent.
- **Missing or unreadable session authority is a refusal.** An unwired seam, or a store
  that answers with an error, refuses with its own message rather than reading as zero:
  "we could not find out" is not "nobody is there". Five tests hold this, including
  `an_unwired_session_store_refuses_instead_of_assuming_nobody_is_there` and
  `an_unreadable_session_store_refuses_instead_of_reading_as_empty`, and
  `cleanup_consults_the_gate_before_touching_the_checkout` proves the **call site**
  rather than only the method.
- **The accepted cost is the owner's to own.** An abandoned checkout whose session is
  still open cannot be removed until that session is archived. The refusal names the
  count and the remedy, and archiving is reachable from the TUI
  (`TuiCommand::ArchiveSession`), so the way out is on screen.

### The live receipt: the rule was inert, and the corrective makes it fire

`live-receipts-2026-12-01.md` (finding F1) measured the predicate against a store with
four managed checkouts and seven open sessions bound to them:

```
branch                        workspace_id                          open_sessions
receipt-a                     065db0ef-39d0-49db-817a-fb3d91e0bad6  0
receipt-b                     065db0ef-39d0-49db-817a-fb3d91e0bad6  0
codegg/worktree/b6383d096458  065db0ef-39d0-49db-817a-fb3d91e0bad6  0
codegg/worktree/83f12e98b724  065db0ef-39d0-49db-817a-fb3d91e0bad6  0
```

`065db0ef` is the project root the launches started from. Every row carries it because
`src/core/session_launch.rs:564` fills a new checkout's record with
`context.source_workspace_id`, while the launch binds its session to the checkout's own
newly registered workspace. The gate therefore counts the *source* workspace's sessions:
zero here, and a false refusal whenever the root checkout is busy.

The same field is what the picker lists by and what the frontend's standing-on check
compares, so the receipt shows three symptoms with one cause: `/worktree` lists rows only
while the user stands on the source workspace and shows none from inside a worktree; the
frontend refuses every row at once; and the daemon permits removing a checkout with live
sessions.

Two correctives were available and the choice was the owner's: record the checkout's own
workspace at reservation, or key the list, the frontend check and the gate on the
checkout path. The owner chose **(b), the path**. §7 of the live receipts is the
evidence, on the same store:

- The gate asks by `managed_worktree.path` — an open session whose `directory` is that
  path, or whose workspace is rooted there. Measured 4/1/1/1 where it read 0/0/0/0, and
  the refusal it produces names the count: "checkout is still in use by 4 open
  sessions".
- The frontend's standing-on check compares the session's checkout root with the row's
  path, canonicalizing both. It refuses the row the session stands in and no other:
  "cannot remove codegg/worktree/b6383d096458: this session is running in it".
- The list asks by **project**, not by path, because a worktree list has to show every
  checkout of the project; `ManagedWorktreeList` still carries a workspace and the daemon
  resolves it. The same box reads 4 rows from inside a checkout where it read none.
  That last line is a **narrowing this record makes, not the owner's instruction**: (b)
  named the list alongside the gate, and a path filter cannot answer "this project's
  checkouts" — it returns the single row the caller stands in. The deviation is recorded
  here so the plan's wording and the code are not read as the same claim.

So the claim this record withdrew on the strength of the identity is restored — as an
identity the receipt measured, not only as a seam. The protocol did not move: no request
or response gained a field.

The plan does not fully agree with itself here, and the record says which line moved.
§4 requires the daemon-side refusal, while §6's *Core/domain* says "no change beyond
whatever the declaration question resolves" and its *Protocol and DTOs* says "None.
`ManagedWorktreeCleanup` is unchanged". The owner's decision resolves that conflict in
favour of §4's invariant. The protocol line is honoured exactly — nothing on the wire
moved — and *Core/domain* is the line this corrective departs from.

The frontend's refusal remains as a refinement — it answers before anything is sent and
names the row — and it now keys the same way the daemon does: on the path, so it cannot
refuse a row the session does not stand in. The daemon stays the authority for every
other client.

## Not done

- **The live receipt (§7 work package E) is captured in part.** §6 records the three
  symptoms F1 caused; §7 re-drives them on the corrected build against the same store and
  captures the listing, the daemon's counted refusal, and the frontend's refusal of the
  row the session stands in. A successful removal is still uncaptured — every checkout in
  this fixture has an open session, so the success path needs an archive first, and the
  store was not hand-edited to manufacture one — and a stale generation and a live lease
  still need a concurrent agent run this data home cannot start. F2 and F3 stay open as
  recorded.
- Archiving stays out of scope, as `ManagedWorktreeArchive` is a separate non-destructive
  action. It is also the remedy the new refusal names, which is why the refusal points at
  it rather than at this box.

## Commands run

```
cargo test -p codegg-tui --lib -- worktree                          # 33 passed
cargo test -p codegg-tui --lib                                     # 3380 passed, 1 ignored
cargo test -p codegg-core --lib                                    # 1122 passed
cargo test -p codegg-core --lib -- worktree_service                # 17 passed
cargo test -p codegg --lib -- worktree_session_bindings            # 2 passed
cargo test -p codegg --lib                                         # 5314 passed, 5 ignored
cargo test -p codegg --test core_daemon -- \
  a_managed_worktree_cleanup_of_a_reserved_checkout_is_refused     # passed
cargo clippy -p codegg-core --lib --tests -- -D warnings           # clean
cargo clippy -p codegg --lib --tests -- -D warnings                # clean
python3 scripts/check_writer_disposition.py                         # ok, 66 roots
python3 scripts/check_frontend_action_set.py                       # clean
python3 scripts/check_command_catalog_ownership.py                 # clean
python3 scripts/check_comment_budget.py --bank                     # re-banked
cargo fmt --all && git diff --check                                # clean
scripts/verify.sh quick                                            # passed
```

`cargo test -p codegg --lib` loads the trusted sandbox helper from the profile
directory. Without `cargo build -p codegg-sandbox-helper` first, fifteen sandboxed
tests fail on a missing binary — which is what happened on the first run of this
section, and is an environment prerequisite rather than a result.