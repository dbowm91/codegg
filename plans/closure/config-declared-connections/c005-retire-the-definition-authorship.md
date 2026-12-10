# Config-Declared Connections Milestone C005 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/config-declared-connections/005-retire-the-definition-authorship.md`

Source subsystem roadmap:

- `plans/subsystems/config-declared-connections-roadmap.md` §7, C005

Repository baseline reviewed: `62634744a` — the C004 closure commit

Implementation commits or pull requests:

- `38d1ea13f` — the projection becomes the only writer of the definition
  columns, and the rotation writes the declaration it commits

## 1. Executive finding

The milestone's objective is met, and the milestone turned out to be about a
fourth author rather than about the two it planned for.

The plan counted three functions that can author a connection's definition:
`materialize_declaration`, `create` and `update`, of which the latter two had
no production caller at all. The guard this milestone adds found a fourth —
`rotate_transaction` (`src/core/eggpool.rs`) — and that one was not a
duplicate writer but an opponent of the contract. The configuration file is
the authority for a definition and the reconcile pass projects that
declaration onto the row, so a rotation that changed the row alone was undone
by the next reconcile; and because the rotation prunes the superseded
credential once it commits, the file's stale declaration then resolved to a
credential that no longer existed, so the reconcile retracted the rotated
credential and the connection fell to `CredentialMissing`. The proof is
`a_rotation_survives_the_next_reconcile`, and it fails at the baseline commit
with the endpoint reverted to its pre-rotation value.

The rotation is therefore routed rather than gated: it resolves the declaration
it commits the way the file resolves it, writes that declaration through the
configuration write authority, and projects the row through `apply_definition`
— the one write of the definition columns. A declaration the file would
refuse is a refusal, not a write, and it leaves the row and the file
untouched.

The two legacy authors are retired behind a compile-time gate rather than
deleted, because their meaning is what the import's fixtures depend on: a
legacy row is exactly a row with no `config:materialized` audit event, and
that absence is what makes a row an import candidate. `codegg-core` gains a
`test-support` feature that only the root package's `[dev-dependencies]` turns
on, so under resolver 2 the legacy authoring SQL is not compiled into a
shipped build at all.

`scripts/check_provider_connection_definition_authority.py` makes the
property static rather than conventional: it names `apply_definition` as the
single write site, reads Rust through `scripts/rust_test_scan.py`, and its
self-test proves it rejects a second insert, an update naming a definition
column, a legacy author that lost its gate, a legacy author gated on a
production feature, and a tree whose projection write is gone — and that it
accepts a correctly gated legacy author and a clean tree.

Nothing else changed: no schema change, no migration, no protocol change, no
new table, no guard weakened, and no test deleted.

## 2. Requirement-to-evidence matrix

The eleven tests of the plan's §10, in the plan's order. `Baseline` is the
measured proof against `62634744a`.

| # | Requirement | Evidence | Result | Baseline |
|---|---|---|---|---|
| 1 | A production function outside the projection write that inserts a definition column is refused | `scripts/check_provider_connection_definition_authority.py --self-test`, case "a second insert outside the projection write rejected" | pass | absent — the guard does not exist at the baseline: `python3 scripts/check_provider_connection_definition_authority.py --self-test` exits 2 with "No such file or directory" |
| 2 | A production function outside the projection write that updates a definition column is refused | the same self-test, case "an update of a definition column outside the projection write rejected" | pass | absent — the same file does not exist |
| 3 | A legacy author that lost its gate is refused | the same self-test, case "a legacy author that lost its gate rejected" | pass | absent — the same file does not exist |
| 4 | A tree whose projection write is gone is refused | the same self-test, case "a tree whose projection write is gone rejected" | pass | absent — the same file does not exist |
| 5 | A correctly gated legacy author and a clean tree are accepted | the same self-test, case "a gated legacy author and a clean tree accepted" | pass | absent — the same file does not exist |
| 6 | `codegg-core` builds without the `test-support` feature, and the root package's test build has it | `cargo build -p codegg --locked` exits 0 with the feature off; `cargo tree --workspace --edges normal -e features` names no `test-support` edge; `cargo tree -p codegg --edges dev -e features` names two | pass | absent — `crates/codegg-core/Cargo.toml` has no `[features]` section at the baseline, so `cargo build -p codegg-core --features test-support` fails with "the package 'codegg-core' does not contain this feature: test-support" |
| 7 | The import's candidate set is unchanged: a legacy row is still a candidate and a materialised row is not | `src/core/eggpool.rs::the_import_writes_one_declaration_per_unrecorded_row`; `the_import_adopts_a_row_the_file_already_declares` | pass | holds — the test exists at `62634744a` (`src/core/eggpool.rs::the_import_writes_one_declaration_per_unrecorded_row`) and the C004 closure record measured it green there; the retirement is what must not change it |
| 8 | A reconcile pass still projects the file onto the row family | `the_imported_declaration_projects_onto_the_row_it_describes`; `reconciliation_adopts_hand_edits_and_keeps_blocked_removal_pending` | pass | holds — the same: `the_imported_declaration_projects_onto_the_row_it_describes` and `reconciliation_adopts_hand_edits_and_keeps_blocked_removal_pending` exist at `62634744a` and were measured green there |
| 9 | A rotation survives the next reconcile | `src/core/eggpool.rs::a_rotation_survives_the_next_reconcile` | pass | **fails** — the baseline probe `c005_probe_a_rotation_survives_the_next_reconcile` panics with "the reconcile must not revert a committed rotation": left `http://127.0.0.1:59200/v1`, right `http://127.0.0.1:59203/v1` |
| 10 | A rotation whose display name is not addressable is refused with `declaration_invalid`, and neither the row nor the file changes | `a_rotation_refuses_a_display_name_the_file_would_not_carry` | pass | **fails** — the baseline probe `c005_probe_an_unaddressable_display_name_is_refused` panics with "a display name the file would refuse must not be committed": the baseline commits the name |
| 11 | A connect writes the catalog-derived endpoint into the configuration file, and the file refuses a declaration that carries no endpoint | `a_connect_derives_its_endpoint_from_the_provider_catalog`; `a_connect_writes_the_declaration_it_resolved_into_the_configuration_file`; `crates/codegg-config/src/schema.rs::connection_declaration_requires_an_endpoint` | pass | the behaviour existed since C003 and C004, but no test stated the journey: none of the three test names exists at `62634744a` — `git grep` finds no match for any of them — so the endpoint's source, its arrival in the file and the file's refusal of a declaration without one were three unstated facts |

## 3. Production implementation evidence

### WP-A — the two legacy authors leave the production API

`create` and `update` moved into `mod legacy_authors` in
`crates/codegg-core/src/provider_connections.rs`, behind
`#[cfg(any(test, feature = "test-support"))]`. The file did not move, so the
table's owner did not move and the storage catalog's owner column is
unchanged. `ProviderConnectionUpdate::validate` moved with them: in a
production build nothing validates an update payload, because nothing
consumes one.

`crates/codegg-core/Cargo.toml` gained a `test-support` feature and the root
package's `[dev-dependencies]` gained `codegg-core = { workspace = true,
features = ["test-support"] }`. Under resolver 2 a dev-dependency feature is
absent from `cargo build` and from the shipped binary, so the legacy SQL is
not merely unreferenced in production — it is not compiled into the product.
The gate is the point: the fixtures keep their meaning, because a legacy row
is exactly a row with no `config:materialized` audit event.

### WP-B — the definition-authority guard

`scripts/check_provider_connection_definition_authority.py` is new, has a
`--self-test`, and is wired into `scripts/verify.sh::run_guards` and into
`.github/workflows/ci.yml` in both tiers. The rule is that no production
function may contain SQL that inserts into `provider_connections` or updates
it and names a definition column, except `apply_definition` in
`crates/codegg-core/src/provider_connections.rs`; a violation is reported by
path, function name and the columns it names.

The guard reads Rust through `scripts/rust_test_scan.py` — `iter_source_files`,
`cfg_test_module_spans` and `find_functions` — and matches on the scanner's
literal-preserving view, because the SQL lives in a string literal that the
scanner's mask would hide. It recognises the test-only seam rather than
ignoring it: a module whose gate names only `test` or a test-support feature
is treated as test-only, so a legacy author that lost its gate is reported,
and a legacy author gated on a production feature is reported too.

### WP-C — the two connection guards, revised deliberately

`scripts/check_provider_connections_m4_coverage.sh` gained the import's
request variant, its daemon handler and its route — 8 self-test cases.
`scripts/check_provider_connections_tombstone_compat.sh` gained the journal's
two audit actions, `replace:superseded` and `transition:tombstoned` — 9
self-test cases. Neither extension weakens an existing rule and neither
changed an existing case's expectation.

### WP-D — the storage catalog, revised deliberately

`docs/storage-table-owners.toml` is unchanged, because the owner did not
move. `architecture/storage-catalog.md` was regenerated with
`CODEGG_UPDATE_STORAGE_CATALOG=1 cargo test -p codegg-core storage_catalog`
and is byte-identical: the milestone adds no table, no column and no index.
The two-store split is not written into the generated file, because the
generator would overwrite it.

### WP-E — the two-store split, documented

`architecture/provider.md` carries the contract, `docs/providers.md` and
`docs/configuration.md` carry the user-facing consequence, and
`.opencode/skills/provider-auth/SKILL.md` and
`.opencode/skills/config/SKILL.md` carry the rule lists. Each document that
states a fact carries a dated `## Source verification` note.

### WP-F — the rotation becomes a declaration

`rotate_transaction` resolves the declaration it commits through
`ConnectionDeclaration::resolve` — the same resolution the file performs —
writes it through `write_global_declaration`, and projects the row through
`apply_definition`. The row write and the file write happen inside one
transaction: the file write follows the row write and precedes the commit, so
a file write that fails rolls the row back.

`ProviderConnectionStore::adopt_config_materialized_in` records the ownership
marker inside that transaction, after the file write, for the reason the
import writes its marker after: a marker without a declaration would let the
reconcile pass purge the row it was meant to describe.

`RotationError` gained `DeclarationInvalid`, `DeclarationConflict` and
`DeclarationWrite`, each with its own code in `rotation_error_code`.
`docs/writer-disposition.toml`'s `module.provider_connections` note names the
rotation as a writer of the global configuration file.

### WP-G — the catalog-derived endpoint reaches the configuration file

The endpoint's journey is now stated in three tests: `normalize_generic`
derives it from `SetupEndpointPolicy`, the declaration the connect path
writes carries it into the global configuration file, and the file's schema
refuses a declaration without an endpoint
(`crates/codegg-config/src/schema.rs::connection_declaration_requires_an_endpoint`).

## 4. Verification executed

### Commands run (local, not CI)

```text
cargo test -p codegg-core                                       1200 passed, 0 failed
cargo test -p codegg --lib -- eggpool                             70 passed, 0 failed
cargo test -p codegg --lib -- rotation                             6 passed, 0 failed
cargo test -p codegg --test provider_declaration_parity             1 passed, 0 failed
cargo test -p codegg-cli --bin codegg -- shipped_sample             1 passed, 0 failed
cargo test -p codegg-cli --bin codegg -- new_yaml_template          1 passed, 0 failed
cargo build -p codegg --locked                                    exit 0
cargo tree --workspace --edges normal -e features                  0 test-support edges
cargo tree -p codegg --edges dev -e features                       2 test-support edges
cargo clippy --workspace --all-targets --locked -- -D warnings       exit 0
CODEGG_UPDATE_STORAGE_CATALOG=1 cargo test -p codegg-core storage_catalog
                                                                  6 passed, 0 failed, catalog byte-identical
scripts/verify.sh quick                                            "Quick verification passed"
```

### Guards

```text
python3 scripts/check_provider_connection_definition_authority.py --self-test
bash scripts/check_provider_connections_m4_coverage.sh --self-test
bash scripts/check_provider_connections_tombstone_compat.sh --self-test
python3 scripts/check_comment_budget.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_test_portfolio.py
python3 scripts/check_writer_disposition.py
python3 scripts/check_config_write_authority.py
```

The new guard's self-test passes all six cases. Both extended guards keep
every case they had and pass the ones this milestone adds. No recorded
caller set or action set was widened.

### The baseline-fails proofs

Measured in a detached worktree at `62634744a`, the C004 closure commit.

```text
$ python3 scripts/check_provider_connection_definition_authority.py --self-test
can't open file '.../scripts/check_provider_connection_definition_authority.py': [Errno 2] No such file or directory
exit 2

$ cargo build -p codegg-core --features test-support
error: the package 'codegg-core' does not contain this feature: test-support

$ git grep -c 'a_rotation_survives_the_next_reconcile' 62634744a -- '*.rs'
(no match: none of the milestone's five test names exists at the baseline)

$ cargo test -p codegg --lib -- c005_probe
test core::eggpool::tests::c005_probe_an_unaddressable_display_name_is_refused ... FAILED
test core::eggpool::tests::c005_probe_a_rotation_survives_the_next_reconcile ... FAILED

---- c005_probe_an_unaddressable_display_name_is_refused stdout ----
panicked at src/core/eggpool.rs:7890:9:
a display name the file would refuse must not be committed

---- c005_probe_a_rotation_survives_the_next_reconcile stdout ----
panicked at src/core/eggpool.rs:7838:9:
assertion `left == right` failed: the reconcile must not revert a committed rotation
  left: "http://127.0.0.1:59200/v1"
 right: "http://127.0.0.1:59203/v1"

test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 5426 filtered out
exit 101
```

The two probes are the plan's requirement 9 and requirement 10 written against
the baseline's own API. The second one asserts the refusal without naming
the milestone's error variant, so it compiles against a tree that has no
`RotationError::DeclarationInvalid` — the failure it reports is the
behaviour, not a missing symbol.

### The full gate

### The full gate

`scripts/verify.sh full` was run at this milestone's tip, in a detached
worktree outside `/tmp` — the `permission` suite's temp-root case fails there
— with `NEXTEST_NO_FAIL_FAST=1`, so one pass enumerated every failure instead
of stopping at the first.

```text
==> guards: tier=all plain=147 self-test=119 jobs=8
==> guards: 266 passed, 0 failed in 316.6s
==> CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets --locked -- -D warnings
==> CARGO_BUILD_JOBS=2 cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper
==> CARGO_BUILD_JOBS=2 cargo nextest run --workspace --locked --profile ci
     Summary [ 422.134s] 18644 tests run: 18644 passed, 12 skipped
     Summary [   2.364s]  107 tests run:  107 passed, 5378 skipped
     Summary [   7.660s]  137 tests run:  137 passed, 0 skipped
==> Full verification passed.
VERIFY_FULL_EXIT=0
```

The guard tier grew by one plain guard and one self-test — the definition
authority guard and its self-test — and the sweep by five tests, the
milestone's own. The C004 tip's sweep ran 18,639 tests; this one runs 18,644.

## 5. Invariant review

| Invariant (plan §4) | Evidence | Result |
|---|---|---|
| The configuration file is the authority for the definition; the row is its projection, and no surface may treat the projected copy as an independent authority | `apply_definition` is the only write of the definition columns, and the rotation now writes the declaration it commits — `a_rotation_survives_the_next_reconcile` proves the file's declaration is what survives a reconcile | holds |
| No production path may insert or update a definition column, and in a shipped build the legacy authoring SQL must not exist at all | `scripts/check_provider_connection_definition_authority.py` passes; `cargo tree --workspace --edges normal -e features` names no `test-support` edge; the guard's self-test rejects an ungated legacy author | holds |
| `state`, `revision` and the timestamps are not definition columns; `transition` keeps writing them | the guard's column list names the nine definition columns and excludes the other five; `transition` is not a definition author and the guard reports it if it becomes one | holds |
| The legacy authoring path must keep its meaning for the fixtures that need it | the legacy path is gated, not rewritten: `the_import_writes_one_declaration_per_unrecorded_row` still finds a legacy row as a candidate, and the guard's self-test accepts a correctly gated legacy author | holds |
| A guard is extended deliberately and never weakened; a widening of a recorded caller set or action set is stated in the diff that needs it | both extended guards keep every existing case and add one each; no caller set or action set was widened, and the diff states each extension | holds |
| A test never writes to the user's global configuration file | the provisioner's constructors that resolve that file are crate-private; the C005 tests live in the crate's own unit-test module, where the `#[cfg(test)]` seam gives them an isolated file; an integration test names an isolated file through `with_credential_store_and_config_path` | holds |
| No milestone adds an emission surface (ADR-0084 D3a); redaction is unchanged | the milestone adds no protocol event, log line, diagnostic, audit record or chat message; the declaration carries the stored account id, never a key | holds |
| Plans and documentation cite paths and symbols, never line numbers | the plan, this record and the documentation name paths and symbols throughout | holds |

## 6. Failure and recovery review

- **A rotation whose declaration the file would refuse changes nothing.** The
  declaration is resolved before the transaction opens, so the refusal
  leaves the row, the credential store and the file exactly as they were.
- **A rotation whose file write fails rolls the row back.** The file write
  happens inside the transaction after the row write, so a failure rolls the
  row back and removes the staged credential; the rotation reports
  `declaration_write`.
- **A rotation against a stale revision is refused.** The projection write is
  revision-guarded, so a row that moved under the rotation is not overwritten;
  the staged credential is removed and the rotation reports the stale
  revision.
- **A crash between the file write and the commit leaves the file describing
  the rotation.** The next reconcile projects that declaration onto the row,
  which is the intended convergence: the operator's intent is what survives.
- **A rotation of a row the file has never described adopts the row.** The
  ownership marker is written after the file write, so the row becomes the
  file's to project onto instead of remaining an import candidate.
- **A legacy fixture that stops compiling under the gate fails the build**
  rather than silently losing its row. That is the intended failure mode.
- **A guard that is wrong fails loudly.** It reports the offending function
  and the columns it names, and its self-test proves it rejects each injected
  defect, so a green guard is not a vacuous one.

## 7. Migration and compatibility review

- **No schema change**, so no migration and no `CONFIG_VERSION` bump.
- **No protocol change.** The request and response variants are unchanged, and
  the protocol crate is untouched.
- **The rows already in a user's catalog keep working.** Their definition
  columns keep their values; only the path that could have rewritten them
  outside the file is gone.
- **A file written by `/connect` or by the import keeps its shape.** The
  declarable fields are unchanged, and a rotation now writes a declaration of
  the same shape into the same file.
- **A build that enabled `codegg-core/test-support` by hand would compile the
  legacy authors back in.** That is the point of the feature being named and
  narrow: it is a test seam, not a supported configuration.
- **The rotation's refusal codes are new**, so a caller that matches on the
  rotation's error code sees three new variants. They are additions, not
  changes: the existing codes keep their meanings.

## 8. Security review

- **Authorization is unchanged.** The milestone adds no request variant, no
  authorized operation and no capability; the rotation runs on the path that
  already existed.
- **Secret handling is unchanged.** The rotation's credential is written to
  the credential store before the declaration is written, and the declaration
  carries the stored account id rather than the key. No credential value is
  logged, written to a file, or put in an error message; the new error
  variants carry a reason, not a value.
- **The file write goes through the configuration write authority**, so the
  path is the one the repository already validates, and the write is a delta
  against the parsed document rather than a rewrite.
- **The declaration is resolved before it is written**, so a declaration the
  schema refuses never reaches the file.
- **No new denial-of-service surface.** The rotation's extra work is one
  file write inside a transaction it already opens, and the reconcile pass's
  cost is unchanged.
- **Redaction is unchanged.** The milestone adds no emission surface.
- **The audit trail gains one event.** The rotation records the
  `config:materialized` marker, which is the event the import already
  records, and it is written after the file write so the audit trail never
  claims a declaration that does not exist.

## 9. Documentation and operations

- `architecture/provider.md` — the two-store split, the single-author
  invariant and the gate's compile-time meaning.
- `architecture/overview.md` — the re-measured counts and the dated
  reconciliation note.
- `docs/providers.md` and `docs/configuration.md` — the user-facing split.
- `.opencode/skills/provider-auth/SKILL.md` and
  `.opencode/skills/config/SKILL.md` — the rule lists, each naming the
  architecture document it defers to.
- `docs/writer-disposition.toml` — the rotation named in the
  `module.provider_connections` note.
- `scripts/check_provider_connection_definition_authority.py` — the new guard
  and its self-test, wired into `scripts/verify.sh::run_guards` and CI.
- `docs/comment-budget.toml`, `docs/skill-budget.toml` and
  `docs/test-portfolio.toml` — re-banked for the tree this milestone lands.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|---|
| low | A project-layer declaration still validates and merges but never materialises | C003's R8 remains open; the global layer is the only layer `/connect` writes | the roadmap decides whether the project layer gets its own materialisation; C005 scoped it out explicitly, so the decision is still owed |
| low | The guard's definition-column list is explicit, so a definition column added later would not be covered until the list names it | a new definition column could be written outside `apply_definition` without the guard reporting it | add the column to `DEFINITION_COLUMNS` in the guard in the same change that adds it to the table |
| low | The rotation's file write is not transactional: a crash between the write and the commit leaves the file describing a rotation the row never took | the next reconcile projects that declaration onto the row, so the operator's intent survives | none — the convergence is the intended behaviour and is stated in the plan's WP-F |

No finding is critical, high or medium.

## 11. Roadmap disposition

**Milestone closed.** The projection is the only writer of the definition
columns, the rotation writes the declaration it commits, the legacy authors
are absent from every shipped build, and a guard proves the property
statically. The roadmap's C005 row becomes **closed 2026-12-10**.

The dependency audit that the closure requires: C005 depended on C004 alone,
and C004 closed 2026-12-10, so the dependency is discharged. The roadmap's
five milestones are now closed, and the two findings this record leaves open
are low, are recorded in §10, and are the roadmap's to schedule.

## 12. Registry updates

- `plans/registry.md`, the subsystem row for Config-declared provider
  connections: C005 closed 2026-12-10.
- `plans/registry.md`, the C005 implementation-plan row: **closed 2026-12-10**,
  with a link to this record.
- `plans/subsystems/config-declared-connections-roadmap.md` §12: the C005 row
  becomes **closed 2026-12-10** with this record.
- `plans/subsystems/config-declared-connections-roadmap.md` header: the status
  line records C001–C005 closed.

## Source verification

Checked 2026-12-10 against `ProviderConnectionStore::{create, update,
materialize_declaration, adopt_config_materialized, adopt_config_materialized_in,
apply_definition, transition}` and `mod legacy_authors` in
`crates/codegg-core/src/provider_connections.rs`; `ProviderConnectionUpdate`
and its `From<&ProviderConnection>` conversion in the same file;
`rotate_transaction`, `declaration_for_rotation`, `declaration_for_spec`,
`declaration_for_row`, `connection_scope` and `write_global_declaration` in
`src/core/eggpool.rs`; `ConnectionDeclaration::resolve`,
`validation_errors` and `is_grammar_safe_name` in
`crates/codegg-config/src/schema.rs`; `SetupEndpointPolicy` in
`crates/codegg-providers/src/setup_catalog.rs`; `ProviderConnectionProvisioner::{new,
with_credential_store, with_credential_store_and_config_path, build}` in
`src/core/eggpool.rs`; `scripts/check_provider_connection_definition_authority.py`;
`scripts/check_provider_connections_m4_coverage.sh`;
`scripts/check_provider_connections_tombstone_compat.sh`; and the
`provider_connections` section of `architecture/storage-catalog.md`.
