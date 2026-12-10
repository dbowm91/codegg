# C004 closure — import, reconciliation and the delete journal

Status: **closed** 2026-12-10.
Plan: `plans/implementation/config-declared-connections/004-import-reconciliation-and-the-delete-journal.md`.
Roadmap: `plans/subsystems/config-declared-connections-roadmap.md` §7, C004.
Baseline commit: `ffcacba68`. Implementation commits: `0cbba73b6` (WP-A),
`e78fc2175` (WP-B and the C003 regression repair), `ae534f706` (the clippy
repair WP-A and C002 left), `023cf5de5` (WP-C and WP-E), `7df91c105` (WP-D).
Closure commit: this one.

## 1. Executive finding

The milestone's capability boundary is complete and its scope did not creep.
Five work packages landed: the declaration field contract and its defaults
(WP-A), credential materialisation and retraction (WP-B), the one-time import
with its receipt and its shadowing rule (WP-C), the removal semantics and the
delete journal (WP-D), and the intake parity proof (WP-E). The C003 regression
this milestone inherited — four red tests shipped in `ffcacba68` — is repaired,
and the repair is recorded in the plan's dated amendment rather than left
implicit.

Two further repairs are inside this milestone rather than left for the next one,
because the full gate found them here: the test-isolation defect that put a
test's own connection into the owner's configuration file (`71de25973`), and
the shipped YAML example that this milestone's own grammar rule had made
invalid (`6c2f155be`). §4 records both, and the gate that found them.

Two contracts changed in ways that contradict C003. Both are deliberate, both
carry a dated amendment in the C003 plan, and both are reconciled here.

1. **A replaced connection is retired in place, not purged.** C003 recorded
   that a declaration which vanishes goes through the provisioner's delete path
   so the tombstone, the purge and the credential drop all run. That is still
   true of an *explicit* removal. A *rotation* is not a removal:
   `create_connection` mints a fresh `ProviderConnectionId`, so the retired
   declaration is a different key from the replacement's. Its declaration leaves
   the file and its row stays, with its `disabled` state, its `tombstoned`
   lifecycle row, its tombstone record, its audit history and the sessions
   repointed at the replacement. `retired_by_replacement` (`src/core/eggpool.rs`)
   tells the two apart by the audit trail: `replace:superseded` present and
   `transition:tombstoned` absent means a rotation, so the reconcile pass does
   not purge that row.
2. **The pin survives a removal.** `ProviderConnectionStore::detach_sessions`
   cleared `session.provider_connection_id` together with the `selected_session`
   reference rows, so a removed connection left the session unbound and the
   next turn fell back to the ambient store — a provider the user never chose.
   The method is now `release_session_references`: it drops the reference rows,
   so session history still never blocks a purge, and it leaves the pin alone.
   `classify_durable_model_selection` (`src/core/session_selection.rs`) reports
   `DurableModelSelection::ConnectionMissing`, and the turn path
   (`src/core/daemon_turns.rs`) refuses that classification with the
   `connection_missing` code.

Neither divergence is a silent weakening. The first is what keeps the file's
claim equal to the set of live declarations: with the retired declaration still
in the file, every reconcile pass would try to materialise it and be refused,
because `materialize_declaration` answers `Conflict` for a tombstoned row. The
second is what makes a removal visible to the session that was pinned to it.

## 2. Requirement-to-evidence matrix

The ten tests of the plan's §10, in the plan's order. `Baseline` is the
measured proof against `ffcacba68`; see §4.

| # | Requirement | Test | Result | Baseline |
|---|---|---|---|---|
| 1 | `api_key` with `value` authenticates a turn | `src/core/eggpool.rs::declared_api_key_value_materializes_and_pins_its_credential`; `tests/provider_declaration_parity.rs::inline_and_stored_declarations_materialize_the_same_active_turn_credential` | pass | fails — no credential locator is produced |
| 2 | `api_key` with `env` authenticates when the variable is set, and is `CredentialMissing` with no binding when it is not | `src/core/eggpool.rs::declared_api_key_env_materializes_when_set`; `src/core/eggpool.rs::declared_api_key_env_without_value_is_missing_and_unbound` | pass | fails — no locator when the variable is set, and `Active` with no binding when it is not |
| 3 | A declaration carrying only `provider_kind`, `endpoint` and `auth` validates, and the defaults resolve | `crates/codegg-config/src/schema.rs::connection_declaration_minimum_fields_validate`; `crates/codegg-config/src/schema.rs::connection_declaration_defaults_http_tls_policy_and_refuses_other_schemes` | pass | fails — `display_name`, `tls_policy` and `scope` are required at load, and an HTTP declaration has no TLS default |
| 4 | A grammar-unsafe `display_name` is refused | `crates/codegg-config/src/schema.rs::connection_declaration_rejects_unsafe_display_names` | pass | fails — the unsafe name is accepted |
| 5 | Removing an `env` reference retracts the stored secret | `src/core/eggpool.rs::removing_declared_env_reference_retracts_bound_credential` | pass | fails — the stored record survives |
| 6 | The import writes one declaration per unrecorded row, a second run writes nothing, and the receipt names the ids | `src/core/eggpool.rs::the_import_writes_one_declaration_per_unrecorded_row`; `src/core/eggpool.rs::a_second_import_takes_nothing_and_leaves_the_file_alone`; `src/core/eggpool.rs::a_dry_run_import_writes_nothing`; `src/core/eggpool.rs::the_imported_declaration_projects_onto_the_row_it_describes` | pass | absent — `codegg connections import` is an unrecognized subcommand |
| 7 | A row and a declaration sharing an id leave the declaration authoritative | `src/core/eggpool.rs::the_import_adopts_a_row_the_file_already_declares` | pass | fails — the reconcile answers `InvalidDeclaration`, so the declaration never reaches the row |
| 8 | A session pinned to a removed declaration refuses with `ConnectionMissing` | `src/core/daemon_turns.rs::a_session_pinned_to_a_removed_connection_refuses_the_turn` | pass | fails — the removal clears the pin |
| 9 | A blocked purge survives reconcile without being re-materialised as live | `src/core/eggpool.rs::reconciliation_adopts_hand_edits_and_keeps_blocked_removal_pending` | pass | holds — the baseline already records the tombstone transition |
| 10 | `codegg validate --config codegg.example.jsonc` exits 0 | the shipped binary, measured in §4 | exit 0 | holds — the baseline also exits 0 |

The C003 regression this milestone inherited is repaired by `e78fc2175`:
`successful_provision_persists_redacted_connection_and_catalog`,
`connection_replacement_repoints_only_sessions_pinned_to_the_retired_id`,
`reusing_a_name_replaces_that_connection` and
`connection_summary_omits_the_hint_without_a_credential_binding` are green,
and their assertions were kept — the code changed to satisfy them.

The plan's §13 acceptance criteria, and the evidence for each.

| # | Criterion | Evidence | Result |
|---|---|---|---|
| 1 | An upgraded catalog round-trips into the file with no connection lost, and a re-run does not import twice | the isolated-home transcript in §4; `the_import_writes_one_declaration_per_unrecorded_row`; `a_second_import_takes_nothing_and_leaves_the_file_alone` | pass |
| 2 | A declaration authenticates through `stored`, `api_key` with `value` and `api_key` with `env` | `declared_api_key_value_materializes_and_pins_its_credential`; `declared_api_key_env_materializes_when_set`; `declared_api_key_env_without_value_is_missing_and_unbound`; the stored form is the create path's own materialisation | pass |
| 3 | No connection reports `Active` while unable to produce a credential | `declared_api_key_env_without_value_is_missing_and_unbound` asserts `CredentialMissing` with no binding | pass |
| 4 | A hand edit and a `/connect` create produce declarations of the same shape | `tests/provider_declaration_parity.rs::inline_and_stored_declarations_materialize_the_same_active_turn_credential` | pass |
| 5 | The three removal questions have a defined, tested answer | `a_session_pinned_to_a_removed_connection_refuses_the_turn`; `the_journal_keeps_a_rotated_row_out_of_the_removal_set`; `a_removal_drops_the_credential_with_the_row` | pass |
| 6 | `scripts/verify.sh quick` exits 0 | §4 | pass |
| 7 | `scripts/verify.sh full` has been run | §4 | pass — green at the milestone's tip: 264 guards, clippy clean, 18,639 tests passed and 12 skipped |

## 3. Production implementation evidence

### WP-A — the field contract

- `ConnectionDeclaration::resolve` (`crates/codegg-config/src/schema.rs`) is the
  one resolution entry point, and `Config::validate` calls it, so validation and
  materialisation cannot disagree.
- Four fields default: `display_name` from the connection id, `tls_policy` from
  the endpoint scheme, `auth` stored with `account_id` equal to the connection id,
  and `enabled` true. `scope` defaults only where the layer supplies the
  reference, which is the global layer, so `Config::validate` — which sees the
  merged document and cannot know a declaration's layer — stops requiring it and
  the materialiser owns it instead.
- An explicitly supplied `display_name` must satisfy `is_grammar_safe_name`, the
  check `/connect` already applies. The deprecated top-level `account_id` still
  parses, still loses to `auth.stored.account_id`, and a declaration setting both
  to different values is a validation error rather than a silent precedence.
- `codegg.example.jsonc` no longer ships the grammar-unsafe `display_name`, so
  the example demonstrates the default.

### WP-B — a declaration can authenticate

- `declaration_input` (`src/core/eggpool.rs`) reports the resolved auth intent
  instead of special-casing `AuthConfig::Stored`.
- `reconcile_once` resolves `auth` through the same `AuthResolver` that
  `resolve_provider_credential` uses for the `providers` surface, so `env`,
  `value` and `encrypted_value` behave identically.
- Success writes the secret under the declaration's provider and account, sets
  `secret_binding` and state `Active`. Failure writes no binding, sets
  `CredentialMissing`, and records the reason.
- Retraction: the store entry is removed when the declaration stops resolving,
  and the credential is dropped with the row when the declaration vanishes.
- The revision tracks the *definition*, not the lifecycle state, so a lifecycle
  transition alone does not move it, and a newly created connection publishes at
  revision 1.
- A disabled declaration carries no secret binding.

### WP-C — the one-time import

- The surface is `codegg connections import [--dry-run]`, which sends
  `CoreRequest::ProviderConnectionImport` to
  `ProviderConnectionProvisioner::import_declarations` (`src/core/eggpool.rs`).
  It is local-only, its authorization descriptor is `ScopeKind::Opaque`, and it
  is not a composer command.
- The candidate set is the rows that carry no `config:materialized` audit event
  — the file has never described them — and whose effective state is `active` or
  `credential_missing`. A `disabled` or retired row is skipped with a named
  reason.
- The shadowing rule: a declaration already in the file wins, and the import
  adopts the row instead of rewriting the declaration.
- Adoption is the `config:materialized` audit event, written *after* the file
  write, so a marker without a declaration cannot let the reconcile pass purge
  the row it was meant to describe. There is no new column and no second
  mechanism.
- The provider id is recovered from the row's `secret_provider_ref`, with the
  `provider_kind` column only as the fallback for an unbound row: the column is
  the storage key of the provider kind, so it reads `openai_compatible` for a
  provider whose id is `custom`.
- Every declaration lands in one atomic multi-delta replace through
  `apply_deltas_to_path` (`crates/codegg-config/src/config_write.rs`), the same
  splicer, re-parse and conflict check as the single-delta writer.
- The receipt is `connection-import.json` beside the global configuration file,
  written atomically. It is the record of the run; the ownership marker is what
  makes a re-run a no-op, so the two do not duplicate each other.
- A dry run writes nothing at all: no file, no event, no receipt.

### WP-D — removal semantics and the delete journal

- `release_session_references` (`crates/codegg-core/src/provider_connections.rs`)
  replaces `detach_sessions`. It drops the `selected_session` reference rows and
  leaves `session.provider_connection_id` alone; `active_runtime` and
  `provisioning_operation` still block a purge, because they describe work in
  flight.
- The `ConnectionMissing` arm is split out of the `Unselected | RevisionMoved`
  fall-through in `src/core/daemon_turns.rs` and refuses with the
  `connection_missing` code and `pinned_connection_missing_message`.
- The journal is the audit trail, and it is enough: `replace:superseded` for a
  rotation and `transition:tombstoned` for an explicit removal. No table was
  added, so `docs/storage-table-owners.toml` and `architecture/storage-catalog.md`
  are untouched.
- `RevisionMoved` is deliberately untouched. The connection is present, so the
  session's provider has not changed, and WP-D's requirement is about a
  *removed* connection.

### WP-E — intake parity

- `codegg.example.jsonc` validates and no longer demonstrates an inert form.
- `tests/provider_declaration_parity.rs` proves that an inline declaration and a
  stored declaration materialise the same active turn credential, so the two
  intake paths produce one shape.

### A writer surface appeared, and it was dispositioned

`src/core/eggpool.rs` became a writer surface for the global configuration file
when the import landed. The plan's WP-C premise that no disposition entry was
needed is falsified and corrected in the plan: `docs/writer-disposition.toml`
gained an entry keyed by path and symbol in the same diff.

## 4. Verification executed

### Commands run (local, not CI)

```text
cargo test -p codegg-core                                       1200 passed, 0 failed
cargo test -p codegg --lib                                      5421 passed, 0 failed, 5 ignored
cargo test -p codegg --lib eggpool                                 66 passed, 0 failed
cargo test -p codegg --lib -- daemon_turns                          28 passed, 0 failed
cargo test -p codegg-protocol                                      362 passed, 0 failed
cargo test -p codegg --test provider_declaration_parity               1 passed, 0 failed
cargo test -p codegg-config                                        177 passed, 0 failed
cargo clippy --workspace --all-targets --locked -- -D warnings       exit 0
./target/debug/codegg validate --config codegg.example.jsonc         exit 0, Configuration is valid
scripts/verify.sh quick                                            passed
```

### Guards

```text
bash scripts/check_provider_connections_m4_coverage.sh
bash scripts/check_provider_connections_tombstone_compat.sh
python3 scripts/check_config_write_authority.py
python3 scripts/check_writer_disposition.py
python3 scripts/check_authorization_matrix.py
python3 scripts/check_audit_coverage.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
python3 scripts/check_doc_budget.py
```

Every one passed unchanged. No guard was widened and no caller set was grown in
this milestone: the import writes through `apply_deltas_to_path`, which lives in
the module `scripts/check_config_write_authority.py` already owns, so the guard's
`--self-test` still passes without an edit. The plan's premise that the guard
would widen is corrected in the plan rather than in the guard.

### The isolated-home transcript

Run under `HOME=/tmp/codegg-import-probe/home`,
`CODEGG_DAEMON_HOME=/tmp/codegg-import-probe/home/daemon` and
`CODEGG_DATA_HOME=/tmp/codegg-import-probe/home/data`, so the owner's real
catalog at `~/Library/Application Support/codegg/` and `~/.codegg/sessions.db`
were never touched; their timestamps predate the probe.

One legacy `provider_connections` row (`probe-legacy-0001`, kind `openai`,
display `probe-legacy-provider`, endpoint `https://api.openai.com/v1`, tls
`required`, scope `personal`/`local-owner`, secret refs `probe-secret-0001` /
`openai` / `probe-account-0001`, state `active`, revision 1, no audit event) was
inserted directly with `sqlite3` into
`$CODEGG_DATA_HOME/codegg/codegg.db`.

```text
$ codegg connections import --dry-run
Connection import (dry run): nothing was written
  File: .../Library/Application Support/codegg/codegg.yaml
  Declarations written: 1
  Adopted: 0

$ codegg connections import
Connection import <run id>
  File: .../Library/Application Support/codegg/codegg.yaml
  Declarations written: 1
    probe-legacy-0001
  Adopted: 0

$ codegg validate --config .../Library/Application Support/codegg/codegg.yaml
Configuration is valid: ...

$ codegg connections import
  Declarations written: 0
  Adopted: 1
```

The first run wrote the declaration to the global configuration file, wrote
`connection-import.json` beside it, and recorded exactly one `config:materialized`
audit event with the revision unchanged at 1 and the `secret_ref` preserved. The
second run wrote no declaration and added no event. `codegg daemon stop` stopped
the daemon afterwards.

### The baseline-fails proofs

Measured in the detached worktree `/tmp/codegg-c004-baseline`, pinned at
`ffcacba68`, the C003 tip. The live tree was not touched by the measurement:
the worktree carried test-only probes that assert this milestone's contract
against the baseline code, and every probe is named below so the measurement
can be repeated.

Seven of the ten requirements are strict baseline-fails — the probe fails at
`ffcacba68` and the shipped test passes at `7df91c105`. The other three are
stated with the reason and the nearest available baseline evidence, because
the capability did not exist at the baseline in any observable form, or
because the baseline already held the property.

| # | Probe in the detached worktree | Baseline observation at `ffcacba68` |
|---|---|---|
| 1 | `c004_probe_api_key_value_yields_locator` | fails — `api_key.value` produces no credential locator |
| 2 | `c004_probe_api_key_env_set_yields_locator`, `c004_probe_api_key_env_missing_is_credential_missing` | fails — no locator when the variable is set, and `Active` with no binding when it is not |
| 3 | `c004_probe_minimum_declaration_validates`, `c004_probe_http_tls_policy_defaults`, `c004_probe_unsupported_scheme_is_refused`, `c004_probe_global_declaration_resolves_missing_scope` | fails — the load refuses a declaration that carries only `provider_kind`, `endpoint` and `auth`, naming `display_name`, `tls_policy` and `scope` as required; an HTTP declaration has no TLS default; an unsupported scheme is accepted; and a global declaration with no scope is refused |
| 4 | `c004_probe_unsafe_display_name_is_refused`, `c004_probe_default_display_name_is_accepted`, `c004_probe_example_display_names_are_grammar_safe` | fails — the unsafe name is accepted, the id does not default the display name, and the shipped example carried the name `Work Anthropic` |
| 5 | `c004_probe_env_reference_removal_retracts_record` | fails — the stored record survives the removal |
| 6 | the import surface | absent — `codegg connections import` exits 2 with `unrecognized subcommand 'connections'` |
| 7 | `c004_probe_existing_row_is_adopted_from_declaration` | fails — the reconcile answers `InvalidDeclaration`, so the declaration never reaches the row |
| 8 | `c004_probe_removed_connection_keeps_session_pin` | fails — the removal clears the pin, `left: None` |
| 9 | the journal assertion added to `reconciliation_adopts_hand_edits_and_keeps_blocked_removal_pending` | holds — the baseline already records `transition:tombstoned`, so this requirement is a stronger assertion on a baseline-passing behaviour rather than a baseline-fail |
| 10 | the shipped binary | holds — `codegg validate --config codegg.example.jsonc` exits 0 at the baseline too, because the baseline accepted the very display name the schema now refuses |

The three that are not strict baseline-fails are named as such rather than
dressed up. The import's surface did not exist at the baseline, so no probe
could exercise it and the CLI's own refusal is the evidence. The blocked
purge's journal was already written by the baseline, so C004's test tightens
an assertion that already held. The example config validated at the baseline
for the wrong reason — the baseline accepted a display name the schema now
refuses — so requirement 10 is a non-regression, and the example's own name
is what this milestone corrected.

### The repair the full gate required — the declaration write stays out of the user's file

C003 made `/connect` write the connection's declaration to the global
configuration file, and the provisioner resolved that file itself. An
integration test links the library without `cfg(test)`, so the unit-test seam
that redirected the write to a temporary directory never applied, and the
test's own connection went into the user's real `codegg.jsonc`.

The repair, committed as `71de25973` inside this milestone, makes the
constructors that resolve the user's file crate-private —
`ProviderConnectionProvisioner::new` and `with_credential_store` — and adds
`ProviderConnectionProvisioner::with_credential_store_and_config_path`, which
a test names with an isolated file. The rule is enforced by the compiler
rather than by a guard, which is the stronger form of it: an integration test
cannot construct a provisioner that writes to the user's file at all.

### The second repair the full gate required — the shipped examples satisfy the grammar

C004 made an explicitly supplied `display_name` invalid unless it satisfies
`is_grammar_safe_name`, and it corrected the one shipped sample it knew about:
`codegg.example.jsonc` no longer carries a `display_name` at all. The CLI's
YAML starter template still carried `display_name: Work Anthropic` and
`display_name: Local provider`, so uncommenting the shipped examples produced a
file the schema refuses, and the full gate's
`codegg-cli::bin/codegg edit_command_tests::new_yaml_template_and_commented_connection_examples_validate`
failed on both of them.

The repair, committed as `6c2f155be` inside this milestone, drops the
`display_name` from both examples — the default is the connection id — and says
so in the template's own comment. It also covers the sample that was already
correct: `the_shipped_example_config_validates` in
`crates/codegg-cli/src/main.rs` parses and validates `codegg.example.jsonc`
itself, so a shipped sample the schema would refuse fails the suite instead of
waiting for a manual `codegg validate`.

### The full gate

`scripts/verify.sh full` was run at this milestone's tip in a detached
worktree outside `/tmp` — the `permission` suite's temp-root case fails there
— with `NEXTEST_NO_FAIL_FAST=1`, so one pass enumerated every failure instead
of stopping at the first. The tree was the C004 implementation tip `7df91c105`
plus the two repairs this record describes, `71de25973` and `6c2f155be`.

```text
==> guards: tier=all plain=146 self-test=118 jobs=8
==> guards: 264 passed, 0 failed in 312.8s
==> CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets --locked -- -D warnings
==> CARGO_BUILD_JOBS=2 cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper
==> CARGO_BUILD_JOBS=2 cargo nextest run --workspace --locked --profile ci
     Summary [ 435.445s] 18639 tests run: 18639 passed, 12 skipped
     Summary [   2.375s]  107 tests run:  107 passed, 5374 skipped
     Summary [   7.644s]  137 tests run:  137 passed, 0 skipped
==> Full verification passed.
VERIFY_FULL_EXIT=0
```

**The gate is what found both repairs, and neither was visible from the
milestone's own commands.** The first run, at `7df91c105`, failed at
`provider_reconnect_e2e::reconnecting_replaces_the_active_connection` with
`DeclarationConflict` — the test-isolation defect the first repair section
describes. The second run, at `71de25973`, had run 9,265 of 18,638 tests
before it failed at
`codegg-cli::bin/codegg edit_command_tests::new_yaml_template_and_commented_connection_examples_validate`
— the shipped-example defect the second repair section describes. Both live
in suites the milestone's §4 command list does not run, which is why the
milestone's own evidence was green while the tree was not. The third run, at
`6c2f155be`, is green end to end.

## 5. Invariant review

| Invariant (plan §4) | Evidence | Result |
|---|---|---|
| One write authority for the configuration file; every write goes through `ConfigDelta` with `apply_delta` or `apply_deltas` | `scripts/check_config_write_authority.py` passes unchanged, and the import writes through `apply_deltas_to_path` in the same module | holds |
| The file is the authority for the definition, the row is its projection, and the credential store is the projection of the declaration's `auth` | `materialize_declaration` rewrites every definition column from the declaration on each reconcile; `the_imported_declaration_projects_onto_the_row_it_describes` proves the projection is a no-op on the row's definition columns | holds |
| `Active` means the connection can authenticate; no state is assigned optimistically to avoid a lookup | `declared_api_key_env_without_value_is_missing_and_unbound` asserts `CredentialMissing` with no binding when the variable is absent | holds |
| No milestone adds an emission surface; redaction is unchanged | the declaration may carry a plaintext key, and no protocol event, log line, diagnostic, audit record or chat message carries it; the import's report names ids and reasons only | holds |
| A guard is extended deliberately and never weakened; a widening of a recorded caller set or action set is stated in the diff that needs it | no guard was widened in this milestone; the plan's premise that one would widen is corrected in the plan | holds |
| Plans and documentation cite paths and symbols, never line numbers | the plan's amendments and this record name paths and symbols throughout | holds |
| A test never writes to the user's global configuration file | the constructors that resolve it are crate-private (`71de25973`), so an integration test cannot construct a provisioner that writes there; the restored `codegg.jsonc` validates and carries no test endpoint | holds — the invariant was added by the repair the full gate required, and the plan's §4 does not list it |

## 6. Failure and recovery review

- **A partial import resumes.** Every write is verified by the re-parse inside
  the delta writer, and the ownership marker is recorded only after the file
  write, so an import that stopped between the two leaves a row the next run
  still considers a candidate.
- **A concurrent hand edit is caught.** The delta writer's conflict check refuses
  a file that moved between the read and the write, and the import reports the
  refusal rather than retrying blindly.
- **A credential write that fails after the declaration write** leaves
  `CredentialMissing`, never `Active`.
- **A daemon restart mid-import** continues from the unrecorded ids; the daemon
  singleton is already enforced by the `daemon.lock` flock.
- **A declaration that stops resolving is retracted** at the next reconcile, so a
  cancelled edit converges to the file.
- **A removal is not a rotation, and a rotation is not a removal.** The audit
  trail is the discriminator, and the reconcile pass reads it rather than
  guessing from the row's state.
- **A removed connection's session refuses.** The pin survives, so the next turn
  reports `connection_missing` instead of silently running on the ambient store.
- **A purge blocked by an in-flight reference** persists as blocked, keeps its
  tombstone, and is not re-materialised as live by the next reconcile.

## 7. Migration and compatibility review

- **No version bump.** `CONFIG_VERSION` stays `1`, as C002's amendment recorded.
- **The deprecated top-level `account_id`** keeps loading, and a file C002 wrote
  still parses.
- **A grammar-unsafe `display_name` is now invalid.** That is a deliberate
  break. Nothing carrying it has been released, so the cost is deleting the
  field; the alternative would be a warning plus the bare-key fallback the TUI
  already uses.
- **The import is additive and idempotent**, and a dry run writes nothing.
- **An `env` reference is now read at reconcile and stored durably.** That is the
  one behavioural change the owner decision produced, and it is documented in
  `docs/providers.md`.
- **A project-layer declaration still does not materialise.** `read_global_declarations`
  reads the global file only, so C003's R8 remains a stated limit rather than an
  implicit gap.

## 8. Security review

- **No emission surface was added.** The declaration may hold a plaintext key
  (ADR-0084 D3), and no protocol event, log line, diagnostic, audit record or
  chat message carries it.
- **The import is local-only** and its authorization descriptor is
  `ScopeKind::Opaque`, so a team principal fails closed and only the local owner
  may run it. It is instrumented rather than uninstrumented: it maps to
  `config_change` through `INSTRUMENTED_OPERATIONS`, so the audit trail records
  the run.
- **The credential is filed under the declaration's own provider and account.**
  The provider id is recovered from the row's `secret_provider_ref`, not from the
  storage key, so a credential is never filed under a provider the user did not
  name.
- **The receipt is a record, not a secret.** It names ids, the run id, the file
  path and the skip reasons. No credential value is written to it, to the log,
  or to the audit event.
- **A declaration the file would refuse is never written.** Every candidate is
  resolved through `ConnectionDeclaration::resolve` and its endpoint validated
  against its TLS policy before the write.
- **The import writes one file, atomically.** A partial file is not reachable.

## 9. Documentation and operations

| Document | What changed |
|---|---|
| `architecture/provider.md` | credential materialisation and retraction, the removal semantics, the journal, and a dated source-verification note |
| `architecture/config.md` | the declaration field contract and the resolution entry point |
| `architecture/audit.md` | the import's instrumentation |
| `architecture/overview.md` | the re-measured `## Verified counts` rows and a dated reconciliation note |
| `docs/providers.md` | the two intake paths, the `env` persistence consequence, the global-layer limit, the grammar rule for `display_name`, and the removal paragraph |
| `docs/configuration.md` | the declaration fields, which default, and that `endpoint` is required |
| `docs/cli.md` | `codegg connections import` |
| `.opencode/skills/provider-auth/SKILL.md` | rule 6b-1, the declared-auth and removal rules |
| `.opencode/skills/config/SKILL.md` | the field contract |
| `codegg.example.jsonc` | a declaration that authenticates and validates |
| `plans/implementation/config-declared-connections/003-connect-writes-the-config.md` | the dated amendment recording that the pin survives a removal |
| `plans/implementation/config-declared-connections/004-import-reconciliation-and-the-delete-journal.md` | five dated amendments |

The manifests were re-banked deliberately, each written only by its sanctioned
`--bank`, each with the reason stated: `docs/comment-budget.toml` at 143307
comment lines and 1280618 words, `docs/skill-budget.toml` at 316513 bytes, and
`docs/test-portfolio.toml` at 19155 test functions. The
`architecture/overview.md` count rows were re-measured with
`scripts/measure_overview_counts.py` and `scripts/measure_test_portfolio.py`,
not incremented.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The baseline-fails proofs for the ten tests are recorded in §4 from a detached worktree at `ffcacba68`; three of them are recorded as not strict baseline-fails, with the reason and the nearest available baseline evidence | The plan's §15 asks for a proof per test; the import's surface did not exist at the baseline, and the journal and the example validation were already held there | none — recorded, and the substitute evidence is named |
| low | A project-layer declaration still validates and merges but never materialises | C003's R8 remains open; the global layer is the only layer `/connect` writes | C005 and the roadmap decide whether the project layer gets its own materialisation |
| low | `DurableModelSelection::RevisionMoved` still falls back to the client-supplied model string | A connection whose revision moved is present, so the session's provider has not changed | a separate question, outside this milestone's removal scope |
| low | The removal of a retired declaration happens after the publishing transaction commits | A crash in that window leaves a declaration for a retired connection; reconcile skips it rather than resurrecting it, and the stale declaration is inert until the file is edited | none — stated in the plan's amendment |

No finding is critical, high or medium.

## 11. Roadmap disposition

**Milestone closed.** C004's objective is met: existing rows are imported once
with a durable receipt and a stated shadowing rule, a declaration authenticates
through every `auth` form the schema accepts, and a removed declaration has
defined and tested effects on the session that references it, on the credential
it used, and on a purge that was already blocked.

The dependency audit that the closure requires was run: C005
(`plans/implementation/config-declared-connections/005-retire-the-definition-authorship.md`,
written as part of this closure) depends on C004 alone. Its hard dependency is
now discharged, so it moves from `blocked` to `ready` in the same commit.

## 12. Registry updates

- `plans/registry.md`, the subsystem row for Config-declared provider
  connections: C004 closed 2026-12-10, C005 next.
- `plans/registry.md`, the C004 implementation-plan row: **closed 2026-12-10**,
  with a link to this record.
- `plans/registry.md`, the C005 implementation-plan row: **ready**, with the
  plan written as part of this closure.
- `plans/subsystems/config-declared-connections-roadmap.md` §12: the C004 row
  becomes **closed 2026-12-10** with this record, and the C005 row becomes
  **ready** with its plan.
- `plans/subsystems/config-declared-connections-roadmap.md` header: the status
  line records C001–C004 closed and C005 ready.

## Source verification

Checked 2026-12-10 against `ConnectionDeclaration`, `ConnectionDeclaration::resolve`,
`validation_errors` and `is_grammar_safe_name` in
`crates/codegg-config/src/schema.rs`; `apply_delta`, `apply_deltas`,
`apply_deltas_to_path` and `check_connection_ids` in
`crates/codegg-config/src/config_write.rs`; `ProviderConnectionStore::{create,
update, materialize_declaration, adopt_config_materialized,
release_session_references, delete_permanently, purge, purge_eligibility,
transition}` in `crates/codegg-core/src/provider_connections.rs`;
`declaration_input`, `declaration_for_spec`, `declaration_for_row`,
`declaration_for_import`, `import_skip_reason`, `import_declarations`,
`write_import_receipt`, `write_file_atomically`, `retired_by_replacement` and
`drop_credential_if_purged` in `src/core/eggpool.rs`;
`DurableModelSelection`, `classify_durable_model_selection` and
`pinned_connection_missing_message` in `src/core/session_selection.rs`; the
`ConnectionMissing` arm and `pinned_connection_missing_message` in
`src/core/daemon_turns.rs`; `CoreRequest::ProviderConnectionImport` and
`CoreResponse::ProviderConnectionImported` in `crates/codegg-protocol/src/core.rs`;
`ProviderConnectionImportReportDto` and `ProviderConnectionImportSkipDto` in
`crates/codegg-protocol/src/provider.rs`; `print_connection_import_report` in
`crates/codegg-cli/src/main.rs`; `NEW_CONFIG_TEMPLATE` and
`edit_command_tests::new_yaml_template_and_commented_connection_examples_validate`
in the same file; `shipped_sample_tests::the_shipped_example_config_validates`
in the same file;
`scripts/check_provider_connections_m4_coverage.sh`,
`scripts/check_provider_connections_tombstone_compat.sh` and
`scripts/check_config_write_authority.py`; and the `provider_connections`
section of `architecture/storage-catalog.md`.
