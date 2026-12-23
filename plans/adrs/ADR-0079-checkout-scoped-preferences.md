# ADR-0079 — A preference can be scoped to one checkout

Status: **accepted** — 2026-12-02, on the decision owner's instruction to
implement M004 and M005 of `command-surface-and-dialog-management-corrective-addendum`
in full ("Accept both", answering the ADR-0078 / ADR-0079 gate in one answer).
The instruction is the owner's acceptance; it is recorded here with that
attribution and was not self-accepted by this document's author.

Date: 2026-12-01

Decision owners: repository owner (David Bowman).

Related specification sections:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership).
- `plans/000-long-term-specification.md` §26 (Reliability and recovery) — the
  revision the compare-and-set rides.
- `plans/001-terminology-and-domain-model.md` §10 (Provider terms).

Affected subsystem roadmaps:

- `plans/subsystems/advisor-consultation-roadmap.md` (closed 2026-11-29;
  ADR-0067 and ADR-0070 decided the consultation itself).
- `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md`
  (milestone M005).

## 1. Context

The advisor has no enable flag. Its configuration is an optional
`Config.advisor` block (`model`, `deadline_ms`, `max_output_chars`,
`reasoning_effort`, `thinking_budget`) and **absent or unresolvable `model`
means off** — `crates/codegg-config/src/schema.rs:1966-1984`,
`architecture/config.md` §`[advisor]`. `/advisor` is a daemon-effect status
read: it loads config, resolves the model against the session's provider and
prints on/off with the forwarding disclosure (`src/core/daemon_commands.rs`
`advisor_status_lines`). Nothing writes an advisor setting today.

Four stores exist, and none is scoped to a checkout:

| Store | Scope | Revision | Evidence |
|---|---|---|---|
| `Config` layers | process cwd for the project layer | none | `crates/codegg-config/src/paths.rs:83-117` |
| `user_preferences` | global key/value | none | `crates/codegg-core/src/storage/preferences.rs:29-63` |
| `runtime_preferences` | principal | yes | `crates/codegg-core/src/approval.rs:633-669`, `:1696-1708` |
| session selection | one session | yes | `crates/codegg-core/src/session/schema.rs:2034-2041` |

The config project layer is discovered by walking upward from the **daemon's**
current directory, so it is not a per-checkout preference for a session that runs
elsewhere; and a setting in a checkout's config file is a repository artifact,
not a user preference.

## 2. Decision drivers

- The owner's requirement is exact: advisor on or off **for that worktree**.
  A global switch would change every project; a session switch would be lost on
  the next session in the same checkout.
- The daemon resolves the advisor at turn admission, so the daemon must be the
  reader and the writer; a frontend-local value would advertise a state the next
  turn does not run.
- A concurrent write must not silently win: the corpus already requires a
  revision for a preference write (`runtime_preferences`).
- The scope identity must be durable. The F1 corrective established, in this
  same area, that a session's `workspace_id` can name the *source* workspace
  rather than the checkout it runs in, so a checkout-scoped key must not be a
  bare `workspace_id`.

## 3. Considered options

### Option A — a `worktree_preference` table keyed by project and checkout

One row per `(project_id, worktree_id, key)`, where `worktree_id` is the durable
managed-worktree identity and the empty string denotes the project's primary
checkout. `value` is text; `revision` is a per-row monotonic integer used as the
compare-and-set token. A missing row is the default, and the default is off.

Benefits: the identity is already durable (`managed_worktree` records
`project_id`, `worktree_id` and `path`); the row survives a checkout move; the
same table serves any future checkout-scoped preference; a revision gives the
CAS the corpus already requires.

Costs: a migration and a `STORAGE_LAYOUT_VERSION` bump; a new read on the
advisor path; a key namespace to bound.

Failure mode: a caller supplies the wrong scope id and writes a preference that
another checkout reads. Bound by resolving the scope id from the session's own
durable record, never from a caller-supplied path.

### Option B — a config file in the checkout

Write `[advisor]` into the checkout's config file.

Benefits: no storage change; the setting travels with the checkout.

Costs: it is a repository artifact that would show up in a diff; config
discovery is cwd-based and the daemon does not re-discover per session; and a
setting the user changes would modify a file the project owns.

Failure mode: the setting is committed by accident.

### Option C — reuse `runtime_preferences` with a composite principal

Encode the checkout into the principal id.

Benefits: the revision machinery already exists.

Costs: the principal is an authorization identity, not a location. Overloading
it makes every future principal-based read ambiguous, and the store is read on
authorization paths where a checkout key has no meaning.

Failure mode: an authorization reader treats a location as a principal.

### Option D — session-scoped

Benefits: trivial; the session row already has a revision.

Costs: contradicts the requirement. Two sessions in the same checkout would
disagree, and the setting would reset whenever a session is created.

## 4. Decision

**Option A.**

**R1 — one table, one scope rule.**
`worktree_preference(project_id TEXT NOT NULL, worktree_id TEXT NOT NULL, key
TEXT NOT NULL, value TEXT NOT NULL, revision INTEGER NOT NULL, updated_at
INTEGER NOT NULL, PRIMARY KEY (project_id, worktree_id, key))`. `worktree_id =
''` denotes the project's primary checkout. The scope id is resolved from the
session's own durable record by the daemon, never supplied by the client.

**R2 — a missing row is the default, and the default is off.** `/advisor off`
deletes the row rather than storing `false`, so off and never-configured are one
state and the table does not accumulate defaults.

**R3 — v1 admits exactly two keys.** `advisor.enabled` and `advisor.model`. The
key namespace is bounded and validated; an unknown key is refused, not stored.

**R4 — writes are command forms, reads are the advisor resolution path.** The
catalog declares `/advisor on`, `/advisor off` and `/advisor model <model>` as
daemon-effect forms under the existing `CommandExecute` capability. The
effective model is the worktree preference when present, else the configured
`[advisor].model`; the advisor is enabled when `advisor.enabled` is present
**and** the effective model resolves. `/advisor on` with no resolvable model is
refused with the picker named as the fix; setting a model does not by itself
enable the advisor.

**R5 — the picker is not a new request.** Bare `/advisor` is a frontend-effect
form: it opens the shared `/models` dialog in an advisor-target mode, and its
commit dispatches the `advisor model` form. No second model-selection protocol
is introduced, and `ModelSelect` keeps its session meaning.

## 5. Consequences

Positive:

- One scope rule that any later checkout-scoped preference reuses.
- The advisor's on/off is durable, per checkout, and daemon-resolved.
- No new operation descriptor: the command capability already covers the writes.

Negative:

- A migration, a layout-version bump, and two new read/write paths on the
  advisor resolution.
- The picker gains a selection target, which is a change to a dialog every other
  surface shares. It must be a target field with one commit arm per target, not
  a parallel dialog.

Neutral:

- Until a row exists, behaviour is exactly today's: off when config has no
  model, on when it has one. The preference narrows, and never widens, what the
  configuration already allows for that checkout.

## 6. Compatibility and migration

- Additive: a store with no rows leaves every existing configuration behaving as
  it does today.
- `STORAGE_LAYOUT_VERSION` must track the new migration
  (`scripts/check_project_catalog_invariants.py` enforces it).
- `/advisor` keeps its bare spelling and gains three forms; the bare form's kind
  changes from daemon effect to frontend effect, which the catalog allows per
  form (`crates/codegg-core/src/command_catalog.rs` module docs).
- No wire change beyond the new request pair if the rows are read through one;
  v1 reads them inside the existing command arm.

## 7. Security and reliability implications

- The scope id is resolved server-side from the session, so a client cannot
  address another project's checkout.
- A stale revision fails the write and returns the current one, as
  `runtime_preferences` already does.
- An unreadable store is an error, not a default: `on` must not be inferred from
  a read failure.
- The advisor's disclosure is unchanged: enabling it does not widen what is
  forwarded, and the status form must keep printing the disclosure.

## 8. Verification

- Two sessions in two worktrees of one project read different `advisor.enabled`
  values, and the primary checkout is a third.
- `/advisor off` leaves no row; `/advisor on` with no model is refused and names
  the picker; `/advisor model X` alone leaves the advisor off.
- A write with a stale revision is refused and reports the current revision.
- A store that cannot be read refuses rather than reporting off.

## 9. Supersession

None. Consumes ADR-0067, ADR-0070, ADR-0052 and ADR-0045 without amending them.
