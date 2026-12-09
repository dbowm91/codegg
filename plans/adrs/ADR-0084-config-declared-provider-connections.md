# ADR-0084 — Provider connections are declared in configuration; the database holds derived and audit state

Status: **accepted** — 2026-12-09, on the repository owner's instruction that
connection configuration must not live in SQL: "we should not be storing config
such as /connect command in sql … it's far simpler for the connect command to
adjust the config file in yaml and allow that to be the source of truth, rather
than sql." The instruction is the owner's acceptance, recorded here with that
attribution; it was not self-accepted by this document's author.

Amended the same day on the same owner's instruction: a plaintext API key in the
configuration file is **accepted** (D3), because "it's far simpler for a user to
simply put the api in plaintext as it is in the minimax.yaml example. we should
accept plaintext api keys if given that way." The emission-side invariant is
unchanged (D3a).

Date: 2026-12-09

Decision owners: repository owner (David Bowman).

Related specification sections:

- `plans/000-long-term-specification.md` §13 (Provider architecture and Eggpool).
- `plans/001-terminology-and-domain-model.md` — provider connection, secret
  reference, scope.
- `plans/002-long-term-roadmap.md#phase-2--eggpool-and-daemon-owned-provider-connections`.

Affected subsystem roadmaps:

- `plans/subsystems/provider-connections-roadmap.md` — closed; M001–M007 strictly
  ratified. This ADR changes the authority that line established. It does not
  reopen a closed milestone and does not rewrite a closure record; the change of
  authority is recorded in that roadmap's header and implemented by the new line.
- `plans/subsystems/config-declared-connections-roadmap.md` — the line that
  carries the work.

## 1. Context

A provider connection is today a row. `ProviderConnectionStore::create`
(`crates/codegg-core/src/provider_connections.rs`) mints the id with
`ProviderConnectionId::new()` and inserts into `provider_connections`; the
declarable facts — provider kind, display name, endpoint, TLS policy, scope,
secret reference, state — exist only inside the daemon catalog database. There is
no command that prints them in a form a user can edit, and `codegg edit` shows a
configuration file that knows nothing about them.

The row family is seven tables, and they are not the same kind of thing:

| Table | Nature | Authority today |
|---|---|---|
| `provider_connections` | the connection definition | the store |
| `provider_connection_lifecycle` | extended state transitions; the original `state` column is a compatibility projection | the store |
| `provider_connection_health` | an observation of one probe | derived |
| `provider_connection_models` | a discovered catalog | derived |
| `provider_connection_references` | in-flight work (`active_runtime`, `provisioning_operation`) | runtime |
| `provider_connection_tombstones` | a deletion journal that finishes a blocked purge | runtime |
| `provider_connection_audit_events` | the authorization audit trail | append-only evidence |
| `provider_provisioning` | in-flight provisioning (`src/core/eggpool.rs`) | runtime |

Two guards pin the current contract and would have to be edited to move it:
`scripts/check_provider_connections_m4_coverage.sh` requires the lifecycle
methods, both terminal states, ten daemon handlers and their protocol variants;
`scripts/check_provider_connections_tombstone_compat.sh` requires `migrate_v31`,
four of the tables, `purge_eligibility`, `restore` and `Tombstoned`. The table
family is also registered in `docs/storage-table-owners.toml`, which
`crates/codegg-core/src/session/schema/storage_catalog.rs` requires to name every
table and `scripts/check_storage_catalog.py` refuses when stale.

The configuration side has a defect that this decision makes load-bearing.
`Config::load()` merges every layer and `load_config_document` interpolates
`${VAR}` **before** parsing, so the loaded `Config` holds expanded values.
`App::persist_theme_selection`, `persist_panel_hotkeys`, `commit_status_line` and
`commit_session_panel_sections` each load that merged value, set one key and call
`Config::save_global()`, which serializes the whole merged `Config` over the
global file. A preference change therefore discards comments, promotes project
and system values into the user's global file, and writes any interpolated secret
back to disk in plaintext. A `/connect` that writes the configuration file would
inherit all three.

## 2. Decision drivers

- The owner's stated requirement is transparency: a connection's configuration
  must be inspectable and debuggable without a database tool.
- Plaintext credentials are already supported and documented for
  `provider.<id>`, so refusing one in a connection declaration would make the new
  surface stricter than the one it replaces for no reason a user can see
  (`ProviderConfig.api_key`; `docs/providers.md` documents `auth.value` as
  "plaintext in a file on disk").
- The closed line's recorded invariant still binds the *non-file* surfaces: secrets
  never appear in protocol events, logs, diagnostics, chat or audit metadata. That
  is the half a guard can enforce and the half a plaintext file does not touch.
- Another recorded invariant stands: *provider connection IDs are stable and
  distinct from provider implementation IDs*. Sessions and selection rows already
  reference a connection by id, so the declaration must name that id rather than
  let the store mint it.
- Credential verdicts are revision-scoped, so a revision must continue to exist
  and must not be something a human edits by hand.
- Evidence must stay evidence. A health probe result or an audit event that a
  user can edit in a configuration file is no longer evidence.

## 3. Considered options

### Option A — configuration is the sole authority; the tables are dropped

The file declares connections and nothing else does; the seven tables are
removed.

Benefits: one place to look; no projection to reconcile; the storage catalog
shrinks.

Costs and failure modes: it does not remove the need for durable state, it
re-labels it. Health, the discovered catalog, in-flight references, provisioning
and the audit trail all still need writes that are not configuration, so they
would be reintroduced under new names. Deletion loses the tombstone that makes a
blocked purge resumable, and `scripts/check_provider_connections_tombstone_compat.sh`
exists precisely to keep that resumability. Concurrent edits lose the store's
single-writer discipline: a daemon and a second client editing one file with no
compare-and-set is a corruption surface, and the file has no revision to lose a
race against.

### Option B — configuration declares; the database derives (chosen)

The definition moves to the file. The row family remains, but its definition
columns become a materialized projection that the daemon alone writes from the
file, while observation, runtime and audit rows keep their present meaning.

Benefits: the owner's requirement is met where it is actionable — `cat` the
file, diff it, review it, restore it, version it. The invariants that already
exist keep holding. The guards that pin lifecycle, tombstone and audit behaviour
stay meaningful instead of being retired for convenience.

Costs: two stores still matter, and a create must touch both (the declaration and
the credential). The split has to be documented or it is the same opacity moved
one step.

### Option C — keep the store, add export and import

A command renders the rows as YAML and another reads them back.

Benefits: smallest change; nothing about the authority moves.

Costs: it does not satisfy the request. The store stays authoritative, so a
hand-edited export is overwritten on the next import and the user still cannot
predict which of the two won. An export/import pair is a debugging aid, not a
source of truth, and shipping it would leave the reported problem in place.

## 4. Decision

**D1 — The configuration file is the authority for a connection's definition.**
The declarable facts are the id, provider kind, display name, endpoint, TLS
policy, scope, auth reference and enabled state. A `provider_connections` row is
a materialized projection of the file, rebuilt from it and never authored
directly by a client.

**D2 — Observation, runtime and audit state stay durable rows.** Health,
discovered catalogs, in-flight references, provisioning state, the deletion
journal and the audit trail are not configuration. They remain in the database
and no configuration file can express them.

**D3 — A connection may declare a plaintext credential.** A declaration carries
an auth descriptor reusing `AuthConfig`; `value` is accepted as a plaintext key,
exactly as `provider.<id>.api_key` and `provider.<id>.auth.value` are accepted
today. `env` and the credential store remain available and are the documented
lower-risk options, but neither is required, and `account_id` continues to
disambiguate several stored accounts. This aligns with the reference shape the
owner supplied rather than diverging from it.

**D3a — The invariant narrows to the surfaces that can leak.** The closed line's
rule that secrets never appear in protocol events, logs, diagnostics, chat or
audit metadata stands unchanged, and it is what the guards enforce. A secret the
user wrote into their own configuration file is not a leak. A secret the daemon
writes into a file the user did not author, or emits into any of those surfaces,
is.

**D4 — Revisions are derived, never hand-maintained.** The daemon assigns a
connection's materialization revision when it observes a changed declaration.
The file carries no revision and no timestamp, so editing it cannot corrupt the
compare-and-set that credential verdicts depend on.

**D5 — YAML is added; an existing JSONC file is never converted.** A new
configuration file created by `codegg edit` is YAML. An existing `.jsonc` file
keeps its syntax and comments until its owner converts it, and the writer writes
the format of the file it found. The reader accepts both.

**D6 — One writer, delta-only.** The daemon is the only writer. `/connect`
submits a typed request and the daemon applies a delta to one layer file,
preserving comments and unrelated keys, and never writes an interpolated
`${VAR}` value. The projection into the store is a separate step the daemon owns.

## 5. Consequences

### Positive

- "What connections do I have" is answerable with a file read, and the answer
  is diffable, reviewable and version-controllable.
- A backup, a restore, or an audit of what changed is a file operation.
- The store stops being an undocumented second authority for user-visible
  configuration.
- The configuration write defect becomes a prerequisite rather than a latent
  hazard, so fixing it also fixes the theme, panel and status-line paths.

### Negative

- Two stores still matter. A create touches the declaration and the credential,
  and those two writes are not atomic across each other. A partial failure leaves
  a declaration whose `account_id` has no credential; that must surface as the
  existing `CredentialMissing` state with a message naming the missing account,
  never as a silently unusable connection.
- A plaintext key in a **project-scoped** file is a key in a checkout, so it can
  be committed. The mitigation is a warning from `codegg validate`, the `auth.env`
  and credential-store options being documented first, and an example file that
  never inlines one — not a refusal, which the owner has decided against.
- Deleting the catalog database is still not a safe reset, because the credential
  store and the audit trail live there. This must be stated in the docs rather
  than implied away.
- The definition columns keep existing but lose their authorship, which is a
  permanent asymmetry between those columns and the rest of the table.

### Neutral

- The lifecycle, tombstone and audit guards remain meaningful and are revised only
  where a symbol genuinely moved.
- `provider_connections` keeps its name as a projection; the *configuration*
  section of that name is renamed (see §6) because it holds refresh policy, not
  connections.

## 6. Compatibility and migration

- **Configuration version.** The declaration is a new top-level `connections`
  section and bumps `CONFIG_VERSION`; `Config::migrate` gains the v1→v2 step.
- **The name collision is removed.** The existing `provider_connections`
  configuration section holds eight refresh-policy numbers and no connections. It
  becomes `provider_refresh`, with the old spelling accepted as a deprecated
  alias for one release so an existing file keeps working.
- **First-run import.** On the first start after upgrade the daemon imports
  existing definition rows into the configuration file once, records a receipt,
  and marks the import complete so it never runs again. A declaration that
  already names the same id wins, and the shadowed row is reported.
- **Rollback.** An older build ignores the unknown `connections` section (the
  schema has no top-level `deny_unknown_fields`) and keeps using the rows, so a
  rollback degrades to today's behaviour rather than to an empty catalog.
- **Direct provider configuration is untouched.** `provider.<id>`, provider
  environment variables and the existing credential resolution order keep working
  throughout, as the closed line's migration invariant requires.

## 7. Security and reliability implications

- A declaration may hold a plaintext credential, and that is a supported choice
  rather than a defect. What stays forbidden is emitting it: never into a protocol
  event, a log line, a diagnostic, an audit record, a chat message, or a file the
  user did not author. The emission side already has owners —
  `scripts/check_master_key_resolver.py`, the `Debug` redaction rule and the
  `credential_debug_masks_secret` test.
- The daemon must never persist an interpolated value. This is a hard prerequisite
  (the write-authority milestone), not a follow-up: an interpolated `${VAR}`
  written back to disk converts an `env` reference into a plaintext key the user
  never chose, and that is now the one way this decision leaks. The same defect
  already exists on the theme, panel and status-line paths today.
- The audit trail stays append-only in the database. It is not expressible in the
  file and must not be made expressible.
- A malformed declaration must fail loudly. The current loader aborts every layer
  on one parse error and `load_or_default` then swallows it behind a warning; the
  declaration path must name the offending connection and layer instead of
  collapsing the configuration to defaults.

## 8. Verification

- `codegg validate` reports a bad declaration by connection id and reason, warns
  when a plaintext credential sits in a project-scoped file, and never prints the
  credential itself.
- A guard proves the projection is the only author of the definition columns: no
  production path inserts or updates them except the materializer.
- The two connection guards are revised only where a symbol moved, with the
  vanished surface named, and each keeps its `--self-test`.
- A round trip is demonstrated: declare a connection in the file, start the
  daemon, select it for a session, edit the file, and observe the projection
  follow — with the audit trail recording each transition.

## 9. Supersession

This ADR supersedes no earlier ADR. It amends the ownership boundary recorded by
the closed `provider-connections-roadmap` in place: that line's milestones,
closure records and guards remain historical evidence for the lifecycle, and this
document is the authority for where a connection's definition lives.

## Source verification

Checked 2026-12-09 against `crates/codegg-core/src/provider_connections.rs`
(`ProviderConnectionStore::create`, `ProviderConnection`, `SecretBindingLocator`,
`ProviderConnectionState`), `crates/codegg-config/src/paths.rs`
(`load_config_document`, `interpolate_env_vars`, `merge_configs`),
`crates/codegg-config/src/schema.rs` (`Config::load`, `save_to`, `ProviderConfig`,
`ProviderConnectionsConfig`, `CONFIG_VERSION`),
`crates/codegg-tui/src/app/mod.rs` and `crates/codegg-tui/src/commands/appearance.rs`
(the `save_global` call sites), `architecture/storage-catalog.md`, and the two
`scripts/check_provider_connections_*.sh` guards. Not runtime-probed: the
`save_global` consequences are read at both ends of the call chain.
