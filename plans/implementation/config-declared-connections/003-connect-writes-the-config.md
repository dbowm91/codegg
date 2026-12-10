# Config-Declared Connections Milestone C003 — `/connect` writes the declaration

Status: ready for handoff — hard dependency on C001 and C002, neither closed
Repository baseline: `1f654c6fc6047cda2bb5a4107ccdaeb12ea036aa` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/config-declared-connections-roadmap.md` §7, C003
Long-term requirements: `plans/000-long-term-specification.md` §13
Applicable ADRs: `plans/adrs/ADR-0084-config-declared-provider-connections.md` (D1, D2, D3, D6)
Primary class: **capability**

Amended 2026-12-09 during handoff, on a verified stop condition. C002 encoded
`scope` as a bare category (`ConnectionScope`), but `ProviderScope` in
`crates/codegg-core/src/provider_connections.rs` carries a reference:
`Personal { owner: PrincipalId }`, `Project { project_id }`,
`Deployment { deployment_id }`. A durable row cannot be reconstructed from a
category alone without inventing an identity rule, so the materializer was
correctly stopped rather than made to guess.

Resolution, authorized here: `ConnectionScope` becomes a struct with a `kind`
discriminator plus the optional reference fields, validated so the reference
matching the kind is required and an unknown field is refused. This belongs to
C003 rather than a separate milestone because ADR-0084 D1 makes the file the
authority for the definition, and a definition that cannot name its own scope
is incomplete.

Second amendment, 2026-12-09: `/connect` writes the **global** layer only.
`CreateProviderConnectionRequest` carries no workspace identity and the daemon's
process cwd is not one, so a project-layer write would resolve a workspace-
bound path through cwd — the exact mistake the tool-path rule forbids. A
project-layer connection stays readable and hand-authored; `/connect` refuses a
layer it cannot name rather than escalating.

Third amendment, 2026-12-10: C004 WP-D changed what a removal does to a
session's own selection. `detach_sessions` cleared
`session.provider_connection_id` together with the `selected_session`
reference rows, so a removed connection left the session unbound and the next
turn fell back to the ambient store. C004 WP-D requires the removal to be
visible: the pin survives, the row behind it is gone, and the turn refuses
with `connection_missing`. The method is now `release_session_references`; it
drops the reference rows only, and an explicit re-selection clears the pin.
The claim below that a session reference never blocks a removal still holds —
it is the *pin* that is no longer cleared. The C004 closure record reconciles
this against the purge-on-replacement divergence from the same milestone.

## 1. Objective

`/connect` stops creating a row and starts editing the configuration file. A create,
an edit and a removal each produce one declaration change in the file, and the store
materializes from that file. After this milestone a connection's definition is
visible with `cat`, and a hand edit to the same file is adopted the same way.

## 2. Why this milestone is blocked, and what is already stable

Blocked on **C001** (the delta writer) and **C002** (the declaration schema and the
YAML layer), both `ready for handoff` and neither closed. Writing this plan now is
deliberate: its two interface dependencies are specified, so the handoff review can
happen the moment they close.

Stable interfaces it builds against:

- `ConfigDelta` and `apply_delta` (C001) — one named key path, one named layer,
  verified by re-parse, conflict-checked.
- `ConnectionDeclaration` and the `connections` section (C002) — keyed by connection
  id, `deny_unknown_fields`, reusing the local `AuthConfig`.

## 3. Current implementation evidence

- **The entry point.** `/connect` is `FrontendAction::OpenConnectDialog`, declared
  `NonMutating` in `crates/codegg-core/src/frontend_action.rs`; the handler is
  `App::open_connect_dialog` (`crates/codegg-tui/src/app/mod.rs`), reached from
  `crates/codegg-tui/src/commands/provider_connections.rs` and
  `crates/codegg-tui/src/app/modal.rs`.
- **The write today.** Submit issues `CoreRequest::ProviderConnectionCreate` — a
  secret-bearing request — handled in `src/core/daemon_providers.rs`, which calls
  `ProviderConnectionStore::create`
  (`crates/codegg-core/src/provider_connections.rs`). That function mints the id with
  `ProviderConnectionId::new()`, so today **the id is generated, never declared**.
- **The declarable input.** `NewProviderConnection` carries provider kind, display
  name, endpoint, TLS policy, scope and an optional `SecretBindingLocator`. Those are
  exactly the fields the file must declare, plus the id the store currently mints.
- **Selection is separate.** `/connections` is
  `FrontendAction::OpenConnectionSelectionDialog` and selects a connection and model
  for a session. This milestone does not change selection.
- **Deletion has one path.** `ProviderConnectionProvisioner::delete` calls
  `delete_permanently`: tombstone, then purge, then drop the credential binding. The
  provider-auth contract forbids a second removal path on the store, and requires
  `detach_sessions` first so a session reference never blocks a delete.
- **Two guards pin the surface.** `scripts/check_provider_connections_m4_coverage.sh`
  requires the lifecycle methods, both terminal states, ten daemon handlers and their
  protocol variants; `scripts/check_provider_connections_tombstone_compat.sh`
  requires `migrate_v31`, four tables, `purge_eligibility`, `restore` and
  `Tombstoned`.

## 4. Invariants that must not regress

- **One author.** After this milestone no client authors a definition column; the
  daemon writes the file and the file materializes. `ProviderConnectionStore::create`
  must have no production caller left.
- **The id is declared.** The map key is the connection id, and it must survive a
  restart, a file move and a re-materialization unchanged, because sessions and
  selection rows reference it.
- **Deletion stays on the provisioner.** A removed declaration goes through
  `delete_permanently`. A blocked purge leaves the tombstone, and the removal is
  visible as pending rather than silently absent.
- **A session reference never blocks a removal** (`detach_sessions` runs first), and
  an in-flight reference still does.
- **Rotation re-points pinned sessions only inside the publishing transaction.**
- **No emission.** The declaration may hold a plaintext key; nothing may print it.
- **Two connections of one kind must remain addressable.** The registration key is
  the bare kind for a single active connection and `KIND:NAME` when a kind has
  several; a declaration surface that collapses them is a regression.
- **No reformatting.** An edit touches the one entry and leaves neighbours alone.

## 5. Scope

In: the YAML edit backend for the delta writer (insert, replace, remove one
`connections.<id>` entry); the materializer; the `/connect` create path; removal and
disable; the credential interaction; the writer-disposition entry.

Out: importing pre-existing rows (C004); making the projection the *only* writer of
definition columns by guard (C005); changing `/connections` selection; changing
provider resolution order or model addressing; removing the connection tables.

## 6. Required production changes

**The YAML edit backend.** C001's writer preserves comments for JSON5 by splicing a
span. YAML needs the same treatment and it is harder, so it is scoped here where its
only consumer lives:

- Insert a new `connections.<id>` entry: append a canonical block at the end of the
  `connections:` mapping, or append the `connections:` section when absent.
- Replace an existing entry's changed fields: splice only those values.
- Remove an entry: delete its block, including its preceding comment only when the
  comment is indented inside it.
- If the target block cannot be located with confidence — an anchor, a flow-style
  mapping, a merge key — **refuse** with a typed error naming the line, and tell the
  user to edit that entry by hand. Guessing is worse than refusing.

**The materializer.** `ProviderConnectionStore::materialize_declaration` plus one
reconcile pass:

- declared and absent from the rows → insert with the declared id, revision 1;
- declared and present → update the changed fields and bump `revision`;
- `enabled: false` → `ProviderConnectionState::Disabled`, never a tombstone;
- declared no longer → the provisioner's delete path, so the tombstone, the purge
  and the credential drop all still run;
- the pass is idempotent, because it runs on load, on write, and after a wake-up.

**`NewProviderConnection` and `create`.** `create` keeps minting ids for the legacy
rows C004 has not imported yet, and loses its daemon caller here. The materializer
uses the declared id through its own path, so `ProviderConnectionId::new()` is never
the authority for a declared connection.

**The `/connect` create path.** `CoreRequest::ProviderConnectionCreate` is **kept**
as the typed mutation (decision below) and its daemon handler changes from
"insert a row" to "write the declaration, then materialize". The credential still
travels on the local secret-bearing request and is written to the credential store;
the declaration stores `account_id`, never the key.

**Two supported credential routes, stated once.** A user who writes
`auth.value` in the file has a plaintext key the daemon reads at resolution time;
the daemon does not copy it into the store. A user who runs `/connect` has the key
written to the store and `account_id` declared. Both resolve through the existing
`AuthConfig` precedence — this milestone adds no third resolution order.

**Writer disposition.** The configuration-file writer root gains its
`docs/writer-disposition.toml` entry with its disposition in the same commit as
the backend.

## 7. Ordered work packages

**WP-A — Decision: the request shape.** Confirm keeping
`ProviderConnectionCreate` as the typed mutation. It is recommended because it
changes no protocol variant and keeps both connection guards satisfied; the
alternative, a new `ProviderConnectionDeclare` with `Create` retired, is a protocol
change whose only benefit is naming. Record the answer in the closure record.

**WP-B — The YAML backend.** Insert, replace, remove, and the refusal path, with
round-trip tests over a commented, hand-formatted file.

**WP-C — The materializer.** Idempotent reconcile, revision bump, disable, removal
through the provisioner, and the absence rule.

**WP-D — `/connect`.** The handler change, the credential write, `account_id`, and
the error surfacing when the file write conflicts with a hand edit.

**WP-E — `/connections` truthfulness.** A pending removal (tombstoned, purge blocked)
must be visible as such rather than as an absent connection.

**WP-F — Guards and disposition.** Re-run both connection guards; edit one only if a
symbol genuinely moved, with the vanished surface named and its `--self-test`
updated; add the writer-disposition entry.

## 8. Failure, cancellation, restart, contention

- **File written, materialization failed.** The file is the truth. The next load
  retries; the pass is idempotent. The user sees the declaration succeed and the
  connection appear on the next reconcile, with a diagnostic in between.
- **Credential written, file write failed.** The store holds an orphan credential
  with no declaration. It is not rolled back — removal is the provisioner's
  authority, not this path's — and it must be reported, not left silent.
- **A hand edit races the write.** C001's digest check refuses the write with a typed
  conflict; the TUI surfaces it and re-reads. No last-writer-wins.
- **A removal whose purge is blocked.** The tombstone stays, the declaration is gone,
  and the connection is shown as pending removal. This is the case the tombstone
  table exists for (ADR-0084 D2).
- **Restart.** A restart re-reads the file and reconciles; a connection declared but
  never materialized appears then.
- **Cancellation.** A cancelled `/connect` submit must not leave a half-written
  declaration: the write is one atomic replace, and the materialize pass is separate
  and idempotent.

## 9. Compatibility and migration

- Rows created before this milestone keep working untouched; the declaration file is
  authoritative only for the ids it names, and C004 imports the rest.
- Because the projection writes real rows, an older build still sees every connection
  this milestone creates. **Rollback is safe**, which is the point of choosing a
  projection over a wholesale move.
- `/connect`'s user-visible flow is unchanged; what changes is where the result is
  stored.

## 10. Required tests

- Declare a connection in the file, start the daemon, and observe one row with the
  declared id and revision 1.
- Edit `display_name` in the file and observe the revision bump with the id
  unchanged.
- `enabled: false` yields `Disabled`, and the session that selected it refuses with
  the existing typed error rather than a silent fallback.
- Remove the declaration and observe the provisioner path: tombstone, purge,
  credential drop.
- Remove a declaration a session references and observe `detach_sessions` clearing
  `session.provider_connection_id` and the selection row.
- A blocked purge leaves the tombstone and the pending-removal surface.
- **Two connections of one provider kind** produce distinct registration keys
  (`KIND:NAME`) and both resolve; `get_any_of_kind` is not used to build a request.
- A `/connect` create produces exactly one declaration and one credential, with the
  key absent from the file when the store route is used.
- A hand edit concurrent with a `/connect` write is refused, and the file is
  unchanged.
- Round-trip: a commented YAML file survives insert, replace and remove with every
  other comment intact.

## 11. Required verification commands

```bash
cargo test -p codegg-core provider_connections
cargo test -p codegg-tui --test tui_render -- connect
bash scripts/check_provider_connections_m4_coverage.sh --self-test
bash scripts/check_provider_connections_m4_coverage.sh
bash scripts/check_provider_connections_tombstone_compat.sh --self-test
bash scripts/check_provider_connections_tombstone_compat.sh
python3 scripts/check_writer_disposition.py
python3 scripts/check_config_write_authority.py
scripts/verify.sh quick
```

`scripts/verify.sh full` before a commit.

## 12. Documentation updates

- `docs/providers.md` — `/connect` edits the configuration file; the two credential
  routes and which one writes where.
- `docs/configuration.md` — the `connections` section is no longer only readable; it
  is what `/connect` writes.
- `architecture/provider.md` — the declaration is the authority, the row is a
  projection, and the tombstone is the removal journal.
- `architecture/config.md` — the YAML write backend and its refusal rule.

## 13. Acceptance criteria

1. A connection created through `/connect` appears in the configuration file with a
   stable id, and the file is the only place the definition was authored.
2. An edit made by hand is adopted by the daemon without a restart of the TUI.
3. A removal goes through the provisioner: the credential is dropped and a blocked
   purge leaves a visible pending removal.
4. `ProviderConnectionStore::create` has no production caller.
5. Both connection guards pass with their `--self-test`, and any moved symbol is
   named in the closure record.
6. A plaintext key written by the user is read and never emitted; a key entered
   through `/connect` is in the store and absent from the file.
7. Two connections of one kind are both selectable and resolve by `KIND:NAME`.
8. A concurrent hand edit refuses the daemon write and leaves the file unchanged.

## 14. Stop conditions

- The YAML backend cannot locate a block it must edit. Refuse and report; do not
  normalize the user's file to make the edit possible.
- WP-A concludes a new protocol variant is required (for example because the
  secret-bearing classification cannot stay truthful). Stop and report: that is a
  protocol decision with its own guard.
- The materializer cannot be made idempotent without a schema change (for example an
  id-collision rule the tables cannot express). Stop and report; C004 owns
  reconciliation.
- A guard must be edited for a reason other than a moved symbol. Stop: that is the
  finding, not the work.
- A removal cannot detach a session without widening detachment to in-flight
  references. Stop: the provider-auth contract forbids that widening.

## 15. Closure evidence required

- WP-A's decision and its reason.
- Per-criterion evidence for §13, including the two-connections-of-one-kind case and
  the blocked-purge case.
- Both guards' self-test output and the full run.
- `scripts/verify.sh quick` and `full`, labelled local.
- A receipt under `plans/closure/config-declared-connections/` with the file before
  and after a create, an edit and a removal.

## 16. Handoff notes

`ProviderConnectionState` already has the states this milestone needs — `Disabled`,
`CredentialMissing`, `Tombstoned` — so a declaration has no new state vocabulary.
`Stale` and `Error` are observations and must not be declarable.

Treat the file as user-owned. A `/connect` write that cannot be made surgically is a
refusal with a clear message, never a reformat. The whole point of the change is that
the user can read and edit that file.
