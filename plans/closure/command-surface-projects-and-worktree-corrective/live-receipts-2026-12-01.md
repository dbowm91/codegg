# Live receipts — M004 §7F, M005 §7E, M006 §7E

Captured 2026-12-01 in this session against `6721389e4` on branch
`feat/auto-20261128-eff72923`. This record is the evidence the three closure
records point at. It records what the app did, not what it should have done.

## Environment

- Binary: `target/debug/codegg`, built with `cargo build -p codegg-cli --bin codegg`.
- Isolated data home: `/private/tmp/codegg-receipt-20261201/data3` (`CODEGG_DATA_HOME`).
- Checkout the TUI ran in: `/private/tmp/codegg-receipt-20261201/repo` (a Git repo with
  one commit and a remote, so the project catalog resolves a repository for it).
- Terminal: 150 columns by 45 rows, `tui-test --backend rio`.
- **No provider is configured in this data home.** The session view reports
  `No last-used model` and every provider registration logs `NO KEY`. That is the
  limiting factor in §2 and §5, and it is the same limit the earlier corrective
  recorded in `plans/closure/tui-workspace-central-surface-corrective/live-receipt-006-010.md`
  ("M009's launch identity ... needs a provider to run a turn").
- The daemon serving the isolated database listens on the **default** socket
  (`~/Library/Application Support/codegg/core.sock`); `CODEGG_DATA_HOME` moves the
  database, not the socket. No receipt below depends on that, but it is why the
  frontend runs in socket-attached mode rather than embedded.

## 1. M004 §7F, first clause — the box lists real worktrees: captured

Standing on the project root checkout, `/worktree` opens:

```
┌ Worktrees ──────────────────────────────────────────────┐
│ 2 worktrees                                             │
│▸ receipt-a  clean                                       │
│/private/tmp/codegg-receipt-20261201/data3/codegg/worktrees/81eece66-…/wt-5d000dde7c3b
│receipt-b  clean                                         │
│/private/tmp/codegg-receipt-20261201/data3/codegg/worktrees/81eece66-…/wt-6688be35eb08
│j/k navigate · Enter switch · n new · d remove · Esc close│
└─────────────────────────────────────────────────────────┘
```

Both rows name a checkout `git worktree list` shows and that `managed_worktree`
holds in state `ready`, so this is a real listing and not a fixture.

## 2. M004 §7F, second clause — a switch: dispatched, landing not capturable

`Enter` on `receipt-a` closes the box. The screen does not change and no notice is
shown. The store proves the request did what it was told:

- before: `session` = 3, `session_launch` = 3
- after three such presses: `session` = 6, `session_launch` = 6
- every new session's `directory` is the `receipt-a` checkout
  (`…/wt-5d000dde7c3b`), and every new `session_launch` row carries
  `placement = existing_managed_worktree` with that checkout's workspace id.

So the launch half is real. The **landing** half cannot be captured here: the frontend
never opens the launched session, and opening one needs a model this data home does not
have (`No last-used model`). The launch's own success message is discarded on arrival —
`crates/codegg-tui/src/commands/sessions.rs:531` takes `_message` and, on success, calls
only `start_reload_sessions` — so the operator is told nothing either way.

**Verdict: blocked on a configured model; not a defect this milestone owns.**

## 3. M004 §7F, third clause — `/worktree <name>`: blocked by finding F2

Typing `/worktree definitely-not-a-worktree` leaves a menu offering only the literal
`new` row, and `Esc` clears the whole line. `Enter` therefore runs whatever row is
highlighted. Measured: `managed_worktree` 3 → 4 and `session` 6 → 7, creating
`codegg/worktree/83f12e98b724`. The typed name was never submitted.

**Verdict: not captured. The typed form cannot be submitted from the composer.**

## 4. M004 §7F, fourth clause — an unknown name refused: blocked by the same defect

The refusal path (`notice` → toast) exists and is unit-tested, but it is unreachable
from the composer for the reason in §3: the only key that submits is the key that runs
`new`. What an unknown name actually produced was a worktree creation.

**Verdict: not captured.**

## 5. M005 §7E — creation: captured in part

The generated-name path did create: `codegg/worktree/83f12e98b724`, state `ready`, a
real linked worktree, and a session whose `directory` is that checkout.
`/worktree new <name>` is the same call with `target_branch = Some(name)` and was not
driven separately. "…and switching" is §2 and cannot be captured here.

**Verdict: creation captured; the switch half blocked as in §2.**

## 6. M006 §7E — deletion: not exercisable, and the refusals it produced are mis-keyed

Two refusals were produced, and both are spurious:

- `d d` on `receipt-a` → `cannot remove receipt-a: this session is running in it`
- `d d` on `receipt-b` → `cannot remove receipt-b: this session is running in it`

The TUI had no session open and its status bar named the project root, so "this session
is running in it" was untrue of both rows. They refused together because every
`managed_worktree` row carries the **same** `workspace_id`, which is also the workspace the
frontend was standing on, and the check compares nothing else. See F1.

Once the session stands in a worktree the box shows zero rows, so there is nothing to
select and no deletion to attempt:

```
┌ Worktrees ──────────────────────────────────────────────┐
│ 0 worktrees                                             │
│this project has no managed worktrees yet                 │
│no worktree is selected                                   │
└─────────────────────────────────────────────────────────┘
```

Store at that moment: four rows, all `ready`. `git worktree list`: five entries. Status
bar: `repo · /private/tmp/co…ee2a4cb/wt-6688be35eb08`.

**Verdict: M006 §7E is not capturable. A successful removal, a stale generation and a
live lease were left uncaptured rather than simulated.**

## Finding F1 — a managed worktree records the launch's *source* workspace

This causes everything in §6, and it makes the daemon rule committed in `6721389e4`
inert.

1. `src/core/session_launch.rs:564` — reserving a checkout passes
   `workspace_id: context.source_workspace_id.clone()`, and that field is documented at
   `session_launch.rs:50` as "The workspace the launch starts from".
2. `crates/codegg-core/src/worktree_service.rs:1277` stores that value, so
   `managed_worktree.workspace_id` is the **source** workspace, not the new checkout's.
3. `worktree_service.rs:805` filters `ManagedWorktreeList` with `AND workspace_id = ?`,
   and the picker asks with `active_workspace_id()`. A row is therefore visible only
   while the user stands on the workspace the row was created *from*.
4. `crates/codegg-tui/src/commands/worktree_picker.rs` `begin_delete` compares
   `active_workspace_id()` with that same field, so every row matches at once (the two
   refusals above) and no row can be refused while standing elsewhere.
5. `crates/codegg-core/src/worktree_service.rs:1586` `open_session_gate` counts sessions
   whose `workspace_id` equals the record's. Live measurement:

```
branch                        workspace_id                          open_sessions
receipt-a                     065db0ef-39d0-49db-817a-fb3d91e0bad6  0
receipt-b                     065db0ef-39d0-49db-817a-fb3d91e0bad6  0
codegg/worktree/b6383d096458  065db0ef-39d0-49db-817a-fb3d91e0bad6  0
codegg/worktree/83f12e98b724  065db0ef-39d0-49db-817a-fb3d91e0bad6  0
```

`065db0ef` is `/private/tmp/codegg-receipt-20261201/repo`. The seven open sessions are
bound to the *checkout* workspaces (`b744b676` for `wt-5d000dde7c3b`, `7d0b574f` for
`wt-6688be35eb08`, one each for the two created ones), which is also what
`session_launch.workspace_id` records. The gate therefore reads 0 for every checkout
holding live sessions, and would instead read the *root's* sessions against every row —
refusing a free checkout whenever the root checkout is busy.

Consequences, all observed or directly implied:

- `/worktree` is empty from any checkout that is not the source workspace (§6).
- The frontend's standing-on refusal fires on rows nobody stands on.
- The daemon gate permits removing a checkout with open sessions, and cannot refuse one.

**This withdraws `006-status.md`'s claim that "§4's daemon half is now held".** The
seam, the wiring and the fail-closed behaviour are right; the identity they compare is
not the checkout's.

Corrective options, for the owner to choose between:

- (a) record the checkout's own workspace id on the record and keep every rule keyed on
  it — this changes `CreateWorktreeRequest`'s meaning and the rows already written;
- (b) key the list, the frontend check and the daemon gate on the **checkout path**,
  which identifies the row regardless of which workspace a launch bound.

(b) survives an existing store; (a) gives the field the meaning its name claims.

## Finding F2 — the composer's completion menu runs `new` for an unknown name

`/worktree <anything>` opens the argument menu. When the filter matches no worktree the
menu still offers the literal `new`, and `Enter` runs it: a worktree and a session are
created. `Esc` clears the composer, so the typed line cannot be submitted another way,
and `/worktree new` is indistinguishable from `/worktree <a typo>` by keyboard alone.
Measured in §3.

## Finding F3 — a launch's success message is discarded

`crates/codegg-tui/src/commands/sessions.rs:531` `apply_session_mutation_finished` takes
`_affected_ids` and `_message` and, on success, only calls `start_reload_sessions`. The
daemon's "Launched session … in … on …" never reaches a surface. Recorded as context for
§2, not as a decision: whether the frontend should open the launched session is M004
§6's switch contract, and the landing needs a model in any case.

## 7. The corrective (b), landed: the same store, the three cases re-captured

The owner chose (b) — key on the checkout path — after F1. This section re-drives the
cases §6 recorded as unreachable, on the corrected build, **against the same database**
§6 measured. Nothing about the fixture was reset, so the comparison is like for like.

Two rigging facts decide whether the drive means anything, so they are recorded:

- The daemon serving this database from the §6 run was **still listening** on the default
  socket, running the pre-corrective binary. It was stopped (`daemon stop`, PID 37574,
  generation `f579e169`) and a daemon started from the corrected `target/debug/codegg`
  (`codegg-21a4cffd`, PID 18331). A drive that attached to the old process would have
  measured the old code and read exactly like the defect.
- The TUI ran attached to that daemon with `CODEGG_DATA_HOME` pointed at the §6 data
  home, standing in `wt-b6383d096458` (`--cwd` and session `c4b04a67`), 150×45 and then
  240×45 where a refusal had to be read in full.

### 7.1 M006 §7E — the box lists the project's checkouts from inside one

§6 recorded an empty box from this position. Standing in `wt-b6383d096458`, `/worktree`
at 150×45:

```
┌ Worktrees ──────────────────────────────────────────────┐
│ 4 worktrees                                             │
│▸ receipt-a  clean                                       │
│…81eece66-…/wt-5d000dde7c3b                              │
│receipt-b  orphaned                                      │
│…81eece66-…/wt-6688be35eb08                              │
│codegg/worktree/b6383d096458  clean                      │
│…81eece66-…/wt-b6383d096458                              │
│codegg/worktree/83f12e98b724  clean                      │
│…81eece66-…/wt-83f12e98b724                              │
│j/k navigate · Enter switch · n new · d remove · Esc close│
└─────────────────────────────────────────────────────────┘
```

Four rows, from a session standing in one of them. `receipt-b` reads `orphaned` because
its checkout is dirty from the §2 presses, which is the store's own health and not this
corrective's.

### 7.2 M006 §7E — the daemon refuses a checkout with open sessions

§6's third symptom was that the daemon permitted this. `d`, then `d`, on `receipt-a`
(four open sessions per §Finding F1's table). At 240×45, so the sentence is not clipped:

```
could not remove receipt-a: managed_worktree_cleanup_failed:
unsafe worktree cleanup: checkout is still in use by 4 open sessions;
archive the[m before removing the checkout]
```

The bracketed tail is the part the box still clips at this width; the wording is
`crates/codegg-core/src/worktree_service.rs:1611`. The count is the measured one — 4 —
not the source workspace's.

### 7.3 M006 §7E — the frontend refuses the row this session stands in

`d` on `codegg/worktree/b6383d096458`, the checkout the TUI was running in. No arm and
no daemon round trip — the refusal is the frontend's, and it names the row:

```
cannot remove codegg/worktree/b6383d096458: this session is running in it
```

Standing on that row and on no other is what the path comparison bought: under §6's
workspace comparison every row was refused at once while the session stood on the
project root, and none was refused here.

### 7.4 What the store reads before and after

Both predicates, run against the same database that produced §Finding F1's table:

```
checkout                       old: workspace_id = record's   new: directory = path
                               (or its workspace rooted there)
wt-5d000dde7c3b                0                              4
wt-6688be35eb08                0                              1
wt-83f12e98b724                0                              1
wt-b6383d096458                0                              1
```

And the list, from each open session's own workspace: 0 rows under the workspace filter
for every one of the seven sessions, 4 rows under the project filter for every one of
them. The box above is that answer, not a re-derivation of it.

All four checkouts were still on disk and `ready`/`orphaned`/`ready`/`ready` in the
store after the drive: every refusal above refused, and nothing was removed.

### 7.5 Still not captured, and why

- **A successful removal.** Every checkout in this fixture has an open session, so the
  gate refuses all four. Exercising the success path needs a session archived first
  (the remedy the refusal names), and the archive was not driven in this pass. Recorded
  as uncaptured rather than simulated with a hand-edited store: a receipt of an effect
  whose precondition a person did not actually create is not a receipt of the app.
- **A stale lease generation and a live lease.** Both need a concurrent agent run to
  hold or advance a lease. This data home has no model, so no run can hold one.
- **The switch's landing** (§2) and **`/worktree <name>`** (§3, §4) are unchanged by this
  corrective: the landing still needs a model, and F2 is still open.
