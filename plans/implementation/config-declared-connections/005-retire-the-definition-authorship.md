# Config-Declared Connections Milestone C005 — The definition columns lose their authorship

Status: ready for handoff — C004 closed 2026-12-10
Repository baseline: the C004 closure commit on `feat/auto-20261128-eff72923`
(C004 implementation tip `7df91c105`, plus the test-isolation repair
`71de25973`)

Source roadmap: `plans/subsystems/config-declared-connections-roadmap.md` §7, C005
Long-term requirements: `plans/000-long-term-specification.md` §13
Applicable ADRs: `plans/adrs/ADR-0084-config-declared-provider-connections.md` (D1, D2)
Primary class: **infrastructure**

## Amendment 2026-12-10 — a fourth author, and the rotation becomes a declaration

The plan counted three authors of the definition columns and named the two
legacy ones as having no production caller. The guard this milestone adds
found a fourth: `rotate_transaction` (`src/core/eggpool.rs`) updates
`endpoint`, `tls_policy`, `display_name`, `secret_ref`, `secret_provider_ref`
and `secret_account_ref` directly, and it is a live production path — the
TUI's rotate action sends `CoreRequest::ConnectionRotateBegin`.

**The rotation was not merely a second writer; it fought the contract.** The
configuration file is the authority for a connection's definition, and the
reconcile pass projects that declaration onto the row. A rotation that
changed only the row was therefore undone by the next reconcile — and, since
the rotation prunes the superseded credential once it commits, the file's
stale declaration resolved to a credential that no longer existed, so the
reconcile retracted the rotated credential and left the connection
`CredentialMissing`. The proof is `a_rotation_survives_the_next_reconcile`,
which fails at the C004 closure commit with the endpoint reverted to the
pre-rotation value.

**The resolution: the rotation writes the declaration, then projects the
row.** `rotate_transaction` now resolves the declaration it commits with the
same `ConnectionDeclaration::resolve` the file resolves, writes it through
the configuration write authority, and projects the row through
`apply_definition` — the one write of the definition columns. Three
consequences are part of the contract:

1. A declaration the file would refuse is a refusal, not a write. A rotation
   whose display name is not addressable reports `declaration_invalid` and
   leaves the row and the file untouched. The TUI's rotate action sends
   `CredentialOnly`, so it keeps the current name; the daemon-side endpoint
   rotation can name a new one, and that name must be addressable.
2. The ownership marker is written after the file write, inside the same
   transaction, for the reason the import writes it after: a marker without a
   declaration would let the reconcile pass purge the row it was meant to
   describe. A row the file has never described is adopted by the rotation
   that describes it.
3. The rotation is a writer of the global configuration file. The existing
   `module.provider_connections` disposition in
   `docs/writer-disposition.toml` covers the surface — the same file, the
   same write authority — and its note now names the rotation.

**The two-store split is stated once and derived.** `architecture/provider.md`
carries the contract, `docs/providers.md` and `docs/configuration.md` carry
the user-facing consequence, and the two skills carry the rule lists. The
rotation's refusal and the single write are this milestone's acceptance
criteria, not a follow-up.

## 1. Objective

Make the projection the only writer of the definition columns. Three functions in
`crates/codegg-core/src/provider_connections.rs` can author them today —
`materialize_declaration`, `create` and `update` — and two of the three have no
production caller at all; a fourth author, `rotate_transaction`, lives outside
the core crate and is a live production path, which the amendment below states.
This milestone retires the two legacy authors, consolidates the projection into
the single write `apply_definition`, routes the rotation through that write and
through the configuration file, proves with a static guard that no production
path inserts or updates a definition column outside it, revises the two
connection guards and the storage catalog deliberately, and documents the
two-store split.

## 2. Why this milestone is ready

C004 closed on 2026-12-10. The materializer (`materialize_declaration`) exists and
is exercised by the reconcile pass, by `/connect` and by the one-time import; the
import has adopted the legacy rows that were the last production reason for a
second authoring path; and ADR-0084 D1 already makes the file the authority for
the definition. Every interface this milestone builds on is in production code.

## 3. Current implementation evidence

- **Three writers of the definition columns.** `materialize_declaration`
  (`crates/codegg-core/src/provider_connections.rs`) inserts the row when it is
  absent and updates it when it is present, rewriting every definition column
  from the declaration. `create` inserts a row with state `active` and revision
  1, and `update` rewrites every definition column and increments the revision.
- **A fourth author, outside the core crate.** `rotate_transaction`
  (`src/core/eggpool.rs`) updates six of the definition columns directly. It
  is a production path with a live caller, and it is the reason this
  milestone is not only a gate. The amendment above states the finding and
  the resolution.
- **The legacy authors have no production caller.** `create` is called only
  from the core crate's own test modules
  (`crates/codegg-core/src/session/qualified_model.rs`,
  `crates/codegg-core/src/session/legacy_resolution.rs`,
  `crates/codegg-core/src/provider_connections.rs`), from the root crate's test
  helpers (`src/core/daemon.rs`, `src/core/daemon_turns.rs`) and from the
  integration corpus (`tests/session_family/selection.inc`). `update` is called
  from `crates/codegg-core/src/session/legacy_resolution.rs`,
  `crates/codegg-core/src/provider_connections.rs` and
  `tests/session_family/selection.inc`. Every one of those sites is inside a
  `#[cfg(test)]` module or an integration test.
- **The definition columns are nine of the fourteen.** `provider_kind`,
  `display_name`, `endpoint`, `tls_policy`, `scope_kind`, `scope_ref`,
  `secret_ref`, `secret_provider_ref` and `secret_account_ref` are the columns a
  declaration projects onto. The other five are `id`, which is the declaration's
  map key, `state` and `revision`, which are the projection's own state and are
  written by `transition`, and `time_created` and `time_updated`.
- **`transition` is not a definition author.** It writes `state`, `revision` and
  `time_updated` only. It must keep that job: the roadmap's §3 non-goal keeps
  the tables as a projection *and* as state.
- **The shipped build must not be able to author a definition at all.** The
  repository already has the seam for that: `codegg-providers`'s
  `capture-test-support` feature is enabled only from the root package's
  `[dev-dependencies]`, so under resolver 2 it is absent from `cargo build` and
  from the shipped binary. `codegg-core` has no `[features]` section today.
- **The two connection guards.** `scripts/check_provider_connections_m4_coverage.sh`
  owns the daemon's connection surface: the `ConnectionManager` lifecycle
  methods in `src/core/provider_connections.rs`, the daemon handlers in
  `src/core/daemon_providers.rs`, the `Providers` routing in
  `src/core/daemon_family.rs` and the protocol variants in
  `crates/codegg-protocol/src/core.rs`. It does not yet name the import's
  request variant, which C004 added.
  `scripts/check_provider_connections_tombstone_compat.sh` owns the additive
  lifecycle surface: `migrate_v31`, the four lifecycle tables,
  `purge_eligibility`, `restore` and `ProviderConnectionState::Tombstoned`. It
  does not yet name the two journal actions C004 made the deletion journal.
- **The storage catalog is generated.** `architecture/storage-catalog.md`
  carries `AUTO-GENERATED ... DO NOT EDIT` and is produced by
  `crates/codegg-core/src/session/schema/storage_catalog.rs` from the real
  migration chain. `docs/storage-table-owners.toml` is the one hand-maintained
  input, and it already names `crates/codegg-core/src/provider_connections.rs`
  as the owner of `provider_connections` and of the three sibling tables.
- **The declarable set is already the roadmap's.** §5 of the roadmap names
  `provider_kind`, `display_name`, `endpoint`, `tls_policy`, `scope`, `auth` and
  `enabled` as the declarable fields, plus the map key. The nine columns above
  are their projection.

## 4. Invariants that must not regress

- The configuration file is the authority for the definition; the row is its
  projection, and no surface may treat the projected copy as an independent
  authority.
- No production path may insert or update a definition column. This is stronger
  than a convention: in a shipped build the legacy authoring SQL must not
  exist at all.
- `state`, `revision` and the timestamps are not definition columns. The
  projection owns its own state, and `transition` keeps writing it.
- The legacy authoring path must keep its *meaning* for the fixtures that need
  it. A row with no `config:materialized` audit event is precisely what the
  import looks for, so a fixture rewritten through the materializer would
  change what the import's tests are testing.
- A guard is extended deliberately and never weakened; a widening of a recorded
  caller set or action set is stated in the diff that needs it.
- A test never writes to the user's global configuration file. The provisioner's
  constructors that resolve that file are crate-private, so a test names an
  isolated file through `with_credential_store_and_config_path`; the compiler
  enforces the rule.
- No milestone adds an emission surface (ADR-0084 D3a). Redaction is unchanged.
- Plans and documentation cite paths and symbols, never line numbers.

## 5. Scope

In scope: the two legacy definition authors; the test-only seam that keeps the
fixtures honest; the rotation, which is retired by being routed through the
projection and the configuration file rather than by being gated; the
definition-authority guard and its self-test; the deliberate revision of the two
connection guards; the storage catalog's deliberate revision; the proof that a
connect's catalog-derived endpoint reaches the configuration file; and the
documentation of the two-store split.

Out of scope: dropping the definition columns — the roadmap's §3 non-goal keeps
the connection tables as a projection and as state, so the columns stay and only
their authorship retires; a migration of the rows that already exist; the
`providers` surface's own credential-resolution order; C001's writer and C002's
layer, both closed; and anything C004 left open that is not about authorship.

## 6. Required production changes

- `crates/codegg-core/src/provider_connections.rs` — `apply_definition`, the
  single write of the definition columns: the only INSERT and the only UPDATE
  that names one, so the guard has one write site to name and `materialize_declaration`
  has no SQL of its own.
- `crates/codegg-core/src/provider_connections.rs` — move `create` and `update`
  behind a test-only gate, in the same file, so the table's owner does not move.
- `src/core/eggpool.rs` — the rotation writes the declaration it commits and
  projects the row through `apply_definition`, so the file stays the authority
  for a rotated connection.
- `crates/codegg-core/src/provider_connections.rs` —
  `adopt_config_materialized_in`, so the rotation can record the ownership
  marker inside its own transaction.
- `crates/codegg-core/Cargo.toml` — a `test-support` feature.
- `Cargo.toml` — the root package's `[dev-dependencies]` enables
  `codegg-core/test-support`, and nothing else does.
- `scripts/check_provider_connection_definition_authority.py` — new, with a
  `--self-test`, wired into `run_guards()` and CI.
- `scripts/check_provider_connections_m4_coverage.sh` — extended with the
  import's request variant, its daemon handler and its route.
- `scripts/check_provider_connections_tombstone_compat.sh` — extended with the
  journal's two audit actions.
- `docs/storage-table-owners.toml` and `architecture/storage-catalog.md` —
  revised deliberately, which §7's WP-D states either way.
- `architecture/provider.md`, `docs/providers.md`, `docs/configuration.md` —
  the two-store split.

## 7. Ordered work packages

### WP-A — retire the two legacy authors

`create` and `update` leave the production API. They move into a module in
`crates/codegg-core/src/provider_connections.rs` gated by
`#[cfg(any(test, feature = "test-support"))]`, and `codegg-core` gains a
`test-support` feature that only the root package's `[dev-dependencies]` turns
on.

**The gate, not a rewrite.** The fixtures must keep the legacy semantics. A
legacy row is exactly a row with no `config:materialized` audit event, and that
absence is what makes the row an import candidate; a row written through
`materialize_declaration` carries the marker and would no longer be a candidate.
Rewriting the fixtures through the materializer would therefore change the
subject of the import's tests, not merely their arrangement. The legacy path
survives as a *test-only* capability, visibly named as one.

**The compile-time property.** Under resolver 2 a dev-dependency feature is
absent from `cargo build` and from the shipped binary, so the legacy SQL is not
merely unreferenced in production — it is not compiled into the product at all.
That is the strongest form of the invariant this milestone exists to establish,
and it is why the seam is a feature and not a runtime check.

**The file does not move.** The table's owner stays
`crates/codegg-core/src/provider_connections.rs`, so
`docs/storage-table-owners.toml` keeps its entry and the generated catalog's
owner column keeps its value. A new module *file* would move the owner and
would owe a storage-catalog regeneration, for no gain.

### WP-B — the definition-authority guard

A new guard, `scripts/check_provider_connection_definition_authority.py`, with a
`--self-test`, wired into `run_guards()` and CI.

**The rule.** No production function may contain SQL that inserts into
`provider_connections` or updates it and names a definition column, except
`apply_definition` in
`crates/codegg-core/src/provider_connections.rs`. A function that does so is
reported by path, function name and the definition columns it names, so the
failure names what moved.

**How it reads Rust.** The guard uses `scripts/rust_test_scan.py` for structure:
`iter_source_files`, `production_view` and `find_functions`. It does not scan
Rust with a regex, and it does not re-implement brace matching.

**The test-only seam is recognised, not ignored.** The scanner's
`production_view` removes a module governed by a test-only gate, and its
`is_gate` parameter exists for exactly this: a guard that deliberately treats a
wider set of gates as test-only. The guard passes a predicate that treats
`#[cfg(any(test, feature = "test-support"))]` as test-only. A legacy author
that is *not* behind that gate is therefore reported, which is the property
that matters: the gate is the thing under test.

**The literal problem.** The SQL lives in a string literal, and the scanner's
`mask()` blanks literals. The guard therefore matches on
`scan_source(...).code()`, which keeps literals and removes only comments, so a
doc comment that mentions the table cannot satisfy or trip the rule.

**The self-test** proves the rule rejects a defect it would otherwise miss:
a second insert outside the projection write, an update naming a definition
column outside it, a legacy author that lost its gate, and a tree whose
projection write is gone. It also proves the rule accepts a clean tree and a
correctly gated legacy author, so the guard is not vacuously green.

### WP-C — the two connection guards, revised deliberately

Both guards are extended, each with the reason stated and each keeping its
existing self-test cases.

- `scripts/check_provider_connections_m4_coverage.sh` gains the import's
  request variant, its daemon handler and its `Providers` route. C004 added
  `CoreRequest::ProviderConnectionImport` and the guard was not widened; the
  guard owns the daemon's connection surface, so the import belongs there and
  the omission is this milestone's to repair.
- `scripts/check_provider_connections_tombstone_compat.sh` gains the journal's
  two audit actions, `replace:superseded` and `transition:tombstoned`. C004
  made the audit trail the deletion journal, and the guard that owns tombstone
  compatibility is the right home for the claim that the journal is
  reconstructible.

Neither extension weakens an existing rule, and neither changes an existing
self-test case's expectation.

### WP-D — the storage catalog, revised deliberately

The catalog is generated and must not be hand-edited. This milestone adds no
table and no column, so the deliberate revision is:

- `docs/storage-table-owners.toml` is checked, and either left unchanged because
  the owner did not move, or amended with the reason. The record states which.
- `architecture/storage-catalog.md` is regenerated with
  `CODEGG_UPDATE_STORAGE_CATALOG=1 cargo test -p codegg-core storage_catalog`
  and confirmed byte-identical, which is the evidence that the milestone added
  no storage.
- The two-store split is *not* written into the generated file, because the
  generator would overwrite it. It goes into `architecture/provider.md`,
  `docs/providers.md` and `docs/configuration.md`.

### WP-E — document the two-store split

The split, stated once and derived in the three surfaces that speak to it:

- `architecture/provider.md` — the contract: the configuration file owns the
  definition; the database owns what is not configuration (health, discovered
  catalogs, in-flight references, the audit trail and the deletion journal);
  the row family is a projection, and the projection is written only by the
  materializer.
- `docs/providers.md` — the user-facing consequence: what a user can change in
  the file, what the daemon keeps, and what a hand edit to the file does.
- `docs/configuration.md` — the file side: the declarable fields, the
  defaults, and that `endpoint` is required.
- `.opencode/skills/provider-auth/SKILL.md` and
  `.opencode/skills/config/SKILL.md` — the rule lists, each naming the
  architecture document it defers to.

Each document that states a fact carries a dated `## Source verification` note
naming what was checked; a document not re-checked is not re-stamped.

### WP-F — the rotation becomes a declaration

The fourth author, `rotate_transaction` (`src/core/eggpool.rs`), is retired the
way the legacy authors are — by ceasing to author a definition column — but by
being routed rather than gated, because it is a live production path and cannot
disappear.

**The rotation writes the declaration, then projects the row.** It resolves the
declaration it commits with the same `ConnectionDeclaration::resolve` the
configuration file resolves, writes it through the configuration write
authority, and projects the row through `apply_definition`. The row write and
the file write happen inside one transaction, the file write after the row
write and before the commit, so a file write that fails rolls the row back,
and a commit that fails leaves the file describing what the operator asked for
— which the next reconcile projects onto the row.

**The ownership marker is written last.** `adopt_config_materialized_in` runs
after the file write, for the reason the import writes its marker after: a
marker without a declaration would let the reconcile pass purge the row it was
meant to describe. A row the file has never described is adopted by the
rotation that describes it.

**A declaration the file would refuse is a refusal.** The declaration is
resolved before the transaction opens, so a display name that is not
addressable reports `declaration_invalid` and leaves both the row and the file
untouched. `RotationError` gains `DeclarationInvalid`, `DeclarationConflict`
and `DeclarationWrite` for the three ways the write can be refused, each with
its own code in `rotation_error_code`.

**The rotation is a writer of the global configuration file.** The existing
`module.provider_connections` disposition in `docs/writer-disposition.toml`
covers the surface — the same file, the same write authority — and its note now
names the rotation.

### WP-G — the catalog-derived endpoint reaches the configuration file

`/connect` derives a connection's endpoint from the provider catalog's
endpoint policy: `SetupEndpointPolicy::Fixed` refuses a user-supplied endpoint
outright, and `SetupEndpointPolicy::OptionalOverride` falls back to the
catalog's `default_base_url` when the operator supplies none. The declaration
the connect path writes carries that endpoint into the global configuration
file, and the file's schema requires `endpoint` — so the connection's address
lives in the file, where the operator can read and edit it, and no connection
exists whose address is known only to the row.

**This milestone proves it.** The behaviour is implemented and the file write
is on the connect path, but no test asserted the endpoint's journey: not that
the endpoint is the catalog's, not that it reaches the file, and not that the
file refuses a declaration without one. The tests state each leg separately,
so a failure names which leg broke.

## 8. Failure, cancellation, restart, contention

- A fixture that stops compiling under the new gate fails the build rather than
  silently losing its row. That is the intended failure mode: a test that
  cannot build a legacy row says so at compile time.
- The guard runs on read-only trees, so it cannot be satisfied by a concurrent
  write to the source it is checking. It reports the offending function rather
  than the first line it noticed.
- A production caller that needs to author a definition column now has one
  route: the declaration. The guard's message says so.
- Nothing in this milestone is on a daemon write path, so there is no
  cancellation, restart or contention surface of its own.

## 9. Compatibility and migration

- **No schema change**, so no migration and no `CONFIG_VERSION` bump.
- **No protocol change.** The request and response variants C004 added are
  unchanged.
- **The rows already in a user's catalog keep working.** Their definition
  columns keep their values; only the path that could have rewritten them
  outside the file is gone.
- **A file written by `/connect` or by the import keeps its shape.** The
  declarable fields are unchanged.
- **A build that enabled `codegg-core/test-support` by hand would compile the
  legacy authors back in.** That is the point of the feature being named and
  narrow: it is a test seam, not a supported configuration.

## 10. Required tests

Each baseline-fails test must be shown failing against the C004 closure commit
first.

1. A production function outside the projection write that inserts a
   definition column is refused by the guard (fails at baseline: the guard does
   not exist).
2. A production function outside the projection write that updates a definition
   column is refused by the guard.
3. A legacy author that lost its `#[cfg(any(test, feature = "test-support"))]`
   gate is refused by the guard.
4. A tree whose projection write is gone is refused by the guard.
5. A correctly gated legacy author is accepted by the guard, and a clean tree
   is accepted.
6. `codegg-core` builds without the `test-support` feature, and the root
   package's test build has it (fails at baseline: the feature does not exist).
7. The import's candidate set is unchanged: a row written by the legacy author
   is still a candidate, and a row written by the materializer is not
   (fails at baseline: the legacy author does not exist).
8. A reconcile pass still projects the file onto the row family (the C004
   behaviour is not disturbed by the retirement).
9. A rotation survives the next reconcile: the endpoint it committed is the
   endpoint the reconcile leaves behind, and the credential it wrote is not
   retracted (fails at baseline: the reconcile reverts the rotation).
10. A rotation whose display name is not addressable is refused with
    `declaration_invalid`, and neither the row nor the file changes.
11. A connect writes the catalog-derived endpoint into the configuration file,
    and the file refuses a declaration that carries no endpoint (fails at
    baseline: no test states the journey).

Storage tests use `isolated_pool()`. New `#[tokio::test]` cases default to
`current_thread`.

## 11. Required verification commands

```
cargo test -p codegg-core
cargo test -p codegg --lib
cargo test -p codegg --test provider_declaration_parity
python3 scripts/check_provider_connection_definition_authority.py --self-test
bash scripts/check_provider_connections_m4_coverage.sh --self-test
bash scripts/check_provider_connections_tombstone_compat.sh --self-test
python3 scripts/check_first_party_skills.py --bank
python3 scripts/check_comment_budget.py --bank
CODEGG_UPDATE_STORAGE_CATALOG=1 cargo test -p codegg-core storage_catalog
scripts/verify.sh quick
scripts/verify.sh full
```

If a test function is retired or merged, `python3 scripts/check_test_portfolio.py
--bank --reason <why>` is the only writer of the portfolio record.

## 12. Documentation updates

- `architecture/provider.md` — the two-store split, the single-author
  invariant, and the gate's compile-time meaning.
- `architecture/storage-catalog.md` — regenerated, not edited.
- `docs/providers.md` — the user-facing split.
- `docs/configuration.md` — the file side.
- `.opencode/skills/provider-auth/SKILL.md` and
  `.opencode/skills/config/SKILL.md` — the rule lists.
- `docs/storage-table-owners.toml` — only if the owner moves.

## 13. Acceptance criteria

- A guard proves that no production path inserts or updates a definition column
  outside `apply_definition`, and its self-test proves it rejects each injected
  defect.
- A shipped build contains no definition-column authoring SQL outside
  `apply_definition`, because the legacy authors are compiled out.
- The rotation writes its declaration to the configuration file and projects the
  row through `apply_definition`, so a committed rotation survives the next
  reconcile, and a declaration the file would refuse is a refusal that leaves
  the row and the file untouched.
- The two existing connection guards keep every self-test case they had, and
  each gains the extension this milestone states, with a self-test case for it.
- The storage catalog regenerates byte-identical, and the two-store split is
  documented in the surfaces that speak to it.
- The import still finds a legacy row and still refuses a materialised one.
- A connect's catalog-derived endpoint reaches the configuration file, and the
  file's schema refuses a declaration without an endpoint.
- `scripts/verify.sh quick` exits 0, and `scripts/verify.sh full` has been run.

## 14. Stop conditions

- Stop if retiring the legacy authors would make a fixture's meaning change
  rather than its arrangement. The import's candidate set is defined by the
  absence of the ownership marker, and a fixture that stopped testing that is
  worse than a legacy method.
- Stop if the gate cannot be made a compile-time property — if the legacy
  authors would still be compiled into a shipped build, the milestone's
  invariant is a convention, and a convention is what this milestone exists
  to replace.
- Stop if the guard would have to scan Rust with a regex instead of through
  `scripts/rust_test_scan.py`.
- Stop if a guard must be weakened, a disposition manifest grown, or a test
  deleted to make the change pass.
- Stop if the storage catalog would have to be hand-edited to record the split.

## 15. Closure evidence required

- The commands of §11 with their counts and exit codes.
- The baseline-fails proof for each of the eleven tests, against the C004 closure
  commit.
- The `--self-test` output for the new guard and for both extended guards.
- A build transcript showing the legacy authors absent from the shipped build:
  `cargo build -p codegg --locked` succeeds with the feature off.
- The regenerated storage catalog and the statement of whether it changed.
- The final `docs/comment-budget.toml`, `docs/skill-budget.toml` and
  `docs/test-portfolio.toml` re-banks if comments, rules or test functions were
  added.
- The rotation's two proofs: the reconcile no longer reverts a committed
  rotation, and a display name the file would not carry is refused.

## 16. Handoff notes

WP-A and WP-B are one change in effect: the gate is what the guard proves, so a
guard that accepts an ungated legacy author would be a guard that accepts the
defect it exists to catch. Land them together.

WP-F is not optional once WP-B lands: the guard names one write site, and the
rotation was a second one. A guard that names a write site the rotation
bypasses is worse than no guard, because it looks green.

WP-C and WP-D are the deliberate-revision half. They are small, and their value
is that they are stated: a milestone that claims to revise the guards and the
catalog and does not is a milestone whose claim is unverifiable.

Do not add a second definition write. The projection write is `apply_definition`
and the guard says so by name.

## Source verification

Checked 2026-12-10 against `ProviderConnectionStore::{create, update,
materialize_declaration, adopt_config_materialized, adopt_config_materialized_in,
apply_definition, transition}` in
`crates/codegg-core/src/provider_connections.rs`; `ProviderConnectionUpdate`
and its `From<&ProviderConnection>` conversion in the same file; `rotate_transaction`,
`declaration_for_rotation`, `declaration_for_spec`, `write_global_declaration` and
`RotationError` in `src/core/eggpool.rs`; `ConnectionDeclaration::resolve` and
`SetupEndpointPolicy` in `crates/codegg-config/src/schema.rs` and
`crates/codegg-providers/src/setup_catalog.rs`; the
`#[cfg(test)]` module boundaries in
`crates/codegg-core/src/session/qualified_model.rs`,
`crates/codegg-core/src/session/legacy_resolution.rs`,
`crates/codegg-core/src/provider_connections.rs`, `src/core/daemon.rs` and
`src/core/daemon_turns.rs`; `tests/session_family/selection.inc`;
`crates/codegg-core/Cargo.toml`; the root `Cargo.toml`'s `[dependencies]`,
`[dev-dependencies]` and `[features]` sections, and the
`codegg-providers` `capture-test-support` precedent;
`scripts/check_provider_connections_m4_coverage.sh`,
`scripts/check_provider_connections_tombstone_compat.sh`,
`scripts/check_config_write_authority.py` and `scripts/rust_test_scan.py`;
`docs/storage-table-owners.toml`; and the `provider_connections` section of
`architecture/storage-catalog.md`.
