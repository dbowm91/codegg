# M006 — Deleting a worktree: implemented, awaiting owner acceptance

Status: **implemented — awaiting owner acceptance.** Branch `feat/auto-20261128-eff72923`,
on top of `M001`–`M005`. Not self-closed. **One invariant is not held, and it is a
pre-existing daemon property this milestone is not authorized to change — see "The
daemon-side standing-on refusal does not exist" below.**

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

## The daemon-side standing-on refusal does not exist

§4 requires that the worktree backing the current session be refused "in the frontend
**and again in the daemon's own check**". The second half is not there, and it cannot be
expressed with the request this milestone was told not to change:

- `CoreRequest::ManagedWorktreeCleanup { worktree_id, lease_generation }` carries no
  session or caller identity, so the daemon cannot compare the target with "the
  checkout this caller is standing on".
- The daemon's refusals are the **lease**, not the session: a checkout whose agent run
  is live holds `owner_run_id` and is refused, but a session that is merely open holds no
  lease — `session_launch.rs` records that a launch deliberately does not take one — so
  an idle session's checkout is removable by any client.

This is a pre-existing property of the daemon, not a regression this line introduced, and
§14 makes it a stop-and-report rather than something to work around in the frontend. Two
expressible answers exist and both are the owner's to choose:

1. **A protocol field** carrying the requesting session id on `ManagedWorktreeCleanup`,
   so the daemon can refuse the caller's own checkout. §6 forbids a protocol change in
   this milestone; this is the direct answer to §4.
2. **A daemon-internal rule** refusing the cleanup of any checkout whose `workspace_id`
   is bound to an open session, needing no wire change but changing what deletion means
   for every client, including cleanup of an abandoned checkout whose session is still
   open.

Until one of them lands, the invariant is held by the frontend only, which §6 itself
calls "a UI behaviour, not a guarantee". No record in this line claims otherwise.

## Not done

- **The live receipt (§7 work package E) has not been captured.** No isolated 150×45
  session shows a real worktree removed, its row gone after the re-read, or any refusal
  reproduced. Nothing here claims one.
- Archiving stays out of scope, as `ManagedWorktreeArchive` is a separate non-destructive
  action.

## Commands run

```
cargo test -p codegg-tui --lib -- worktree                          # 33 passed
cargo test -p codegg-tui --lib                                     # 3380 passed, 1 ignored
python3 scripts/check_writer_disposition.py                         # ok, 66 roots
python3 scripts/check_frontend_action_set.py                       # clean
python3 scripts/check_command_catalog_ownership.py                 # clean
cargo fmt --all && git diff --check                                # clean
scripts/verify.sh quick                                            # passed
```