# Config-Declared Connections Milestone C004 — Import, reconciliation and the delete journal

Status: ready for handoff — C003 closed 2026-12-09
Repository baseline: `ffcacba6822888043dc3c8c0456f778ef0703ee3` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/config-declared-connections-roadmap.md` §7, C004
Long-term requirements: `plans/000-long-term-specification.md` §13
Applicable ADRs: `plans/adrs/ADR-0084-config-declared-provider-connections.md` (D1, D2, D3, D3a)
Primary class: **capability**

## Amendment 2026-12-09 — the owner decision that governs WP-A

`endpoint` stays **required in the configuration file**, and `/connect` derives
it from the setup catalog and writes it. The apparent conflict with
`normalize_generic`, which refuses caller-supplied endpoint material for a
`Fixed` provider, is not a conflict: `/connect` never passes a user endpoint
for a fixed provider — it fills `NormalizedSpec::endpoint` from
`SetupEndpointPolicy`, and `declaration_for_spec` already writes that resolved
value. Input and output are different surfaces, and the file records the
resolved endpoint explicitly so a reader never has to consult the catalog.

## Amendment 2026-12-09 — three intake findings settled here

The 2026-12-09 intake review of `/connect` versus a hand edit found that a
declaration whose `auth` is an `api_key` form validates and then authenticates
nothing, that a hand-written `display_name` bypasses the model-grammar check
`/connect` enforces, and that `codegg.example.jsonc` demonstrates both. They
belong to this milestone rather than a separate one because C004's own import
would otherwise write declarations in a form the manual path cannot reproduce.

## Amendment 2026-12-10 — the C003 regression this milestone inherits

C003 part 2 (`ffcacba68`) shipped with four red tests that were green at
`5b8c23896`. The closure was recorded on `verify.sh quick`, which does not run
the eggpool suite, so the regression was not seen. Baseline evidence, measured
in a detached worktree rather than assumed:

- `9320f2337` (pre-roadmap): 50 passed, 0 failed.
- `534a7ca12`, `5b7990172`, `5b8c23896` (C002 closed, C003 part 1): 50 passed,
  0 failed.
- `ffcacba68` (C003 part 2): 48 passed, **4 failed**.

The four are `successful_provision_persists_redacted_connection_and_catalog`,
`connection_replacement_repoints_only_sessions_pinned_to_the_retired_id`,
`reusing_a_name_replaces_that_connection` and
`connection_summary_omits_the_hint_without_a_credential_binding`. They are
**pre-existing**, not caused by WP-A or WP-B, and they are this milestone's work
because its own import would write declarations in the broken form.

Three causes, all in the create path:

1. **The published connection lands on revision 2, not 1.** The create path
   materializes the row once at `ProvisioningRotating` and again at `Active`,
   and `materialize_declaration` counts a lifecycle-state change as a material
   change, so the second materialization bumps the revision. C003's plan says a
   newly declared connection is revision 1.
2. **The two materialization paths disagree about the secret binding.** The
   create path writes a `SecretRef` from the provisioning flow and the
   declaration path derives one from the connection id, so the row's secret
   columns depend on which path ran last.
3. **A replaced connection is purged instead of retired.** The create path calls
   the provisioner's delete on the superseded connection after a successful
   replacement, so the row that the contract says must leave the active set as
   `disabled` is removed entirely.

The fourth failure, `connection_summary_omits_the_hint_without_a_credential_binding`,
models "no usable binding" by editing the row's secret columns. Under ADR-0084
D1 the row is a projection, and reconcile rewrites those columns from the
declaration, so the edit cannot survive. The **assertion** is right and is kept;
only the modelling changes, to removing the credential record from the store,
which is what "no usable binding" means when the file is the authority.

**Decisions.** The legacy contracts are the authority: the four tests keep their
assertions, and the code changes to satisfy them. The revision tracks the
*definition*, not the lifecycle state, because a lifecycle transition is not a
change of the definition ADR-0084 makes the file authoritative for. A replaced
connection is retired in place and its declaration leaves the file rather than
being rewritten as disabled, so the file describes only the live declarations
and the reconcile pass cannot resurrect it. `enabled: false` materializes with
no secret binding. **Corrected 2026-12-10** — the amendment below records why.

## Amendment 2026-12-10 — the rotation's declaration leaves the file

The amendment above and WP-D said the superseded declaration is *rewritten as
disabled*. The implemented contract is that it **leaves the file**, and this
amendment corrects the plan, because a reader would otherwise derive the wrong
behaviour from it.

A rotation writes a fresh connection id — `create_connection` calls
`ProviderConnectionId::new` — so the replacement's declaration is a different
key from the retired one's. Keeping the retired declaration as
`enabled: false` would leave the file describing a connection the user has
rotated away from, and every reconcile pass would try to materialize it and be
refused, because `materialize_declaration` answers `Conflict` for a tombstoned
row. Removing it keeps the file's claim equal to the set of live declarations,
and the tombstone stays where the diagnostics live: the row's `disabled` state,
its `tombstoned` lifecycle row, its tombstone record, its audit history and
the sessions repointed at the replacement. The provisioner's delete path
remains the owner of an *explicit* removal, and that is what purges a row.

**The consequence for the removal rules.** A declaration that vanished is not
always a removal. `retired_by_replacement` (`src/core/eggpool.rs`) separates
the two cases by the audit trail: `replace:superseded` present and
`transition:tombstoned` absent means a rotation, and the reconcile pass must
not purge that row; a `transition:tombstoned` event means an explicit removal,
and that row is purged.

**A stated limit.** The removal of the retired declaration happens after the
publishing transaction commits, so a crash in that window leaves a declaration
for a retired connection. Reconcile skips it rather than resurrecting it, and
the stale declaration is inert until the file is edited. Reconcile does not
edit the file: it runs on read paths, and an automatic file rewrite is the
silent escalation C001 exists to stop.

## Amendment 2026-12-10 — the import's surface, its candidates and its receipt

WP-C deferred the surface to handoff and left the shadowing rule as prose.
The decisions are settled here, and the candidate set, the shadowing rule and
the receipt are stated in the contract the code must satisfy.

**The surface is a daemon request with a command-line trigger.** The import
reads the connection rows, so it runs in the daemon, which is the one writer
of both the row family and the configuration file. The trigger is
`codegg connections import [--dry-run]`, which sends
`CoreRequest::ProviderConnectionImport`. The request is local-only, because
it rewrites the owner's global configuration file, and its authorization
descriptor is `ScopeKind::Opaque`, so a team principal fails closed and only
the local owner may run it. It is not a composer command: a one-time
maintenance operation does not belong in every session's command list.

**The candidate set.** A row is a candidate when it carries no
`config:materialized` audit event -- that event is the ownership marker the
store checks, and a row without it is one the file has never described -- and
its effective state is `active` or `credential_missing`. A `disabled` row is
not imported: a disabled declaration carries no secret binding, so importing
it would retract the credential the row still holds. A retired row is not
imported: the provisioner's delete path owns an explicit removal, and a
rotation's row has already left the file.

**The shadowing rule.** A declaration already in the file wins over the row
for the same id: the import does not rewrite it, and the row is adopted so the
declaration projects onto it. A row whose declaration vanished is a removal
and is never an import candidate.

**Adoption.** `materialize_declaration` answers `Conflict` for a row that
carries no `config:materialized` event, so the import records that event for
each row it takes ownership of. The event is the ownership marker; there is
no second mechanism and no new column. The projection that follows is a no-op
on the row's definition columns: the declaration is derived from the row, the
credential's provider and account references are the row's own, and the store
preserves the row's secret reference when they match. The revision therefore
does not move, and a session pinned to the row keeps its pin. This is proven
by `the_imported_declaration_projects_onto_the_row_it_describes` in
`src/core/eggpool.rs`.

**The provider id is recovered from the binding, not the column.** The row's
`provider_kind` column is the storage key of the provider kind, so it reads
`openai_compatible` for a provider whose id is `custom`. The declaration's
`provider_kind` is the provider id, and the credential is filed under it, so
the import takes it from the row's `secret_provider_ref` and falls back to
the column only for a row that carries no binding.

**The receipt.** A durable receipt names the imported ids and the run id. It
is a JSON file beside the global configuration file, written atomically, and
it is the record of the run; the ownership marker is what makes a re-run a
no-op, so the two do not duplicate each other. A dry run writes nothing at
all: no file, no event, no receipt.

**One write.** Every declaration the import writes lands in one atomic
replace, so the file never holds half an import. That needs a multi-delta
call that takes an explicit path, because the provisioner addresses a
specific file: `apply_deltas_to_path` in
`crates/codegg-config/src/config_write.rs` is that call, and it is the same
splicer, the same re-parse and the same conflict check as the single-delta
one.
## Amendment 2026-12-10 — what the import's implementation settled

The amendment above decided the import before the code existed. The
implementation settled four points it left open, and one of them corrects the
plan.

**The guard consequence was wrong, and no guard widened.** WP-C said the
import "adds a recorded caller of `apply_deltas`" and that
`scripts/check_config_write_authority.py` would widen in the same diff. That
guard has no recorded caller set: it refuses a `Config::save*` call outside
`crates/codegg-config/src/config_write.rs`, and a function that loads a merged
`Config` and writes it back. The import calls neither — it writes through
`apply_deltas_to_path`, which is the same module, the same splicer, the same
re-parse and the same conflict check as the single-delta writer. The guard's
`--self-test` still passes unchanged, and it was not touched. The plan's
premise is corrected here rather than in the guard.

**A declaration the file would refuse is never written.** The import resolves
every candidate through the same `ConnectionDeclaration::resolve` the
reconcile pass uses, and validates its endpoint against its TLS policy,
before it writes. A row whose display name is not addressable, or whose
endpoint and TLS policy disagree, is reported as skipped rather than written
in a form the file would reject at the next reconcile.

**The skip reasons are the row's own state.** A row is skipped when its
effective state is not `active` or `credential_missing`: disabled, retired,
provisioning, error or stale. The report names which.

**The manifests were re-banked, deliberately.** The import and the parity
proof added seven test functions, so `docs/test-portfolio.toml` was re-banked
at 19152 with the reason stated. The import's doc comments added comment mass
to five Rust files, so `docs/comment-budget.toml` was re-banked at 143272
comment lines. The provider-auth skill's new rule grew the skill corpus, so
`docs/skill-budget.toml` was re-banked at 316267 bytes. Each manifest was
written only by its sanctioned `--bank`. The `## Verified counts` rows in
`architecture/overview.md` moved with the tree and were re-measured with
`scripts/measure_overview_counts.py`, not incremented.

## Amendment 2026-12-10 — the removal's effect on a session, and the journal

WP-D left the removal's effect on a session's own selection as prose. The
implementation settles it, and the settlement contradicts one earlier
contract, so both are stated here.

**The pin survives a removal, and the turn refuses.** A removal must be
visible to the session that was pinned to it. `detach_sessions`
(`crates/codegg-core/src/provider_connections.rs`) cleared
`session.provider_connection_id` together with the `selected_session`
reference rows, so a removed connection left the session unbound and the next
turn fell back to the ambient store — a provider the user never chose. The
method is now `release_session_references`: it drops the reference rows, so
session history still never blocks a purge, and it leaves the pin alone. The
row behind the pin is gone, `classify_durable_model_selection`
(`src/core/session_selection.rs`) reports `ConnectionMissing`, and the turn
path (`src/core/daemon_turns.rs`) refuses that classification with the
`connection_missing` code and `pinned_connection_missing_message`. Only an
explicit re-selection clears the pin.

**The divergence from C003 is deliberate.** The C003 plan recorded that
`detach_sessions` clears `session.provider_connection_id`; that is no longer
true, and the C003 plan carries a dated amendment saying so. This is the
second divergence from C003 in this milestone — the first is the rotation's
retired-in-place row — and the C004 closure record reconciles both.

**The journal is the audit trail, and it is enough.** WP-D's decision was to
reconstruct the pending-removal set from audit events before proposing a
schema change. It can be reconstructed, so no table is added and
`docs/storage-table-owners.toml` and `architecture/storage-catalog.md` are
untouched. A rotation is recorded as `replace:superseded` and an explicit
removal as `transition:tombstoned`, and `retired_by_replacement`
(`src/core/eggpool.rs`) reads the difference: a rotated row survives its
declaration's departure, and a row pending a purge keeps both its tombstone
and the event that says why. A *completed* purge removes the row and its
audit events together, because the removal is finished and there is nothing
left to reconstruct. That is the limit of the claim: the journal records what
is pending and what was rotated, not what has already been purged.

**`RevisionMoved` is untouched.** A pin whose revision moved past the
connection's still falls back to the client-supplied model string. The
connection is present, so the session's provider has not changed, and WP-D's
requirement is about a *removed* connection. The classification stays a
separate, still-open question.

## 1. Objective

Existing connection rows are imported into the configuration file once, with a
durable receipt and a stated shadowing rule, and a declaration becomes able to
authenticate through every `auth` form the schema accepts. A removed
declaration then has defined effects on the session that references it, on the
credential it used, and on a purge that was already blocked.

## 2. Why this milestone is ready

C003 closed on 2026-12-09 with `5b8c23896` and `ffcacba68`. The writer
(`ConfigDelta`, `apply_delta`, `apply_deltas`), the declaration schema, the YAML
edit backend and `reconcile_once` all exist and are exercised. Every interface
this milestone builds on is in production code, not a plan.

## 3. Current implementation evidence

- **The intake gap.** `declaration_input` (`src/core/eggpool.rs`) builds a
  `secret_binding` only for `AuthConfig::Stored`. Every other form takes the
  `stored_auth == false` branch, sets `credential_present = true`
  unconditionally, and returns `ProviderConnectionState::Active` with no
  binding. `connection_credential_locators`
  (`src/core/session_selection.rs`) then filters on
  `state == Active && secret_binding.is_some()`, so the connection never
  becomes a `TurnCredentialLocator`, never becomes a `TurnCredentialPin`, and
  `resolve_provider_credential` (`crates/codegg-providers/src/provider_core.rs`)
  resolves the provider from config, env or the store as if the connection did
  not exist. The row reports `Active` while contributing nothing.
- **The grammar gap.** `registration_key`
  (`crates/codegg-core/src/session/qualified_model.rs`) emits `KIND:NAME` once a
  kind has more than one active connection, where `NAME` is the connection
  `display_name`. `validate_display_name`
  (`crates/codegg-core/src/provider_connections.rs`) checks only emptiness,
  length and control characters. `display_name_for` (`src/core/eggpool.rs`)
  additionally requires `is_grammar_safe_name`, so `/connect` refuses a name
  the file accepts. `codegg.example.jsonc` ships `display_name` set to
  `Work Anthropic`, which is exactly the refused shape.
- **Field requirements.** `ConnectionDeclaration::validation_errors`
  (`crates/codegg-config/src/schema.rs`) requires `provider_kind`,
  `display_name`, `endpoint`, `tls_policy` and `scope`, so a minimal hand edit
  is rejected at load.
- **What is derivable.** `validate_identity` (`crates/codegg-core/src/identity.rs`)
  restricts an id to ASCII alphanumeric plus `-` and `_`, a strict subset of
  `is_grammar_safe_name`, so a `display_name` defaulted from the connection id
  is unique by map key and addressable by construction. `Endpoint::new`
  (`crates/codegg-core/src/provider_connections.rs`) refuses `Required` on a
  non-`https` endpoint and `Disabled` on a non-`http` endpoint, so the policy is
  a function of the scheme. `LOCAL_OWNER_PRINCIPAL_ID` (`codegg_core::team`)
  supplies the personal owner the global layer already implies.
- **The layer.** `read_global_declarations` (`src/core/eggpool.rs`) reads the
  global file only, so a project-layer declaration validates and merges but
  never materialises. That is C003's R8, and this milestone must state it as a
  documented limit rather than leave it implicit.
- **The reconcile cadence.** `reconcile_once` runs from `create_connection`,
  `status` and `list`; the `reconciled` flag guards only restart cleanup, so the
  declaration read is already on read paths. The daemon holds no merged
  `Config`: `ConfigWatcher` is used by the TUI
  (`crates/codegg-tui/src/app/mod.rs`), and the daemon loads config on demand.
- **Retraction precedent.** `materialize_declaration` rewrites every definition
  column from the declaration on each reconcile, and `config_materialized_ids`
  plus the delete loop at the end of `reconcile_once` already retract rows whose
  declaration vanished. The store entry this milestone adds follows the same
  shape.

## 4. Invariants that must not regress

- One write authority for the configuration file. Every write goes through
  `ConfigDelta` with `apply_delta` or `apply_deltas`; `save_global` gains no
  caller.
- The file is the authority for the definition, the row is its projection, and
  the credential store is the projection of the declaration `auth`. No surface
  may treat a projected copy as an independent authority.
- `Active` means the connection can authenticate. No state is assigned
  optimistically to avoid a lookup.
- No milestone adds an emission path (ADR-0084 D3a). Redaction is unchanged.
- A guard is extended deliberately and never weakened; a widening of a recorded
  caller set or action set is stated in the diff that needs it.
- Plans and documentation cite paths and symbols, never line numbers.

## 5. Scope

In scope: the declaration field contract and its defaults; credential
materialisation and retraction; the one-time import with a receipt and a
shadowing rule; removal semantics; the example config and the end-to-end proof.

Out of scope: retiring the definition columns (C005); any protocol variant
change (C003 settled `ProviderConnectionCreate` as the typed mutation); the
emission surface; a project-layer write from `/connect` (C003 R8); conversion
of a JSONC file to YAML (roadmap R6).

## 6. Required production changes

- `crates/codegg-config/src/schema.rs` — `ConnectionDeclaration` defaults and
  validation; one resolution entry point so validation and materialisation
  cannot disagree.
- `src/core/eggpool.rs` — `declaration_input`, `reconcile_once`, the import, and
  the retraction path.
- `crates/codegg-core/src/provider_connections.rs` — a store delete scoped to a
  config-materialised credential, and the state transition that records it.
- `codegg.example.jsonc` — a declaration that authenticates and validates.
- Guards and manifests named in WP-C and §12.

## 7. Ordered work packages

### WP-A — the field contract

`provider_kind` and `endpoint` stay required. Four fields default, applied in
one place (`ConnectionDeclaration::resolve`) rather than in `declaration_input`:

| Field | Default |
|---|---|
| `display_name` | the connection id |
| `tls_policy` | `required` for an `https` endpoint, `disabled` for `http` |
| `scope` | `personal` with `LOCAL_OWNER_PRINCIPAL_ID`, global layer only |
| `auth` | `stored` with `account_id` equal to the connection id |
| `enabled` | `true` |

An explicitly supplied `display_name` must satisfy `is_grammar_safe_name`, which
is the check `/connect` already applies. The top-level `account_id` is
deprecated rather than removed: `deny_unknown_fields` would otherwise
invalidate a file C002 wrote, so it keeps parsing as a fallback, still loses to
`auth.stored.account_id`, and a declaration that sets both to different values
is a validation error instead of a silent precedence.

**Decision, and a constraint found while writing it.** `scope` defaults only
where the layer supplies the reference: the global layer implies a personal
owner, and a project-layer declaration keeps `scope` explicit and stays
non-materialising (R8), so no identity rule is invented. That forces a two-place
split. `Config::validate` sees the *merged* document, so
`ConnectionDeclaration::validation_errors` cannot know a declaration's layer and
must stop requiring `scope`; the requirement moves to the materialiser, which
reads the global layer by construction. The other four defaults need no layer
and stay in `resolve`, which validation also calls, so the two cannot disagree.

The example config is in this package, not WP-E: once an explicit `display_name`
must satisfy the grammar, `codegg.example.jsonc` ships a value that does not, and
`codegg validate --config codegg.example.jsonc` is a standing requirement.
Delete the field there, which restores validity and demonstrates the default.

### WP-B — a declaration can authenticate

Owner decision 2026-12-09: import, as a reconcile-time projection.

- `declaration_input` reports the resolved auth intent instead of special-casing
  `Stored` for the binding.
- `reconcile_once` resolves `auth` through `AuthResolver`, the same path
  `resolve_provider_credential` uses for the `providers` surface, so `env`,
  `value` and `encrypted_value` behave identically.
- Success writes the secret under `(provider_kind, account_id = connection id)`,
  sets `secret_binding` and state `Active`. Failure sets no binding, state
  `CredentialMissing`, and records the reason.
- Retraction: the store entry is removed when the declaration stops resolving,
  and when the declaration vanishes the credential is dropped with the row.
  Without this, deleting an `env` reference leaves a working stale secret and
  the file stops describing reality.
- Overwrite: a config-materialised connection is written only by reconcile, so a
  hand-stored credential under the same provider and account is overwritten and
  the overwrite is logged. Precedent: `ResolvedAuthSource::ConnectionBinding`
  already outranks config, env and store.

**Documented consequence.** An `env` reference is read at reconcile and stored
durably. This is the one behavioural change of the decision and it belongs in
`docs/providers.md` in the same diff.

**The publication contract.** The create path publishes the connection at
**revision 1**. The revision tracks the definition — provider kind, display
name, endpoint, TLS policy, scope and the secret binding — and a lifecycle
transition alone does not move it, so materializing at `ProvisioningRotating` and
publishing at `Active` lands on one revision and a re-applied file stays
idempotent. The two materialization paths must agree on the secret binding:
one derivation, one value, so the row's secret columns do not depend on which
path ran last.

**A disabled declaration carries no secret binding.** A connection the file
marks `enabled: false` is not selectable and must not look credentialed.

### WP-C — the one-time import

Enumerate rows that carry no `config:materialized` audit event and no
declaration, and write one fully explicit declaration per row through
`apply_deltas`. A durable receipt names the imported ids and a run id, so a
re-run writes nothing. Shadowing (R5): a declaration wins over a row for the
same id and the row is re-materialised from it; a config-materialised row whose
declaration vanished is a removal and never an import candidate.

**Adoption.** `materialize_declaration`
(`crates/codegg-core/src/provider_connections.rs`) answers `Conflict` for a
row that carries no `config:materialized` audit event, so an imported legacy
row must be *adopted* before the file can project onto it. The import records
ownership for each id it imports, and its test proves that a declaration
written for a legacy row becomes that row's projection rather than a skipped
conflict. A row retired by a rotation is adopted by neither: its declaration
left the file and its audit trail says `replace:superseded`.

**Decision.** The import is an explicit, idempotent command with a dry run, not
an automatic rewrite at daemon start. Automatic would edit the user file as a
side effect of upgrading, which is the class of silent escalation C001 exists to
stop. The surface is chosen at handoff among a daemon request exposed through
the existing `/connect` command surface, or a CLI entry; either way the
mechanism lives in the daemon so there is one writer.

**Guard consequence.** This adds a recorded caller of `apply_deltas`.
`scripts/check_config_write_authority.py` widens in the same diff with the
reason stated. No `docs/writer-disposition.toml` entry is added, because no new
writer root is created.

### WP-D — removal semantics and the delete journal

- **A replaced connection is retired in place, not purged.** The create path
  removes the superseded declaration from the file and leaves the row with its
  `disabled` state and its `tombstoned` lifecycle row, its audit history and
  its repointed sessions. The provisioner's delete path stays the owner of an
  *explicit* removal; a rotation is not a removal. The reconcile pass must not
  resurrect a retired connection, and the retired declaration must not be
  re-imported.
- A session pinned to a removed connection: the row is purged, so the pin
  dangles. The next turn must report `DurableModelSelection::ConnectionMissing`
  and refuse, never fall back silently to the ambient store.
- The credential it used is dropped with the row.
- A purge already blocked by an in-flight reference persists as `Blocked` and
  must not be re-materialised as live by the next reconcile.
- The journal is expressed as audit actions on the existing
  `provider_connection_audit_events` table, not a new table, so
  `docs/storage-table-owners.toml` and `architecture/storage-catalog.md` are
  untouched. If a new table proves necessary it is this milestone's
  prerogative per the roadmap, and it then owes both updates plus
  `CODEGG_UPDATE_STORAGE_CATALOG=1 cargo test -p codegg-core storage_catalog`.

**Decision.** If the pending-removal set can be reconstructed from audit
events at reconcile, no table is added. WP-D proves the reconstruction before
any schema change is proposed.

### WP-E — intake parity, proven end to end

`codegg.example.jsonc` must validate and must not demonstrate an inert form. In
an isolated daemon home, a declaration written by hand with an `api_key` auth
must authenticate a turn, and the same connection must behave identically when
the credential is moved into the store.

## 8. Failure, cancellation, restart, contention

- A partial import resumes: each write is verified by the re-parse inside
  `apply_to_path`, and the receipt records only ids that completed.
- A concurrent hand edit is caught by the conflict check; the import reports it
  and stops rather than retrying blindly.
- A credential write that fails after the declaration write leaves
  `CredentialMissing`, never `Active`.
- A daemon restart mid-import continues from the unrecorded ids; the daemon
  singleton is already enforced by the `daemon.lock` flock.
- A declaration that stops resolving is retracted at the next reconcile, so a
  cancelled edit converges to the file.

## 9. Compatibility and migration

- No version bump: `CONFIG_VERSION` stays `1`, as C002's amendment recorded, and
  this milestone does not reopen it.
- A top-level `account_id` keeps loading, deprecated.
- A grammar-unsafe `display_name` becomes invalid, which is a deliberate break.
  Nothing carrying it has been released, so the cost is a rename or deletion of
  the field; had it shipped, the alternative would be a warning plus the
  bare-key fallback the TUI already uses at
  `crates/codegg-tui/src/components/dialogs/model.rs`.
- The import is additive and idempotent, and a dry run writes nothing.

## 10. Required tests

Each baseline-fails test must be shown failing against `ffcacba68` first.

1. A declaration with `auth` of `api_key` and `value` authenticates a turn
   (fails at baseline: no locator is produced).
2. A declaration with `auth` of `api_key` and `env` authenticates a turn when the
   variable is set, and is `CredentialMissing` with no binding when it is not.
3. A declaration carrying only `provider_kind`, `endpoint` and `auth` validates,
   and `display_name`, `tls_policy` and `enabled` resolve from the table; `scope`
   resolves in the materialiser for a global-layer declaration and stays required
   elsewhere (fails: five fields required at load).
4. A grammar-unsafe `display_name` is refused, and a defaulted one is
   addressable by `model_address` (fails: accepted).
5. Removing an `env` reference retracts the stored secret, and the connection
   stops authenticating.
6. The import writes one declaration per unrecorded row, a second run writes
   nothing, and the receipt names the ids.
7. A row and a declaration sharing an id leave the declaration authoritative.
8. A session pinned to a removed declaration refuses with `ConnectionMissing`.
9. A blocked purge survives reconcile without being re-materialised as live.
10. `codegg validate --config codegg.example.jsonc` exits 0.

Storage tests use `isolated_pool()`. New `#[tokio::test]` cases default to
`current_thread`.

## 11. Required verification commands

```
cargo test -p codegg-config
cargo test -p codegg-core
cargo test -p codegg --lib eggpool
python3 scripts/check_config_write_authority.py --self-test
python3 scripts/check_config_merge_coverage.py --self-test
python3 scripts/check_comment_budget.py --bank
CODEGG_UPDATE_CONFIG_CATALOG=1 cargo test -p codegg-config config_catalog
scripts/verify.sh quick
scripts/verify.sh full
```

If a test function is retired or merged, `python3 scripts/check_test_portfolio.py
--bank --reason <why>` is the only writer of the portfolio record.

## 12. Documentation updates

- `docs/configuration.md` — the declaration fields, which default, and that
  `endpoint` is required.
- `docs/providers.md` — the two intake paths, the `env` persistence consequence,
  the global-layer limit, and the grammar rule for `display_name`.
- `architecture/config.md` — the field contract and the resolution entry point.
- `architecture/provider.md` — credential materialisation, retraction and the
  honest state machine.
- `.opencode/skills/config/SKILL.md` and `.opencode/skills/provider-auth/SKILL.md`.
- `codegg.example.jsonc`.

Each doc that states a fact carries a dated `## Source verification` note naming
what was checked; a doc not re-checked is not re-stamped. The config catalog is
regenerated, never hand-edited.

## 13. Acceptance criteria

- An upgraded catalog round-trips into the file with no connection lost, and a
  re-run does not import twice.
- A declaration authenticates through `stored`, `api_key` with `value`, and
  `api_key` with `env`.
- No connection reports `Active` while unable to produce a credential.
- A hand edit and a `/connect` create produce declarations of the same shape,
  which is the explicit 8-field form.
- The three removal questions have a defined, tested answer.
- `scripts/verify.sh quick` exits 0, and `scripts/verify.sh full` has been run.

## 14. Stop conditions

- Stop if credential materialisation would require the turn path to load the
  configuration, or a new daemon-side config cache. That is the design the
  import decision exists to avoid.
- Stop if the import cannot be made idempotent without a new table.
- Stop if resolving `auth` would add an emission surface, or change
  `is_secret_bearing`.
- Stop if defaulting `scope` requires inventing an identity rule.
- Stop if the example config can only validate by weakening `normalize_generic`
  or the grammar check.
- Stop if a guard must be weakened, a disposition manifest grown, or a test
  deleted to make the change pass.

## 15. Closure evidence required

- The commands of §11 with their counts and exit codes.
- The baseline-fails proof for each of the ten tests, against `ffcacba68`.
- The `--self-test` output for each guard whose caller or action set widened.
- One isolated-home transcript: a hand-written declaration authenticating, a
  removal retracting the credential, and an import with its receipt.
- The final `docs/comment-budget.toml` re-bank if comments were added.

## 16. Handoff notes

WP-A and WP-B are one change in effect: defaulting `display_name` without
fixing the grammar check ships a default that is safe beside a field that is
not. WP-C cannot write a declaration until WP-A settles which fields are
explicit, and it must write the explicit form, not the minimal one. WP-D's
journal decision is the one place this milestone may touch storage; prefer the
audit-event reconstruction and say why in the closure record if a table is
added after all.

## Source verification

Checked 2026-12-09 against `ConnectionDeclaration`, `ConnectionTlsPolicy`,
`ConnectionScope` and `validation_errors` in `crates/codegg-config/src/schema.rs`;
`declaration_input`, `declaration_for_spec`, `reconcile_once`,
`read_global_declarations` and `normalize_generic` in `src/core/eggpool.rs`;
`connection_credential_locators` and `turn_credential_locators` callers in
`src/core/session_selection.rs`; `NewProviderConnection::validate`,
`Endpoint::new`, `ProviderScope`, `validate_display_name`,
`materialize_declaration` and `config_materialized_ids` in
`crates/codegg-core/src/provider_connections.rs`; `registration_key`,
`qualify`, `model_address` and `is_grammar_safe_name` in
`crates/codegg-core/src/session/qualified_model.rs`; `validate_identity` in
`crates/codegg-core/src/identity.rs`; `resolve_provider_credential`, `AuthResolver`
and `resolve_provider_registrations` in
`crates/codegg-providers/src/provider_core.rs`; `provider_setup_catalog` and
`SetupEndpointPolicy` in `crates/codegg-providers/src/setup_catalog.rs`;
`CONFIG_VERSION` in `crates/codegg-config/src/schema.rs`; and the `connections`
block of `codegg.example.jsonc`.
