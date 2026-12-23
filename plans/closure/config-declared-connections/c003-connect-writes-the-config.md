# C003 closure — `/connect` writes the declaration

Status: **closed** 2026-12-09. Plan:
`plans/implementation/config-declared-connections/003-connect-writes-the-config.md`.
Baseline `5b7990172`; part 1 `5b8c23896`; this commit closes the milestone.

## What shipped

- `config_write` gained explicit-path delta writing, so a caller that already
  resolved a layer can write without re-resolving it, with the same
  writable-layer and dotted-id refusals.
- `provider_connections` gained config-materialization tracking and stable-id
  reconciliation: re-applying the file is idempotent, a revision changes only on
  a material change, and a disabled declaration materializes as disabled.
- `src/core/eggpool.rs` writes the global declaration, reconciles it, and routes
  removal through the provisioner so the tombstone, purge and credential drop
  keep their single owner.
- `src/core/daemon.rs` maps declaration failures to redacted errors, so no
  credential crosses an emission surface.

## Decisions recorded

- **Global layer only.** The create request carries no workspace identity and the
  daemon's cwd is not one, so `/connect` writes `ConfigLayerKind::Global`; a
  project-layer declaration stays hand-authored (roadmap R8).
- **R4:** `ProviderConnectionCreate` remains the secret-bearing typed request and
  its handler writes the declaration; the store is the projection.
- **R2:** the declaration is written first, then the credential; a failed
  credential leaves a visible `CredentialMissing` connection naming the account.
- **Dotted ids** are refused with a typed error rather than split into path
  segments.

## Validation (local)

`cargo test -p codegg-config` 171 passed; focused TUI connect tests 26 passed;
reconciliation and stored-account round-trip tests passed; both connection
guards and their self-tests passed; writer-disposition, config-write-authority,
comment-budget and test-portfolio guards passed; `cargo fmt --check --all` clean;
`scripts/verify.sh quick` 146 passed, 0 failed.

`scripts/verify.sh full` has not been run.

## Known gaps

- The provider-facing user documentation (`docs/providers.md`) still describes
  `/connect` as the author of the row rather than the editor of the declaration.
  It is the next documentation change, not a C003 correctness gap.
- The reconciliation tests point each provisioner at a temporary config path, so
  no test writes a real global config. That is deliberate, and it means the
  real-path wiring is proven by the writer's tests rather than end to end.