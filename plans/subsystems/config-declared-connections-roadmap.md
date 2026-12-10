# Config-Declared Provider Connections Roadmap

Status: **active — commissioned 2026-12-09. C001, C002 and C003 closed
2026-12-09; C004 and C005 closed 2026-12-10.**

Long-term references:

- `plans/000-long-term-specification.md` §13 (Provider architecture and Eggpool).
- `plans/001-terminology-and-domain-model.md` — provider connection, secret
  reference, scope.
- `plans/002-long-term-roadmap.md#phase-2--eggpool-and-daemon-owned-provider-connections`.

Related ADRs:

- `plans/adrs/ADR-0084-config-declared-provider-connections.md` — **accepted**
  2026-12-09. The authority decision this line implements.
- `plans/adrs/ADR-0047` and the writer-containment line — the writer fence and the
  `docs/writer-disposition.toml` manifest a new writer root must be dispositioned
  in.

## 1. Purpose and ownership boundary

This line moves the *definition* of a provider connection out of the daemon
catalog database and into the configuration file, so that what `/connect`
creates is inspectable, diffable, reviewable and restorable with ordinary file
tools. The database keeps what is not configuration: probe observations,
discovered catalogs, in-flight references, the deletion journal and the
authorization audit trail.

It owns: the connection declaration schema and its validation; the YAML
configuration layer a declaration can live in; the daemon's config writer; the
`/connect` write path; the one-time import of existing rows; and the retirement of
the definition columns' authorship.

It does not own: the provider registry or credential resolution order
(`provider-auth`), the session→connection selection model, the audit schema, the
health-refresh machinery, or model catalogs.

## 2. Work classification

### Invariants

- **A connection definition has exactly one author.** The configuration file is
  it. No client writes a definition column directly once C005 lands.
- **A write never escalates a value.** The daemon never writes an interpolated
  `${VAR}` value, never writes into a layer the user did not edit, and never
  rewrites a file in a different syntax than it found.
- **Credential verdicts stay revision-scoped.** A declaration carries no revision;
  the daemon derives one on materialization.
- **An emitted secret is still forbidden.** No protocol event, log line,
  diagnostic, audit record or chat message carries a credential, declared in the
  file or not.

### Capabilities

- `codegg validate` explains a bad declaration by connection id.
- A user can add, edit, disable, remove and share a connection by editing the
  file, and see the daemon adopt the change.
- `/connect` writes the declaration and the credential, and the result is the same
  as if the user had written the file by hand.

### Infrastructure

- The YAML configuration layer: discovery, precedence, parse, merge, provenance.
- The delta-only, comment-preserving config writer.
- The materializer that projects the file into the connection row family.
- The one-time import and its receipt.

### Polish

- Diagnostics that name the offending connection and layer.
- Documentation of the two-store split and the plaintext trade-off.

## 3. Non-goals

- Replacing the credential store, or making the configuration file the credential
  store.
- Moving health, catalogs, references, tombstones or audit records into the file.
- Removing the connection tables. They remain, as a projection and as state.
- Changing provider resolution order, registration keys, or model addressing.
- Making the file format switchable per layer or per session.
- Deferring the writer fix until after a user-visible surface depends on it.

## 4. Current state

- A connection exists only as rows. `ProviderConnectionStore::create` mints the id
  and inserts; the declarable facts are not reachable from any file.
- `codegg edit` creates `NEW_CONFIG_TEMPLATE`, four comment lines and `{}`, and
  the reader accepts JSON5 through `json5::from_str` after
  `strip_jsonc_comments`.
- YAML support already exists one layer down: `codegg_document::parse_yaml` wraps
  `serde_norway`, bounds input at `MAX_YAML_DOCUMENT_BYTES`, refuses
  multi-document streams and reports `line`/`column`. Config discovery does not
  use it: `global_config_path`, `find_project_config` and `system_config_path`
  probe `.jsonc`, `.json` and `config.json` only.
- The config write path is lossy. `Config::load()` merges all layers and
  `load_config_document` interpolates `${VAR}` before parsing;
  `App::persist_theme_selection`, `persist_panel_hotkeys`, `commit_status_line` and
  `commit_session_panel_sections` then write the whole merged `Config` over the
  global file through `Config::save_global` and `save_to`.
- The config `provider_connections` section is refresh policy, not connections:
  eight non-`Option` numeric fields, six read in `src/core/eggpool.rs`.
- One malformed layer aborts every layer in `Config::load` (a `collect::<Result<
  Vec<_>, _>>` followed by `?`), and `Config::load_or_default` — about two dozen
  call sites including the TUI and the CLI — degrades to defaults behind a
  `tracing::warn!`.

## 5. Target architecture

`connections` is a top-level section keyed by connection id, so the declaration
names the identity that sessions already reference. Its merge shape is
`union-of-keys` with combine depth 2, matching `provider`: a later layer may add a
connection or override one of its fields without restating its siblings.

```yaml
# codegg.yaml — a connection's definition lives here, not in the catalog.
model: anthropic/claude-sonnet-4-20250514

connections:
  work-anthropic:
    provider_kind: anthropic
    display_name: Work Anthropic
    endpoint: https://api.anthropic.com
    scope: personal
    auth:
      type: api_key
      value: "sk-ant-REPLACE-ME"   # accepted; env: and the store also work
    enabled: true

  local-ollama:
    provider_kind: openai-compatible
    display_name: Local Ollama
    endpoint: http://127.0.0.1:11434/v1
    scope: personal
    auth:
      type: env
      env: LOCAL_MODEL_KEY
    enabled: false
```

The declarable fields are exactly the ones `provider_connections` stores as a
definition — `provider_kind`, `display_name`, `endpoint`, `tls_policy`, `scope`,
`auth`, `enabled` — plus the map key, which is the id. Nothing else. A connection
whose declaration is removed is absent; there is no `deleted: true`.

`auth` reuses `AuthConfig`, so `api_key` with `value`, `env` or `encrypted_value`
is accepted on the same terms `provider.<id>` accepts it, and `account_id`
disambiguates several stored accounts.

## 6. Dependency graph

```text
ADR-0084 (accepted)
   |
   +--> C001 config write authority ............ hard, no dependency
   |
   +--> C002 YAML layer + declaration schema ... hard, no dependency
   |
   +--> C003 /connect writes the declaration ... hard on C001 + C002
   |
   +--> C004 import, reconciliation, delete .... hard on C003
   |
   +--> C005 retire the definition authorship ... hard on C004
```

C001 and C002 are independent and may run in either order or in parallel; they
touch disjoint files. C003 is the first milestone a user can see end to end.

Classification: C001 → C002 are **hard** (C003 cannot be correct without either).
C004 → C005 are **hard** in sequence. There is no soft dependency on the closed
provider-connections line: its milestones are closed and are not reopened.

## 7. Milestones

### C001 — The configuration writer applies a delta and never escalates

Class: **invariant**. Depends on: nothing. Plan:
`plans/implementation/config-declared-connections/001-config-write-authority.md`.

Objective: replace the write-the-whole-merged-config path with a delta write that
preserves comments and unrelated keys, writes only the layer the user edited, and
never writes an interpolated value. Deliverable boundary: the writer, its
call sites, and the guard; no connection schema. Exit: a theme change preserves a
comment, leaves a project layer's keys out of the global file, and leaves
`${VAR}` unexpanded.

### C002 — A YAML configuration layer carries a connection declaration

Class: **infrastructure with a capability exit**. Depends on: nothing. Plan:
`plans/implementation/config-declared-connections/002-yaml-config-layer.md`.

Objective: accept YAML as a configuration layer beside JSONC, add the
`connections` section with its schema and merge shape, and make `codegg validate`
explain a bad declaration. Deliverable boundary: reading and validating, plus the
`provider_connections` → `provider_refresh` rename with its alias. Exit: a
`codegg.yaml` with a `connections` block validates, a bad one names the id and the
reason, and an existing JSONC file still loads unchanged.

### C003 — `/connect` writes the declaration

Class: **capability**. Depends on: **C001, C002** (hard). Plan:
`plans/implementation/config-declared-connections/003-connect-writes-the-config.md`.

Objective: `/connect` becomes a typed config mutation — the daemon writes the
declaration through C001's writer and the credential through the existing
secret-bearing request — and the store materializes from the file. Deliverable
boundary: one create, one edit, one delete, through the file. Exit: a connection
created in the TUI is visible with `cat`, an edit made in the file is adopted by
the daemon, and a delete removes the declaration and its credential.

### C004 — Import, reconciliation and the delete journal

Class: **capability**. Depends on: **C003** (hard). Plan:
`plans/implementation/config-declared-connections/004-import-reconciliation-and-the-delete-journal.md`.

Objective: import existing rows once with a receipt and a shadowing rule; define
what a removed declaration does to a session that references it, to the
credential it used, and to a purge that was already blocked. Exit: an upgraded
catalog round-trips into the file with no connection lost, and a re-run does not
import twice.

### C005 — The definition columns lose their authorship

Class: **infrastructure**. Depends on: **C004** (hard). Plan:
`plans/implementation/config-declared-connections/005-retire-the-definition-authorship.md`.

Objective: make the projection the only writer of the definition columns, revise
the two connection guards and the storage catalog deliberately, and document the
two-store split. Exit: a guard proves no production path inserts or updates a
definition column outside `apply_definition`, the one write of those columns,
and both existing guards keep their `--self-test` with any moved symbol named.

## 8. Cross-cutting requirements

- **Storage.** The row family is unchanged by C002 and C003. C004 and C005 are the
  only milestones that may alter a table, and each must update
  `docs/storage-table-owners.toml` and regenerate `architecture/storage-catalog.md`
  with `CODEGG_UPDATE_STORAGE_CATALOG=1 cargo test -p codegg-core storage_catalog`.
- **Protocol.** C003 replaces the *authoring* half of `ProviderConnectionCreate`.
  Whether the variant is retired or kept as the typed mutation is C003's decision
  point, and the answer must leave `is_secret_bearing` truthful.
- **Security.** No milestone may add an emission path. The `Debug` redaction rule
  and `scripts/check_master_key_resolver.py` are the existing owners of that side.
- **Writer disposition.** A new writer root requires a `docs/writer-disposition.toml`
  entry. C001 decides the disposition for the configuration file and records it;
  the manifest is never hand-edited to make a guard pass.
- **Observability.** Every write reports which layer and which connection id it
  changed, so a user can tell a file edit from a daemon write.
- **Docs.** `docs/configuration.md`, `docs/providers.md`, `docs/cli.md`,
  `architecture/config.md` and `architecture/provider.md`; the config catalog is
  regenerated, never hand-edited.

## 9. Verification strategy

- Focused unit coverage per milestone, with a test that fails on the baseline
  before the change (the repo's standing requirement).
- `scripts/verify.sh quick` during the pass and `scripts/verify.sh full` before a
  commit.
- Structural guards: a new guard for the declaration authority (C005), and
  `check_writer_disposition.py`, `check_storage_catalog.py`,
  `check_provider_connections_m4_coverage.sh`,
  `check_provider_connections_tombstone_compat.sh` and
  `check_config_merge_coverage.py` re-run per milestone.
- End-to-end: one isolated daemon home, one `codegg.yaml`, a real `/connect`
  create, a hand edit, a removal, and a session that selects the connection.

## 10. Risks and decision points

| # | Risk or decision | Owner |
|---|---|---|
| R1 | A plaintext key in a project-scoped file can be committed. Mitigated by a validate warning and documentation, not a refusal (ADR-0084 D3). | decided |
| R2 | A create is two writes (declaration + credential) and is not atomic across them. A partial failure must surface as `CredentialMissing` naming the account. | C003 |
| R3 | The file has no compare-and-set against a hand edit. The daemon must serialize its own writes and re-read before writing, or a concurrent edit is lost. | C001 |
| R4 | Retiring the authoring half of `ProviderConnectionCreate` is a protocol change; leaving it in place creates a second author. | C003 stop condition |
| R5 | The one-time import can shadow or duplicate a row. The shadowing rule and the receipt are C004's first work package. | C004 |
| R6 | Converting a user's JSONC file to YAML is forbidden (D5). A surface that offers "convert" must refuse rather than silently rewrite. | C002 |
| R8 | `/connect` has no workspace identity, so a project-layer declaration cannot be written from it. C003 writes the global layer only and refuses a layer it cannot name. | C003 |
| R7 | A declaration must carry every fact the row needs. `scope` was a bare category while `ProviderScope` carries an owner/project/deployment reference; C003 widens `ConnectionScope` rather than deriving a reference. | C003 |

## 11. Completion definition

The line is complete when all five milestones are closed and: a connection's
existence and configuration are answerable from the file alone; no production path
authors a definition column; the audit trail still records lifecycle transitions;
the two connection guards and the storage catalog are accurate; and a user can
move a connection between checkouts with a file copy.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| C001 config write authority | closed 2026-12-09 | `plans/implementation/config-declared-connections/001-config-write-authority.md` | `plans/closure/config-declared-connections/c001-write-authority.md` | — |
| C002 YAML layer and declaration schema | closed 2026-12-09 | `plans/implementation/config-declared-connections/002-yaml-config-layer.md` | `plans/closure/config-declared-connections/c002-yaml-config-layer.md` | — |
| C003 `/connect` writes the declaration | closed 2026-12-09 | `plans/implementation/config-declared-connections/003-connect-writes-the-config.md` | `plans/closure/config-declared-connections/c003-connect-writes-the-config.md` | — |
| C004 import, reconciliation, delete | closed 2026-12-10 | `plans/implementation/config-declared-connections/004-import-reconciliation-and-the-delete-journal.md` | `plans/closure/config-declared-connections/c004-import-reconciliation-and-the-delete-journal.md` | — |
| C005 retire the definition authorship | closed 2026-12-10 | `plans/implementation/config-declared-connections/005-retire-the-definition-authorship.md` | `plans/closure/config-declared-connections/c005-retire-the-definition-authorship.md` | — |

## Source verification

Checked 2026-12-09 against `crates/codegg-core/src/provider_connections.rs`,
`crates/codegg-config/src/paths.rs`, `crates/codegg-config/src/schema.rs`,
`crates/codegg-config/src/document.rs`, `architecture/config-catalog.md`,
`architecture/storage-catalog.md` and the two `check_provider_connections_*`
guards. `codegg validate` was exercised on a JSON5 and a YAML file: exit 0 and
exit 1 respectively.
