---
name: session-storage
description: SQLite session persistence, storage layout, project catalog, and typed identity in codegg
version: 1.0.0
tags:
  - session
  - storage
  - catalog
  - identity
---

# Session and Storage Guide

Operational guide for changing persistence code. The full contracts live
in `architecture/session.md`, `architecture/storage.md`,
`architecture/project_catalog.md`,
`architecture/project_identity_storage.md`, and
`architecture/identity.md`; this skill covers the invariants that are
easy to violate.

Current schema, migration, table, and event totals are deliberately not copied
here. When a count matters, derive it from the owning source or the verified
census in `architecture/overview.md` rather than turning this operational guide
into a second source of truth.

## Ownership Map

| Layer | Location | Role |
|-------|----------|------|
| Session stores | `crates/codegg-core/src/session/store.rs`, `models.rs`, `message.rs`, `row.rs`, `status.rs`, `state.rs` | `SessionStore`, `TodoStore`, `MessageStore`, `PartStore`, `PermissionStore`, `UsageStore`, `EventStore`; `TuiSessionState` derived from events |
| Schema | `crates/codegg-core/src/session/schema.rs` | Sequential `migrate_vN` chain and schema declarations; each version runs in its own transaction via `migrate_and_record` |
| Storage | `crates/codegg-core/src/storage/mod.rs`, `paths.rs`, `preferences.rs` | Canonical `STORAGE_LAYOUT_VERSION`, pool init, WAL, `DaemonPaths`, `UserPreferences` |
| Events | `crates/codegg-core/src/session/events.rs` | Typed `SessionEvent` variants + `EventMeta`; the enum definition owns the current variant set |
| Catalog | `crates/codegg-core/src/project_catalog.rs`, `project_storage.rs` | Daemon-owned project list/get/register/archive/restore; path-independent identity |
| Identity | `crates/codegg-core/src/identity.rs` | Opaque string newtypes (UUIDv4), validated parsing, lexical contract |
| Run artifacts | `crates/codegg-core/src/run_store.rs`, `src/run_rerun.rs` | Persistent run index + artifact storage; rerun linkage |
| Workstream claims | `crates/codegg-core/src/workstream_claim.rs`, schema migration v79 | Group-scoped intent claims, CAS lifecycle, bounded dependencies and append-only provenance; never grants filesystem/Git/scheduler authority |
| Remote hosts | `crates/codegg-core/src/remote_host.rs`, `src/remote/credentials.rs` | Durable `remote_host` rows (v107): normalized endpoint identity, tombstones, `has_password`; encrypted SSH passwords live in `<data-dir>/remote/credentials.json`, never in SQLite |

## Hard Rules

1. **`STORAGE_LAYOUT_VERSION` tracks the highest migration.** When adding
   `migrate_vN`, bump the constant in the same change (guard:
   `scripts/check_project_catalog_invariants.py`).
2. **Storage tests use a pool helper, not a raw connection.** `shared_pool()`
   (process-wide, migrations once) or `isolated_pool()` (fresh in-memory DB
   per call) in `tests/common/pool.rs`; `codegg-core` integration tests
   carry local copies. Migrations run inside the helper; never add an extra
   `migrate()` call.
3. **Use only the canonical pool entry points.** `init_daemon_catalog`,
   `init_migrated_daemon_catalog` (production bootstrap authority),
   `init_legacy_project_store`, `init_migrated_legacy_project_store`,
   `init_pool_at`, and the migration-only `init_pool_at_for_migration`.
   Deprecated `init()` has no in-tree callers; new code MUST NOT use it.
   Note the deliberate split: `init_legacy_project_store` does **not** migrate,
   because `migrate_legacy_project_database` uses it to probe whether a file is
   a genuine legacy DB — migrating first would make the probe self-fulfilling.
   Consumers that need a migrated store must call
   `init_migrated_legacy_project_store`.
4. **Sessions resolve through workspace binding.** `CoreDaemon::
   bind_runtime_for_session` (`src/core/daemon_refresh.rs`) resolves
   `session_id` via `SessionStore` + `WorkspaceRegistry`; `TurnSubmit` and
   `AgentSelect` return `session_unbound` when binding fails. Never bypass
   with direct store access when a `CoreRequest` already exists.
5. **Exports are redacted and bounded.** `validate_import_size` +
   `redact_for_export` in `session/import.rs` are load-bearing.
6. **Working-file state is checksummed.** `compute_checksum` /
   `create_working_file` / `verify_file` in `session/checkpoint.rs` carry
   SHA-256 for `WorkingFile` entries on a `Checkpoint`. Note the boundary:
   `CheckpointStore::save`/`load` themselves do not verify checksums, and
   nothing in-tree calls `verify_file` yet.
7. **`renumber_dense` writes the whole live set, holding non-pending rows at
   their existing rank.** A `delivering` row keeps the **slot** it occupied —
   never pinned to the head, never swept to the tail. Pinning a released entry
   to an end *is* the defect this rule exists to prevent, so "tidy it up by
   pinning" is the wrong fix wearing a right-looking shape.
   - Why: a client may only name **operable** (`pending`) rows, so a
     `delivering` row is unplaced by definition. The daemon decides its slot by
     preserving rank, which is what makes `release_delivery` and
     `resolve_stranded_delivery(Retry)` order-neutral.
   - The **displacement step stays**: it is status-blind and session-wide on
     purpose. Terminal rows are not live but still hold ordinals under a
     session-wide `UNIQUE (session_id, ordinal)`, so they must still be pushed
     clear of the dense band. It looks redundant once the merge covers every
     live row; it is not.
   - `retry_failed` is the one return path the merge does **not** reach — it
     revives a row that was terminal during the reorder. Where such a row
     belongs is an open maintainer decision; do not pick one in passing.
   - Live ordinals are **not** globally dense: a row going terminal leaves a
     hole only the next reorder or delete closes, and `add` appends over
     `MAX(ordinal)` across all rows. Do not assert global density as an
     invariant.
8. **`mark_steer_delivered` is the only `delivered` transition with no claim, so
   it is guarded on `status = 'pending'` for the same reason `mark_delivered` is.**
   A row already `delivering` is running as its **own** turn; settling it as
   steered too would record one prompt delivered twice.
   - Its authority check is **settlement** authority, not steering authority.
     ADR-0037 excludes steering from the durable owner binding, so the handover
     is gated by the turn controller — but this write changes the queue, so
     `authorize_owned_queue` runs inside the transaction. Do not "simplify" it
     away, and do not route the handover through `ControllerScope::QueueMutation`.
   - Every non-winning case returns the **same typed vocabulary as `delete`**.
     One reason set across settlement paths, not one per method.
   - `mark_steer_delivered` writes no ordinal. A settlement that renumbered would
     silently reorder everything still waiting behind the steered entry.
9. **A nullable optional column is `NULL`, never a sentinel.** `run_at_ms`
   (v82, ADR-0039) means "no due time". A backfill of `0` would be
   indistinguishable from a real due time in the delivery predicate (`0 <= now`
   is true, so the row is immediately due) while rendering every pre-existing row
   as scheduled — a claim that is *correct in the query* and *wrong to the user*.
   The v82 column is nullable, which is what gives "no due time"
   representation; `crates/codegg-core/tests/core_queue_catalog/user_prompt_queue.inc` (`user_prompt_queue_v80_migration_creates_table_index_and_layout`)
   asserts that nullability directly. Note that the specifically-named
   upgrade test `v81_to_v82_adds_run_at_ms_as_null_not_a_sentinel`, cited by a
   comment in that file and by the M007 closure record, is **not present in
   the tree** — do not assume it ran.
   - The whole due-time validity rule is one function, `validate_run_at`, shared
     by `add` and `edit`. Refuses a due time at or beyond the entry's own expiry;
     accepts one in the past (the user has already passed it). Refusing rather
     than clamping is the point: clamping schedules an entry for its expiry,
     where it is due only once it has already expired.

10. **A session list's rule is derived, never stamped.** `listed_session()` in
    `session/store.rs` hides an `action`-origin session (v103) until it holds
    content: add new content behind that predicate, never a `listed` flag a
    writer must flip, and keep it before `LIMIT`. By-id reads and
    `list_all_sessions` stay unfiltered.

11. **Pins and archive causes are separate durable facts.** `session_pin`
    (v106, unique `idx_session_pin_order`) stores the ordered pin stack; archived
    or deleted sessions keep their row so relative order survives restore, and
    the daemon snapshot hides them (`daemon_repos.rs::repos_panel_snapshot`).
    `session.archive_cause` distinguishes `user` from `project_removal`:
    `ProjectCatalog::remove_project_for_panel` archives the project and its
    active bound sessions with `project_removal`, and
    `restore_project_for_panel` unarchives only those, leaving user-archived
    sessions archived and pins untouched. Panel removal deletes no file,
    workspace or worktree.

12. **Remote host rows hold no secret.** `remote_host` (v107) stores connection
    metadata and `has_password` only; `RemoteCredentialStore` encrypts passwords in
    `<data-dir>/remote/credentials.json` with the master key and removes one entry
    on delete. `endpoint_key` is `(user, lowercase host, port)`, so host case does
    not create a second identity. A delete writes `deleted_at` and preserves remote
    workspaces, projects and sessions; re-adding the same endpoint revives that
    host id (`RemoteHostStore`). Remote registration
    (`WorkspaceRegistry::get_or_register_remote`,
    `ProjectCatalog::register_remote_project`, `Locator::Ssh`) requires a matching
    SSH workspace target and an active host, deduplicates by
    `(RemoteHostRef, TargetRoot)`, and stores an empty local `canonical_root`.

## Static Guards

```bash
bash scripts/check-core-boundary.sh                # codegg-core stays UI/server/plugin/auth-free
python3 scripts/check_project_catalog_invariants.py # layout version + catalog invariants
```

## Testing

```bash
cargo test -p codegg-core session::
cargo test -p codegg-core storage::
cargo test --test core_daemon -- checked_restore_integration
```

The root package's integration tests are **families** — one cargo executable
per subject area, under `tests/<family>/`. `cargo test --test <member>` names
no target, selects zero tests, and still exits 0. `checked_restore_integration.inc`
is a member of the `core_daemon` family, so the correct form is
`cargo test --test core_daemon -- checked_restore_integration`.

New `#[tokio::test]`s default to `current_thread`; use
`flavor = "multi_thread", worker_threads = 2` only for real
concurrency/subprocesses.

## See Also

- `architecture/session.md`, `architecture/storage.md`, `architecture/project_catalog.md`
- `.opencode/skills/core/SKILL.md` — session lifecycle on the core facade
- `.opencode/skills/bus-projection/SKILL.md` — durable replay vs derived views

## Source verification

Verified 2026-12-19 for remote hosts against `crates/codegg-core/src/remote_host.rs::{RemoteHostStore,RemoteHostInput}`, `src/remote/credentials.rs::RemoteCredentialStore`, `crates/codegg-core/src/workspace.rs::get_or_register_remote`, and `crates/codegg-core/src/project_catalog.rs::register_remote_project`; 2026-12-19 session pins and archive causes against `crates/codegg-core/src/session/store.rs::{ARCHIVE_CAUSE_PROJECT_REMOVAL,normalize_archive_cause}`, `crates/codegg-core/src/project_catalog.rs::{remove_project_for_panel,restore_project_for_panel}`, `crates/codegg-core/src/session/schema.rs`, and `src/core/daemon_repos.rs::repos_panel_snapshot`; earlier 2026-12-11 `listed_session` in `session/store.rs`, `migrate_v103` in `session/schema.rs`, and the seam's `SessionCreate` — re-verify the symbols this skill names before relying on a line number.
