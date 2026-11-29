# Command Surface Consolidation Milestone 007 — Effect Route Coverage

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/command-surface-consolidation-corrective-addendum.md` §7 M007, §4.2

Long-term requirements:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### Command`.

Applicable ADRs:

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).

Primary class: **capability**.

## 1. Objective

The four forms that declare a daemon effect and have no typed request get one, so
`unserved_form` reaches zero for every surviving row. Each is a variant inside an existing
request family — not a new protocol family — with a capability, an effect-table row, a daemon
handler and a test.

**Four, not three.** This plan was written against three (`doctor`, `habit_dismiss`,
`research`). `/chat-send` joined the set when plan `002` §6 assigned a failing serve to this
milestone, and it is the largest of the four: a row returns one request and sending is
ensure-then-send, so it is the only one that may need more than a single new variant.

## 2. Why this milestone is ready

- The set is exactly four and it is enumerated by the manifest, not by memory:
  `docs/command-surface-exemptions.toml` carries `chat_send`, `doctor`, `habit_dismiss` and
  `research` with `owner_milestone = "M007"`. The other 24 unserved forms belong to M002, M003
  and M004.
- M002's classification rule has landed and this milestone is its last resort: a form is served,
  reclassified to a frontend effect, or is a **named route gap owned by M007**.
- Each gap has been read to its handler, so the request shape is derived from what the code
  does rather than from the command's description (§3).

## 3. Current implementation evidence

All three run in a TUI task today. What each actually does decides its request:

**`/habit-dismiss <id>`** — `crates/codegg-tui/src/commands/memory.rs::start_habit_dismiss`
parses a `HabitId`, takes `app.active_workspace_root()`, constructs
`codegg::memory::habit::HabitStore::new()` inside a spawned TUI task and dismisses the candidate.
That is a **durable write to a project-scoped store performed by the frontend**, which is the
shape M002 refused to bless for memory. The store exists and works; what is wrong is who owns
the write.

**`/doctor`** — `crates/codegg-tui/src/commands/diagnostics.rs::start_run_doctor` loads
`Config`, then calls `codegg::search_backend::bootstrap::bootstrap_search_backend(&config)` and
reports the connection result, then reads the integrated-config and preflight sections. It is
**not** local reporting: it *starts a search backend* from the frontend, which is precisely the
initialization the daemon already owns. The roadmap's rule ('a request only if its handler truly
connects or starts services') resolves to *yes* on this reading.

**`/research <question> [--mode] [--depth]`** — `App::handle_research_command` parses the flags
and runs `ResearchService::answer_for_agent(..)` in a spawned TUI task, writing artifacts under
`service.artifact_root()`. A long-running capability that writes artifacts is daemon-class work
with no typed route.

None of the three is reached through `command.execute` today, so the missing row costs nothing
*yet* — the defect is that the catalog declares a route the daemon does not serve, and a second
frontend reading the same catalog would be refused with `command_not_served`.

## 4. Invariants that must not regress

- **I1 no new protocol family.** Each variant joins an existing request enum; a new family for
  one command is the scope blow-up this milestone exists to bound.
- **I2 a request is authorized on its own operation.** `command.execute` is authority to run a
  command, never a widening of what the command may touch.
- **I3 the doctor request reads, it does not bootstrap.** A request that starts a backend on
  demand is a new capability and a new failure surface; the daemon already holds the state.
- **I4 memory authority stays as M006 will make it.** A new habit write must not inherit the
  `Global`-without-capability shape the memory corrective records as a defect.
- **I5 the frontend keeps its behavior** when a request fails: a toast, never a silent no-op.

## 5. Scope

**In:** one request variant per gap, its handler, its effect-table row, its capability, its
tests, and the TUI switch from the local path to the request.

**Out:** moving `ResearchService` wholesale into the daemon (only the answer call is routed).
Redesigning the habit store, which the memory corrective examined and found sound. The other 46
unserved forms. Any new authorization operation beyond the three the variants need.

## 6. Required production changes

**Protocol (`crates/codegg-protocol/src/`).** Three variants in existing families: a habit
dismiss write beside the memory requests, a doctor report read beside the diagnostics/status
family, and a research answer request beside the research artifacts. Additive; older clients
keep their behavior.

**Daemon (`src/`, `src/core/daemon_commands.rs`).** A handler per variant, an effect-table row
per form keyed `(command_id, form)`, and the capability each operation declares. The doctor
handler answers from state the daemon already holds — if that state is not held, the honest
answer is a report saying so, not a bootstrap.

**Authorization (`src/authorization/policy.rs`).** One operation descriptor per variant, and an
`INSTRUMENTED_OPERATIONS` entry in `crates/codegg-core/src/audit_instrumentation.rs`; the audit
guard fails on an operation that is in neither list.

**TUI.** Replace the three local paths with the request, keep the toast on failure, and delete
the now-dead local helpers (`start_habit_dismiss`, the bootstrap inside `start_run_doctor`, the
`answer_for_agent` call site) rather than leaving a second way to do the same thing.

## 7. Ordered work packages

Each package is independently landable; a failure in one does not block the other two.

**WP1 — `/habit-dismiss`.** Intent: move the durable write to the daemon. Acceptance: the form
is served; dismissing a candidate from the composer writes through the daemon and the store's
on-disk result is identical; the frontend no longer constructs `HabitStore`.

**WP2 — `/doctor`.** Intent: report the daemon's state instead of bootstrapping a second
backend. Acceptance: the form is served; the report contains the search-backend connection
state, the integrated-config section and the preflight mode; no `bootstrap_search_backend` call
remains on the command path.

**WP3 — `/research`.** Intent: route the answer call. Acceptance: the form is served; the
request carries question, mode and depth; the response carries the answer and the artifact
identity; the TUI still toasts on failure.

**WP4 — exemptions.** Intent: the three entries leave the manifest. Acceptance: no
`owner_milestone = "M007"` entry remains, and the census reports 0 unserved forms owned by this
milestone.

## 8. Failure, cancellation, restart, and contention semantics

A research answer is long-running: the request must be cancellable through the same turn/task
path the other long operations use, and a cancelled run must not leave a half-written artifact
that `/research-open` then lists. A daemon restart mid-request is a typed error the frontend
toasts; it must not fall back to the deleted local path. The habit write is short and
idempotent per `(project, habit id)` — a retry after a timeout is a second dismiss, so the
handler must treat an already-dismissed candidate as success rather than an error.

## 9. Compatibility and migration

Three additive request variants; the wire accepts them and older clients do not send them. No
storage migration: the habit store's format does not change, only who writes it. The catalog
version bumps once so a stale frontend's `CommandExecute` for these forms is refused rather than
silently unserved.

## 10. Required tests

- One test per variant: the request round-trips and the reply carries the fields the TUI reads.
- Effect parity: `serves_form` is true for all three keys, in a table-driven test.
- Authorization: each new operation is described and classified (audit coverage green).
- `/doctor` boundary: a test asserting the doctor path performs **no** backend bootstrap, so a
  later refactor cannot reintroduce one.
- Habit idempotence: dismissing twice is success both times and the store holds one result.
- Research cancellation: a cancelled answer leaves no artifact entry that `/research-open` lists.

## 11. Required verification commands

```bash
python3 scripts/command_surface_census.py --json
python3 scripts/check_command_catalog_ownership.py               # and --self-test
python3 scripts/check_audit_coverage.py
python3 scripts/check_frontend_action_set.py
cargo test -p codegg-core -- command_catalog
cargo test -p codegg --lib daemon_commands
cargo test -p codegg --lib authorization
cargo test -p codegg-tui -- completion
cargo fmt --all -- --check
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/command.md` — the three routes and what each returns. `architecture/provider.md`
or the doctor's own page for the read-only boundary. The addendum §7 M007 and §12; the registry
row; the manifest.

## 13. Acceptance criteria

1. No `unserved_form` exemption remains for any surviving row owned by M007.
2. Each of the four forms executes end to end through `command.execute`.
3. The frontend holds no second path for any of the four.
4. `check_audit_coverage.py` is green with every new operation classified — `chat_send` is the
   one whose operation count is not fixed in advance.
5. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** A variant needs a field the existing family cannot carry without a breaking change.
  Stop and report: an additive field is fine, a shape change is a different decision.
- **S2.** The daemon does not hold the state `/doctor` reports, so serving it honestly means
  building the bootstrap in the daemon. That is a new capability; stop and record it rather
  than smuggling it in as a command route.
- **S3.** `ResearchService` cannot run in the daemon without moving its dependency set. Report
  the dependency list; do not duplicate the service on both sides.
- **S4.** The habit store turns out not to be project-scoped as its key suggests. Stop WP1 —
  moving a write whose scope is wrong preserves the defect under a new owner.

## 15. Closure evidence required

`plans/closure/command-surface-consolidation-corrective/007-status.md`: the three variants with
their operations and capabilities; the served-form table; the doctor read-only assertion; the
cancellation and idempotence tests; census showing zero M007-owned exemptions;
`verify.sh quick` labelled local. `conditionally closed` without hosted CI.

## 16. Handoff notes

Do WP2 before WP1. `/doctor` is the package where the *boundary* is the deliverable — a read
that replaced a bootstrap — and it is the clearest place to see whether the daemon really holds
the state these forms report. If it does not, stop condition S2 fires early and cheaply instead
of after two request families have been added.

The four gaps are the only ones this milestone owns. If the census grows a fifth while this
work is in flight, that is M002's classification being incomplete, not M007's scope growing.
