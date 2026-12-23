# Command Surface and Dialog Management M005 — `/advisor` per checkout

Status: closed — landed 2026-12-02; closure record
`plans/closure/command-surface-and-dialog-management-corrective/005-advisor-per-checkout-status.md`.
ADR-0079 **accepted** 2026-12-02 (the owner answered "Accept both" to the
ADR-0078 / ADR-0079 gate, so WP0 is discharged). §15's cross-checkout restart
receipt was not produced; the closure record's §3 says why.
Repository baseline: `0dd6274e0` (2026-12-01)

Source roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M005

Long-term requirements:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership), §26
  (Reliability and recovery).
- `plans/001-terminology-and-domain-model.md` §10 (Provider terms).

Applicable ADRs:

- `plans/adrs/ADR-0079-checkout-scoped-preferences.md` (**accepted** 2026-12-02).
- `plans/adrs/ADR-0067-advisor-consultation-is-a-bounded-second-model-read.md` and
  ADR-0070 (accepted; consumed).
- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` (accepted).

Primary class: **capability**.

## 1. Objective

`/advisor` becomes a control: `/advisor on` and `/advisor off` set the current
checkout's advisor state, `/advisor model <m>` sets its model, and bare `/advisor`
opens the shared model picker in an advisor-target mode. Off stays the default.

## 2. Why this milestone is ready

- Off-by-default is already true and does not need inventing: `advisor` is an
  optional config block and an absent or unresolvable `model` means off
  (`crates/codegg-config/src/schema.rs:1966-1984`; `architecture/config.md`
  §`[advisor]`).
- The advisor already resolves a separate model — `provider/model` selects the
  provider, a bare id resolves against the turn provider —
  `src/advisor.rs:178-219`.
- The picker already carries a per-model reasoning choice in the same message it
  returns (`TuiMsg::SelectModel { model, reasoning }`,
  `crates/codegg-tui/src/components/dialogs/model.rs:1321-1327`), so an
  advisor-target mode needs a target field, not a second dialog.
- The command surface is a catalog edit plus a daemon arm, both established
  patterns.

## 3. Current implementation evidence

- **`/advisor` is a read.** One bare daemon-effect form
  (`crates/codegg-core/src/command_catalog.rs:408-421`); the daemon maps an empty
  argument to `AdvisorStatus` and anything else to `UnreadableArgument`
  (`src/core/daemon_commands.rs:234-248`). The status handler loads config,
  resolves against the session's provider and applies a five-second deadline
  (`:2143-2201`), and prints `Advisor: off` or on with the model, deadline and the
  transcript-forwarding disclosure (`:1340-1383`).
- **The tool is advertised conditionally.** `advisor_tool_available` registers the
  `advisor` tool only when it is configured and its model resolves
  (`src/agent/request_preparation.rs:920-955`). This is the consumer a preference
  must reach.
- **No store is checkout-scoped.** `user_preferences` is global key/value
  (`crates/codegg-core/src/storage/preferences.rs:29-63`), `runtime_preferences` is
  principal-scoped with a revision (`crates/codegg-core/src/approval.rs:633-669`),
  session selection is session-scoped
  (`crates/codegg-core/src/session/schema.rs:2034-2041`), and the config project
  layer is discovered from the daemon's cwd
  (`crates/codegg-config/src/paths.rs:83-117`).
- **The picker has no target.** Opening `Dialog::Model` seeds it from
  `agent_state.current_model` (`crates/codegg-tui/src/app/modal.rs:327-340`), and
  `Enter` commits the session model (`crates/codegg-tui/src/app/input.rs:88-117`,
  `crates/codegg-tui/src/commands/session_selection.rs:325-355`). Reusing it
  unchanged would change the session's main model.

## 4. Invariants that must not regress

- **I1 off by default.** A checkout with no row behaves exactly as today.
- **I2 the disclosure survives.** Enabling the advisor must not remove the
  forwarding disclosure from the status form.
- **I3 the daemon resolves.** The tool's availability and the model it runs come
  from the daemon's read of the preference, not from a frontend value.
- **I4 one model-selection protocol.** `ModelSelect` keeps its session meaning;
  the advisor's choice is the `advisor model` command form.
- **I5 a stale write fails.** The preference write carries a revision.

## 5. Scope

**In:** the catalog's `/advisor` forms, the daemon's preference read/write, the
resolution used by the tool and by the status form, the picker's target mode, the
migration and its layout version.

**Out:** the consultation protocol (ADR-0067), the reasoning-effort selection the
advisor already uses (ADR-0049/0050), the global `[advisor]` config block (it
stays as the fallback), any change to what is forwarded.

## 6. Required production changes

**Storage**

- The `worktree_preference` table of ADR-0079 R1, its migration and the
  `STORAGE_LAYOUT_VERSION` bump.
- A typed accessor pair on the store: read one key, write one key with the
  expected revision.

**Catalog** (`crates/codegg-core/src/command_catalog.rs`)

- `advisor` keeps its name and gains forms: `""` becomes a **frontend** effect
  (open the picker); `"on"`, `"off"` and `"model"` (with an argument hint) are
  daemon effects under `CommandExecute`. One `version` bump for this milestone.

**Daemon** (`src/core/daemon_commands.rs`)

- `on`: resolve the effective model; if none resolves, refuse and name the
  picker; otherwise write `advisor.enabled`.
- `off`: delete the row.
- `model <m>`: validate the model resolves against the session's provider, then
  write `advisor.model`. It does not enable the advisor.
- The status form reads the preference first, falls back to config, and prints the
  scope it used.

**Resolution** (`src/advisor.rs`, `src/agent/request_preparation.rs`)

- The effective model is the preference then config; `advisor_tool_available`
  consults the preference through the turn's checkout scope, not a global read.

**TUI**

- `ModelDialog` gains a target (`Session` | `Advisor`), set when the box is opened
  and carried on the message. `Enter` on `Advisor` dispatches the `advisor model`
  form instead of `ModelSelect`. The dialog's title states the target so the two
  modes are distinguishable.

## 7. Ordered work packages

**WP0 — ADR-0079 accepted.** No work before it. *Discharged 2026-12-02.*

**WP1 — the store.** Table, migration, layout version, accessors, and the CAS test.

**WP2 — the forms.** Catalog entries, daemon arms, and the status form reading the
preference. Acceptance: `/advisor on` with a resolvable model enables the tool;
without one it refuses and names the picker.

**WP3 — resolution.** The tool's availability and model come from the preference
for the turn's checkout. Acceptance: two worktrees, two states, one process.

**WP4 — the picker target.** Acceptance: `/advisor` opens the picker titled for the
advisor; Enter writes the advisor model and leaves the session model unchanged;
the session's `/models` still writes `ModelSelect`.

**WP5 — the disclosure.** Acceptance: the status form still prints the forwarding
disclosure and names the scope.

## 8. Failure, cancellation, restart, contention semantics

- An unreadable store refuses the read; it never reports off.
- A write with a stale revision is refused and returns the current revision.
- A daemon restart re-reads rows; nothing is cached across a turn.
- A checkout with no managed worktree record uses the project primary key; a
  session in an unbound workspace refuses to write and says why.

## 9. Compatibility and migration

- Additive storage. A store with no rows leaves every configuration as it is.
- The bare `/advisor` form changes kind from daemon effect to frontend effect. The
  catalog permits per-form kinds; a client that classified the command as a whole
  would be wrong either way, which is why the form carries the kind.
- Reverting is deleting rows: no downgrade migration is needed.

## 10. Required tests

- Two sessions in two worktrees of one project read different `advisor.enabled`
  values; the primary checkout is a third.
- `/advisor off` leaves no row; `/advisor on` with no model refuses.
- `/advisor model X` alone leaves the advisor off.
- A stale revision is refused.
- An unreadable store refuses rather than reporting off.
- The picker in advisor mode does not send `ModelSelect`.

## 11. Required verification commands

```bash
python3 scripts/check_project_catalog_invariants.py
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_provider_wire_boundary.py
cargo test -p codegg-core --lib -- preference
cargo test -p codegg --lib -- advisor
cargo test -p codegg-tui --lib -- advisor
cargo clippy -p codegg-core -p codegg-tui -p codegg --lib --tests -- -D warnings
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/config.md` §`[advisor]`: the preference narrows the config per
  checkout; off stays the default.
- `architecture/provider.md` or `architecture/agent.md`: the advisor's model
  resolution order.
- `docs/tui.md`: the `/advisor` forms and the picker's advisor mode.
- `CHANGELOG.md`: one entry.

## 13. Acceptance criteria (externally observable)

1. `/advisor off` then `/advisor` reports off for that checkout and on for another.
2. `/advisor` opens the model picker titled for the advisor; choosing a model
   changes the advisor's model and not the session's.
3. `/advisor on` with no model refuses and names the picker.
4. A restart preserves the state.
5. The disclosure is still printed.

## 14. Stop conditions

- If ADR-0079 is not accepted, stop at WP0.
- If the preference cannot be resolved from the session's own durable record, stop;
  a client-supplied scope id is not acceptable.
- If enabling the advisor would require changing what is forwarded, stop and
  report: that is ADR-0067's boundary.

## 15. Closure evidence required

A live receipt in two worktrees showing different states across a restart; the
picker writing only the advisor model; the store's rows; `verify.sh quick` exit 0.

## 16. Handoff notes

- `/advisor` is not a feature switch for a missing capability; the consultation is
  implemented and tested (closure `plans/closure/advisor-consultation/`). This
  milestone only makes its state controllable per checkout.
- Keep the status form's five-second deadline: it protects the command, not the
  advisor.
