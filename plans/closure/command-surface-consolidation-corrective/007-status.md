# CSC M007 — Effect Route Coverage: closure record

Status: **conditionally closed** (2026-11-30)
Base: `991872da5`
Plan: `plans/implementation/command-surface-consolidation-corrective/007-effect-route-coverage.md`

## 1. Result

The four gaps the manifest assigned to this milestone are **all resolved**, and they
resolved to **four different dispositions**. That disagreement is the finding: the plan
treated them as one class ("serve each with a typed request") and only one of the four
was actually that shape.

| id | before | disposition | served now |
|---|---|---|---|
| `habit_dismiss` | `unserved_form` | **served** by a daemon request | 1/1 |
| `habits` | frontend-local, read the same store | **served** (needed for identity parity) | 1/1 |
| `doctor` | `unserved_form` | **reclassified** to `FrontendEffect` | frontend-only |
| `research` | `unserved_form` | **served** by a daemon workflow | 1/1 |
| `chat_send` | `unserved_form` | **served** by a daemon workflow | 1/1 |

Measured with `python3 scripts/command_surface_census.py --json`:

    catalog_ids 108   forms 147 (daemon 86, frontend 61)
    effect_rows 85    effect_ids 57
    unserved_daemon_effect_forms 1     (only start_turn, owned by M002)
    unserved_via_send_command 0
    stubs 0   duplicates []   out_of_guard []

Manifest: 5 entries → **1** (`start_turn`, M002). Catalog version **10 → 11**.

## 2. WP2 `/doctor` — stop condition S2 fires, and `FrontendEffect` is the honest outcome

Plan §3 declared `/doctor` a `DaemonEffect` because its handler "starts a search backend
from the frontend, which is precisely the initialization the daemon already owns". **That
premise is false, and S2 named the consequence.** The daemon holds no bootstrapped search
backend: `bootstrap_search_backend` appears only in the standalone CLI `doctor` subcommand
(`crates/codegg-cli/src/main.rs:3379-3383`, untouched) and the two TUI sites; the daemon
constructs a search runtime per turn (`src/agent/turn_runtime.rs:651-654`), and
`CoreRuntimeDeps` holds no `Config`.

Removing the bootstrap therefore leaves `/doctor` **purely local reporting** — a pure
function of `Config` — and a `DaemonEffect` row that never reaches the daemon is the false
declaration `unserved_form` exists to catch. So the row changed kind instead of gaining a
request: `CommandKind::FrontendEffect` with `FrontendAction::ShowDoctor`
(`NonMutating`, forms `[("doctor","")]`). Plan §6 licensed this directly: "if that state
is not held, the honest answer is a report saying so, not a bootstrap."

The report's search line now reads `search: configured backend <backend>; no backend was
started`, and `doctor_path_does_not_bootstrap_the_search_backend` scans the source for the
call so a later refactor cannot reintroduce it.

**Renegotiated acceptance.** Plan WP2's "the report contains the search-backend connection
state" is not met literally and cannot be: the daemon holds no such state. The report
contains a search section that states the state is not held. Recorded here rather than
left as a silent miss.

## 3. WP1 `/habit-dismiss` — S4 does not fire, and the identity contract has a trap

The store is genuinely project-scoped (`habits/project/<64-hex>.json`, namespace validated
on every read and write), so S4 does not fire.

**The trap, and the reason this package was worth stopping for.** `HabitStore` has two
incompatible identity contracts:

- `load`/`list`/`dismiss`/`mark_promoted` take a **raw project identity** and hash it
  themselves — `transition` does `project_namespace(project_identity)`
  (`crates/codegg-core/src/memory/habit.rs:545`);
- `observe` takes an **already-hashed namespace**, because `AgentLoop` pre-computes it
  (`src/agent/loop.rs:540-541`).

Passing the pre-hashed `habit_project_namespace` to `dismiss` would double-hash and write a
file the observer never reads. The handler therefore passes the **raw workspace-root
string**, exactly as `src/core/daemon_skills.rs:788` and `:623` already do, and a single
helper `habit_workspace_identity` now serves both the new route and `publish_proposal`.

The workspace root is resolved from the session's own durable binding via
`ProjectContextResolver`; an unresolved or **empty** root is a typed refusal, never a write
to the namespace hashed from `""`. `CommandEffect::NeedsSession` refuses an unnamed session.

**Idempotence (plan §8).** `transition` returns `Ok(false)` for *both* "candidate absent"
and "transition declined" (`habit.rs:550-561`), so `dismiss() == false` cannot be read as
success. After a `false` the handler re-reads: absent → `habit_not_found`; already
`Dismissed` → **success** with `changed: false`; `Promoted`/`Superseded` → typed refusal.

**Authority (invariant I4).** New operation, `ScopeKind::ViaSession`,
`Some(Capability::CommandExecute)` — the shape `R::SkillPromotion` uses for a durable,
session-scoped record write reached from a command effect. The legacy memory shape
(`Global`, no capability, `policy.rs:614-624`) was deliberately **not** copied.

`/habits` moved with it. Leaving the list frontend-local while the dismissal became
daemon-owned would have split one store across two identities — worse than the baseline.

## 4. WP3 `/research` — served, and §8 needs no cancellation bridge

`ResearchTool::for_execution` (`src/tool/research.rs:43-47`) already builds the service from
a workspace `ExecutionContext`, so S3 does not fire and no dependency moves. A new
`CommandEffect::Research` carries question, mode and depth; the handler resolves the root
the same way WP1 does and **refuses when the root is empty**.

**§8's cancellation clause is satisfied by ownership, not by a cancel request.** Once the
daemon owns the run, a frontend task abort stops *waiting*, not the run: the request
completes and its artifacts are complete, so no half-written artifact becomes discoverable.
Adding a cancellation protocol would have been a new authorization operation outside this
milestone's scope, and §5 excludes it. Recorded as the §8 disposition.

## 5. WP4 `/chat-send` — served, and the channel became daemon-owned

`CoreRequest::ChatSend` already existed, was already served and was already classified
(`chat_send`, `DirectProject`, `Capability::ProjectChat`). What was missing was the
ensure-then-send composition: a command effect yields one request, and the TUI performed
`ChatChannelEnsure` then `ChatSend`. A new `CommandEffect::ChatSend` lets the daemon ensure
the project's default channel and dispatch inside the daemon, so the channel is no longer
frontend state. S1 does not fire: the addition is additive.

## 6. What this milestone did **not** finish — the one open acceptance item

**Acceptance criterion 3 ("the frontend holds no second path") is met for `/doctor` and
`/habits`/`/habit-dismiss`, and NOT met for `/chat-send` and `/research`.**

`crates/codegg-tui/src/commands/memory.rs` was migrated — its list and dismissal call
`command_route::send_command` — but `chat.rs` and `research.rs` were not:
`dispatch_chat_send` still calls `start_chat_send`, and `dispatch_research` still calls
`App::handle_research_command`. Both therefore reach the work through their local handler
while the daemon also serves the row.

This is **not** the original defect. The original defect was that the catalog declared a
route the daemon could not serve, so a second frontend reading the catalog was refused;
that is fixed, and both forms now execute through `command.execute` with a canonical run.
What remains is duplication inside this frontend.

It was not finished because it is UI work, not routing work: neither chat sends nor research
answers have a generic completion channel (`HabitResult`, `MemoryResult` and `DoctorResult`
are each specific), so migrating them means adding completion variants and changing
user-visible feedback. That deserves its own bounded change rather than being improvised at
the end of a large milestone.

## 7. Guard and budget work

- `docs/comment-budget.toml` was **not** banked. The corpus was 11 comment lines and 53
  words over, and every violation was fixed by trimming prose this change added.
  `diagnostics.rs`'s comment-to-code ratio rose only because the bootstrap deletion shrank
  its denominator; it was brought back under by compacting a six-line comment in the same
  file, not by raising a ceiling.
- `scripts/check_command_catalog_ownership.py`, `check_frontend_action_set.py`,
  `check_audit_coverage.py`, `check_writer_disposition.py` and `check_comment_budget.py`
  all pass. `docs/writer-disposition.toml` needed no edit: `module.memory_habit` was
  already recorded `surface = "daemon"`, so moving the write into the daemon makes the
  existing disposition true rather than adding a writer root.
- One malformed char literal (`c == '''`) left by an interrupted worker was repaired by the
  parent; it was the only compile error in the change.

## 8. Evidence

Local `scripts/verify.sh quick`: see §9. **No hosted CI has ever run for this worktree**, so
this milestone is `conditionally closed` — and it carries a second condition, the open
acceptance item in §6.

## 9. Verification

```
python3 scripts/command_surface_census.py --json      # numbers in §1
python3 scripts/check_command_catalog_ownership.py    # clean
python3 scripts/check_frontend_action_set.py          # clean
python3 scripts/check_audit_coverage.py               # all invariants verified
python3 scripts/check_writer_disposition.py           # no manifest change required
python3 scripts/check_comment_budget.py               # passed, no bank
cargo fmt --all -- --check                            # clean
scripts/verify.sh quick                               # see below
```

The quick gate is recorded as a local result only. It does **not** run tests, so the
scoped suites named in plan §11 are separate evidence and are reported with the commit.
