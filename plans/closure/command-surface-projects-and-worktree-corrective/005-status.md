# M005 — `/worktree new [name]`: implemented, awaiting owner acceptance

Status: **implemented — awaiting owner acceptance.** Branch `feat/auto-20261128-eff72923`,
on top of `M001`–`M004`. Not self-closed.

## Requirement-to-evidence matrix

- **`/worktree new` creates and switches.** `dispatch` recognises the `new` token and
  calls `create`, which sends `TuiMsg::WorktreeCreate { name: None }` through
  `App::launch_placement` — the single launch construction M004 factored out — as
  `SessionLaunch { NewManagedCheckout { base_ref: None, target_branch: None } }`.
  Test: `new_creates_with_the_daemons_generated_name`.
- **`/worktree new <name>` uses the given name.** Same path with
  `target_branch: Some(name)` after trimming. Test:
  `new_with_a_name_asks_for_that_branch` (asserts the branch is exactly
  `release/2` from `/worktree new  release/2 `).
- **The typed line reaches that path, not just the handler.** The picker's own tests
  call `dispatch` directly, so they cannot catch the resolver handing the handler a
  stripped argument; `a_typed_worktree_new_creates_instead_of_opening_its_box` types
  `/worktree new mine`, presses Enter through `on_key`, and asserts both that the box
  did **not** open and that the queued placement carries `target_branch: Some("mine")`.
- **`new` is the first row of the `/worktree ` listing.** The bare form carries the
  `new` child and the argument source, so `completion_rows` emits the child first and
  the source's values after it. `the_worktree_listing_puts_new_above_the_worktrees`
  asserts the order and that `new` appears exactly once.
- **One creation path.** `/worktree new`, `/worktree new <name>` and the box's `n` all
  call `create` → `TuiMsg::WorktreeCreate` → `launch_placement`. Test:
  `the_box_create_key_reaches_the_same_path`.
- **The frontend mints no name (D5).** `target_branch: None` is the daemon's own
  minting convention: `worktree_service.rs` derives `codegg/worktree/<id_short>` from
  the reserved `WorktreeId` when the target is absent, and validates an explicit one
  (`1..=255` bytes, then `BranchName::new`). No generator was written in the frontend.
- **A second create while one is in flight is refused.** The guard reads
  `session_mutation_request` — armed by `start_session_launch`, cleared by that
  launch's own answer — so it survives the box closing. Test:
  `a_second_create_while_one_is_in_flight_is_refused`.
- **One answered launch frees the next create.** The regression test
  `a_create_after_the_launch_answered_is_not_refused` arms the tracker, refuses a
  create, drives `apply_session_mutation_finished(.., Launch, ..)` and asserts the next
  create is dispatched.
- **A name that merely begins with `new` still switches.**
  `a_name_that_merely_starts_with_new_is_not_a_create` seeds `new-feature` and asserts
  the launch is `ExistingManagedWorktree`.
- **The catalog declares the form.** `form: "new"`, `kind: FrontendEffect`,
  `argument_hint: "<name>"`, `argument_required: false`, `argument_source: None`; the
  descriptor's description names creation; version 17 → 18 with the previous value
  recorded in the comment chain and the pinning test.
- **The form is dispatchable, and the boundary is recorded.** `FrontendAction::CreateWorktree`
  (`NonMutating`) serves `("worktree","new")` in the declared frontend-action set. The
  TUI's frontend-effect count pin moved 62 → 63 with the delta recorded in place.

## Where this differs from the plan, and why

### §6 "the generated name": the premise was wrong

The plan states that "`NewManagedCheckout` requires a `target_branch`, so a name must
reach the daemon", and recommends the frontend derive the name with the daemon's rule and
pass it, retrying a taken name a bounded number of times. **`target_branch` is
`Option<String>` on both the protocol DTO and the core type**, and `None` is the
daemon's documented minting convention — `worktree_service.rs` mints
`codegg/worktree/<id_short>` from the freshly reserved id. So:

- The frontend generator the plan recommends would have been a **second** generator,
  which D5 and §4 forbid — the plan's own invariant resolves the conflict against its
  own recommendation.
- The stop condition in §14 ("the daemon's minting rule cannot be reproduced in the
  frontend without a second implementation") does not fire, because the honest option it
  offers — "an empty-`target_branch` convention" — is not a protocol decision at all:
  the empty target already exists on the wire and is already handled.
- Two plan tests therefore have no subject and were **not** written: "two consecutive
  creates do not mint the same name" and "a taken name is retried then refused". With
  `None`, every reserve allocates a fresh `WorktreeId`, so two creates cannot collide on
  a name and a retry loop would be unreachable code. The collision that can happen is on
  the checkout path (`Collision`), keyed by that same fresh id, and it is surfaced
  unchanged by the launch's error path.
- "An invalid name is a typed refusal naming the rule" is the **daemon's**, not the
  frontend's: `worktree_service.rs` returns `InvalidInput("target branch must be 1..=255
  bytes")` or the `BranchName` error, and the launch's failure reaches the operator as a
  toast (`apply_session_mutation_finished` → `toasts.error`). The frontend adds no second
  validator, because two validators are two rules.

### §4 "create then switch is one gesture and two requests": it is one request

The plan expects a create that succeeds and a switch that fails, and requires the message
to report the created worktree rather than the whole gesture as failed. The shipped
shape has **no such half**: `NewManagedCheckout` is one `SessionLaunch`, and the session
lands on the checkout it asked for. The daemon's `SessionLaunchStage` machine owns the
intermediate states, and a failure is one failure with one message. So the "partial
gesture" test of §10 has no subject either. This is a stronger answer than the plan
asked for, not a skipped one.

### §6 "the base ref": the recommended default is what ships

`base_ref: None`, which `worktree_service.rs` resolves to the repository's current
`HEAD` commit (`rich_repo_status` → `status.head`), turned into an immutable commit. The
plan's recommendation was "the current session's base ref when the binding carries one,
otherwise the project's default branch"; the binding carries none on this path, so this
is the second half of that sentence, with the precision stated: it is the working
repository's HEAD, which coincides with the default branch when HEAD is on it.

### The frontend-action boundary: the plan did not see it

Adding the form failed `check_frontend_action_set.py`: every frontend-effect form must
resolve to a declared action, and the declared set is defined as **non-mutating** with
respect to daemon-owned state, so a form that creates a checkout had no honest home.
The guard was not loosened. ADR-0052 rule 5 already covers the case — "a frontend effect
that requests a daemon-effect command's precondition (asking the daemon to attach a
session, for instance) goes through the daemon like any other request" — so the set gained
`CreateWorktree` with the non-mutating disposition the set requires, documented as
recording **who dispatches the form**, never who performs the effect. The daemon still
authorizes the checkout under `Capability::WorktreeCreate`; the declaration grants
nothing. The `DaemonEffect` alternative was rejected on evidence: the daemon's command
executor does not serve `worktree` at all (`serves_form("worktree", ..)` is false since
M007-017), and a `CommandExecute` outcome does not activate a session, so it would have
lost the "create and switch" gesture the milestone exists for.

### The in-flight guard is not a flag in the box

The first implementation kept `WorktreePickerState::creating` and cleared it on the next
list answer. That was wrong twice, and both ways are recorded here because the tests that
were supposed to catch it passed:

- `create` **closes the box** and drops the picker state, so the flag was destroyed at
  exactly the moment it had to hold — the box path refused nothing.
- The composer path never asks for a list, so no answer ever arrived to clear it: after
  one `/worktree new`, every later create for the rest of the session was refused with
  "a worktree is already being created".

The flag was deleted rather than repaired. `session_mutation_request` already spans
exactly a launch's lifetime — `next_session_mutation_id` arms it, `finish`/`fail` clear
it — so the guard reads that, and the regression test drives the real answer path. The
second defect found on the way is that a refusal recorded on the picker's notice line is
invisible when no box is open, which made `/worktree <unknown>` from the composer silent;
`notice` now paints in the box when there is one and toasts when there is not, recorded in
`docs/toast-disposition.toml` as an `alert`.

### §14 "the daemon permits a worktree named `new`": it does, and the shadowing is bounded

The condition fires in its literal sense: `BranchName::new` accepts `new`, so
`/worktree new new` creates a worktree whose branch is `new`. The composer spelling
`/worktree new` is the subcommand and stays the subcommand — the alternative, letting an
existing row win over a catalog form, would make one spelling mean different things
depending on the list, which is the "two sources of truth for what a command is" defect
this line exists to remove. The worktree remains reachable from the box and by
`/worktree <some other name>`; only the exact composer spelling of its own name is
shadowed, exactly as a CLI subcommand shadows a file of the same name. No stop-condition
platform change was needed; this paragraph is the report the condition asks for.

## Not done

- **The live receipt (§7 work package E) is captured in part.** Evidence:
  `live-receipts-2026-12-01.md` §5. Creation is live: `/worktree new` minted
  `codegg/worktree/83f12e98b724`, a real linked checkout in state `ready` with a session
  bound to it. "…and switching" is not: opening a launched session needs a model this
  data home does not have, exactly as M004 §7F's switch. `/worktree new <name>` was not
  driven separately; it is the same call with `target_branch = Some(name)`.
- **Deletion is M006**, and the box still shows no delete affordance.

## Commands run

```
cargo test -p codegg-core --lib                                   # 1116 passed
cargo test -p codegg-core --lib -- command_catalog command_tree   # 24 passed
cargo test -p codegg-tui --lib                                     # 3377 passed, 1 ignored
cargo test -p codegg-tui --lib -- worktree                         # 28 passed
cargo test -p codegg-tui --lib -- command_route                    # 35 passed
cargo test -p codegg-tui --lib -- slash_completion                 # 11 passed
python3 scripts/check_command_catalog_ownership.py                 # clean
python3 scripts/check_command_catalog_ownership.py --self-test     # all cases rejected
python3 scripts/check_frontend_action_set.py                       # clean
python3 scripts/check_frontend_action_set.py --self-test           # 5 classes rejected
python3 scripts/check_toast_disposition.py                         # ok, 519 sites
python3 scripts/check_comment_budget.py --bank                      # re-banked
cargo fmt --all && git diff --check                                # clean
```