# Project Catalog

The daemon-owned project catalog service sits above `ProjectStorage`
and provides list, get, register, archive, restore, and confirmed destroy operations for
logical projects. Catalog identity is stable and path-independent.
Catalog listing does not trigger expensive services.

## Purpose

Provide a durable catalog of logical projects and repositories with
archive/restore, lifecycle/health/locator placeholders, explicit
local registration, conservative legacy association, restart
hydration, and bounded project discovery. The catalog is read/list/manage
from internal/diagnostic surfaces only.

## Where It Lives

| Path | Role |
|------|------|
| `crates/codegg-core/src/project_catalog.rs` | Catalog service (list/get/register/archive/restore/delete, locators, health, hydration, legacy association) |
| `crates/codegg-core/src/project_storage.rs` | `ProjectStorage` layer above which the catalog sits |
| `crates/codegg-core/src/project_discovery.rs` | Bounded metadata-only scanner (deterministic, read-only) |
| `crates/codegg-core/src/project_discovery_service.rs` | Daemon coordinator for discovery (persistence, reconciliation) |

## How It Works

### Catalog Service

`ProjectCatalog` wraps a `SqlitePool` and provides:

- `list_projects(include_archived)` — list all or active-only.
- `get_project(project_id)` — single project by ID.
- `get_project_with_health(project_id)` — project + health record.
- `register_local_project(input, workspace_id, source)` — explicit
  local registration. Creates a new `ProjectId` and binds the
  workspace, or returns an existing project if the workspace is
  already bound. Repository lineage is metadata: a new workspace root
  receives its own project even when another project shares that lineage.
  Existing multi-workspace projects remain readable until a rebind selects
  one root.
- `register_remote_project(input, workspace_id, host, root, source)` —
  register or look up the logical project bound to one host-canonicalized
  remote workspace (R003). The workspace row must already exist with a
  matching SSH target (same host id and root) and the host must be active.
  It binds or reuses the project and records an `Ssh` locator in one
  immediate transaction, with no local Git lineage probe.
- `archive_project(project_id, source)` — logical archive (sets
  `lifecycle = 'archived'`, writes `archived_at`). Retries up to 3
  times on SQLite `database is locked`.
- `restore_project(project_id, source)` — clears archive fields.
- `delete_project(project_id, expected_session_count)` — in one SQLite
  transaction, permanently removes an archived project, its canonically
  bound sessions and restrictive bindings, plus stale project memberships.
  The captured count must still match; mismatch and active-project requests
  fail without mutation. Workspace registrations remain available for a
  later project registration. The result returns deleted session ids so the
  daemon cancels live runtimes only after commit.
- `remove_project_for_panel(project_id, source)` — repos-panel repository
  removal (ADR-0103 D3). In one transaction it archives the project and every
  active session bound to it with `archive_cause = project_removal`; no
  session row, workspace, worktree or file is deleted. Idempotent, returning
  the archived session ids.
- `restore_project_for_panel(project_id, source)` — re-registration restore:
  reactivates the project and unarchives only sessions whose archive cause is
  `project_removal`. User-archived sessions remain archived and pins are
  untouched. Idempotent.
- `update_project(project_id, display_name, workspace_id, expected_updated_at, source)` —
  transactionally renames and consolidates the project's workspace and
  session bindings onto one previously registered workspace. It refuses
  an optimistic revision conflict and any workspace bound to another
  project, and returns the rebound session ids for runtime invalidation.
- `list_workspaces_for_project(project_id)` — bound workspaces.
- `list_sessions_for_project(project_id)` — session count.
- `list_locators(project_id)` — all locators for a project.
- `attach_locator(project_id, locator, source)` — add a locator.
- `detach_locator(locator_id)` — remove a locator.
- `set_health(project_id, status, source)` — upsert health.
- `get_health(project_id)` — read health record.
- `mark_opened(project_id)` — update `time_last_opened`.
- `count_by_lifecycle()` — active/archived/total counts.
- `restart_hydration()` — aggregate counts at startup.

### Locator Kinds

Locators are inert data — they never trigger filesystem probing or
remote execution.

| Kind | Fields | Summary format |
|------|--------|----------------|
| `Local` | `workspace_id`, `canonical_root` | `local:/path/to/root` |
| `Ssh` | `host`, `port`, `user`, `path`, `label` | `ssh:user@host:port (label)` |
| `LinkedNode` | `node_id`, `alias`, `path_hint` | `node:id (alias) [hint]` |

`attach_locator` validates workspace binding only for `Local`
variants. `Ssh` and `LinkedNode` locators remain inert catalog metadata;
they are separate from the execution target on `WorkspaceRecord`.

A remote root is never exposed as a local path: `TargetRoot` is bounded,
validated text, and remote locator/target types provide no `Path` or
`PathBuf` accessor or conversion. The successor checks in
`scripts/check_project_catalog_invariants.py` cover both `Locator` and
`TargetRoot`, including a self-test that injects path accessors and
conversions. R003's `register_remote_project` creates `Ssh` locators for
target-qualified remote workspaces; the locator itself stays inert.

`Locator::validate()` enforces:
- Non-empty, bounded fields (max `MAX_LOCATOR_FIELD_LENGTH = 512`).
- No control characters.
- SSH port must be non-zero.
- SSH path must be absolute and at most `MAX_LOCATOR_PATH_LENGTH`
  (`crate::workspace::MAX_TARGET_ROOT_LENGTH`).
- An embedded-credential URL is refused before path validation.

### Health Placeholder Model

`HealthStatus` is operator-set, not probed. The catalog never calls
filesystem, Git, LSP, or provider APIs to compute health. Health
rows are upserted by callers who already know the status.

Variants: `Unknown`, `Available`, `Unavailable`, `Unsupported`,
`Stale`, `Error`.

### Archive/Restore Semantics

Archive is logical and non-destructive. `archive_project` sets
`lifecycle` to `Archived` and writes `archived_at`. `restore_project`
clears those fields. The catalog never deletes workspaces,
repositories, sessions, locators, health rows, or files on disk.

Panel removal and restore are the cause-aware path. A session archived by
`remove_project_for_panel` carries `archive_cause = project_removal`
(`crates/codegg-core/src/session/store.rs::ARCHIVE_CAUSE_PROJECT_REMOVAL`);
sessions archived individually keep `user`. Only `project_removal` sessions
are unarchived by `restore_project_for_panel` — re-adding a repository restores
exactly what its removal hid, not sessions the user archived. Legacy rows
default to `user` and are never treated as project-removal.

Archive retries up to 3 times on `database is locked` errors
(retrying after 10 ms). The project may already be archived on
entry; the method is idempotent.

Permanent destroy is separate from archive and accepts archived projects
only. The caller presents the session count shown by the confirmation
screen; the catalog rechecks it in the same transaction as the cascade.
Deleting sessions cascades their events/messages and other session-owned
records through the existing foreign keys. Any database failure rolls the
whole transaction back. Duplicate deletes return not-found. Workspace rows
are retained, while project/workspace and project/session bindings and
unreferenced membership grants are removed.

### Restart Hydration

`restart_hydration()` reads only aggregate counts from catalog tables.
No filesystem probing, Git scanning, LSP initialization, or provider
API calls. Returns `HydrationReport` with `active_project_count`,
`total_project_count`, `locator_count`, `health_count`.

### Conservative Legacy Association

`conservative_legacy_association()` uses `repository_lineage` to
attach repository metadata to a new directory-owned project. Ambiguous
cases record diagnostics in `identity_diagnostic` without merging.
The operation is idempotent: the `legacy_catalog_association_marker`
table records which sources have already been processed.

### Bounded Discovery (M2)

`project_discovery` is the core-only discovery boundary. It accepts
only explicitly configured local roots and produces bounded metadata
candidates. It does not activate workspace services, run LSP/index/
build/provider work, or write inside candidate repositories.

The scanner is deterministic, never follows symlinks (a symlinked root is
refused and a symlinked entry is ignored with a diagnostic), skips heavy
directories, and stops at finite depth, entry, candidate, elapsed-time,
diagnostic, and Git-probe limits.

`ScanLimits::default()`: depth 4, 10,000 visited entries, 1,000 candidates,
5 seconds, 256 KiB retained report bytes, 128 retained diagnostics, stat
concurrency 4, Git-probe concurrency 2. The current scanner performs the
work serially, which is stricter than the two concurrency bounds (they are
persisted for a future parallel backend). `ScanLimits::validate()` refuses
`max_entries == 0`, `max_output_bytes == 0`, `max_diagnostics == 0`, and a
`stat_concurrency` of 0 or above 256.

Reconciliation uses exact/canonical workspace evidence first, then
unique local Git lineage key. Remote-only, fork-like, ambiguous, and
plain-directory move evidence remains unresolved.

### Discovery Coordinator (M2)

`DiscoveryCoordinator` is the daemon-owned coordinator. It:

- Persists scan metadata in `discovery_root`, `discovery_scan`, and
  `discovery_observation` tables.
- Deduplicates concurrent scans of the same root (followers await
  the leader's result).
- Runs scans via `tokio::task::spawn_blocking` with cancellation.
- Reconciles candidates against `KnownProject` records via
  `reconcile_candidate()`.
- Prunes old scan generations (retention = 20).

`DiscoveryRootRecord` converts from `DiscoveryRootConfig` in the
config schema. `roots_from_config()` validates all roots before the
coordinator starts.

### Lazy Activation and Health (M3)

Project activation is explicit and scoped by `(ProjectId, WorkspaceId)`
plus a bounded owner identifier. `CoreDaemon::activate_project_workspace`
(root crate, `src/core/daemon_refresh.rs`) resolves the typed catalog
binding, then acquires an owner-scoped `ProjectActivationLease`
(`src/core/project_activation.rs`). The lease has a finite lifetime and
releases the underlying `WorkspaceServicesLease` on drop, explicit release,
or bounded expiry eviction.

Activation never creates a second service authority. Workspace bundle
construction and same-workspace single-flight remain owned by
`WorkspaceServiceRegistry`.

`CoreDaemon::project_health` is a read-only, bounded aggregate of
catalog, workspace, runtime-asset, and service state. Health output
contains only typed IDs, layer states, bounded codes/messages, and
bounded diagnostics.

### Protocol-Facing Identity Boundary (M4)

Catalog-backed routes return the durable logical `ProjectId` in
`ProjectInfo.id`. The local path is a separately named compatibility
locator. Catalog and session counts are read from canonical
bindings. Local registration first registers the workspace locator
before delegating to `ProjectCatalog::register_local_project`.

## Key Types & APIs

| Type | File:line | Purpose |
|------|-----------|---------|
| `ProjectCatalog` | `project_catalog.rs:451` | Service struct |
| `ProjectCatalogRecord` | `project_catalog.rs:292` | Extended project row |
| `Locator` | `project_catalog.rs:69` | Typed reference enum (Local/Ssh/LinkedNode) |
| `CatalogLocatorRecord` | `project_catalog.rs:90` | Stored locator row |
| `HealthStatus` | `project_catalog.rs:238` | Operator-set health enum |
| `ProjectHealthRecord` | `project_catalog.rs:276` | Per-project health row |
| `WorkspaceSummary` | `project_catalog.rs:318` | Compact workspace ref |
| `LifecycleCounts` | `project_catalog.rs:330` | Active/archived/total |
| `HydrationReport` | `project_catalog.rs:343` | Restart hydration output |
| `LegacyAssociationReport` | `project_catalog.rs:356` | Legacy association output |
| `RegisterLocalProject` | `project_catalog.rs:378` | Registration input |
| `CatalogError` | `project_catalog.rs:406` | Error enum (Database/NotFound/InvalidValue/Conflict/AlreadyExists) |
| `Scanner` | `project_discovery.rs:406` | Reusable bounded scanner |
| `DiscoveryRoot` | `project_discovery.rs:100` | Explicit local root config |
| `ScanLimits` | `project_discovery.rs:145` | Finite work limits |
| `DiscoveryCandidate` | `project_discovery.rs:232` | One metadata-only candidate |
| `ReconciliationOutcome` | `project_discovery.rs:350` | Pure reconciliation decision |
| `DiscoveryCoordinator` | `project_discovery_service.rs:194` | Daemon coordinator |

## Configuration Surface

Discovery is opt-in under `discovery` in the config schema. Key
fields per root: `id`, `path`, `mode` (Git/Directory/Mixed),
`max_depth`, `max_visited_entries`, `max_candidates`,
`max_elapsed_ms`, `ignore`, `directory_markers`, `direct_child_only`,
`include_hidden`, `stat_concurrency`, `git_probe_concurrency`.

Safe defaults: disabled, depth 4, 10,000 entries, 1,000 candidates,
5 seconds.

## Invariants & Gotchas

1. **Path-independent identity**: `ProjectId` is never derived from
   a filesystem path.

2. **Archive is non-destructive**: Never deletes workspaces,
   repositories, sessions, locators, or files.

3. **Destroy requires an archived project and count confirmation**:
   permanent deletion cascades bound sessions atomically; dismissing the
   TUI confirmation sends no request.

4. **Listing is probe-free**: No LSP, Git, indexer, provider, or
   build initialization on catalog reads.

5. **Remote locators are inert**: `Ssh` and `LinkedNode` have no
   local-path coercion.

6. **Discovery never writes below roots**: The scanner is
   read-only. The coordinator delegates workspace/project authority
   to `ProjectStorage`.

7. **Symlinks not followed**: Discovery never follows symlinks.
   Symlinked entries produce a diagnostic.

8. **Reconciliation is deterministic**: `reconcile_candidate()` is
   pure. Fork conflicts and ambiguous lineages remain unresolved.

## Testing

```bash
# Catalog unit tests
cargo test -p codegg-core -- project_catalog

# Catalog integration tests (crates/codegg-core/tests/project_catalog.rs)
cargo test -p codegg-core --test project_catalog

# Discovery unit tests
cargo test -p codegg-core -- project_discovery

# Discovery service integration tests
cargo test -p codegg-core -- project_discovery_service

# Adversarial tests — `command_routing_adversarial` is a member of the
# root package's `command_git` family, not a standalone target.
cargo test --test command_git -- command_routing_adversarial
```

## Static Guards

```bash
python3 scripts/check_project_catalog_invariants.py --verbose
python3 scripts/check_discovery_invariants.py
```

## Schema and Migration

Schema v28 is additive. It creates:

- `project_locator` table (locator kinds, workspace/SSH/node fields,
  display summary, source, timestamps).
- `project_health` table (project-keyed status, error fields, source,
  evaluation timestamp).
- `legacy_catalog_association_marker` table (source, completion
  timestamp, counts).

Adds five columns to `logical_project`: `archived_at`, `description`,
`tags`, `registration_source`, `time_last_opened`.

Scan generations persisted in schema v29 (`discovery_root`,
`discovery_scan`, `discovery_observation` tables).

Idempotent re-runs accept `duplicate column name` errors for
`ALTER TABLE` statements and use `CREATE TABLE IF NOT EXISTS` /
`CREATE INDEX IF NOT EXISTS` for new tables and indexes.

## Related Docs

- `architecture/project_identity_storage.md` — ProjectStorage layer
- `architecture/identity.md` — Typed identity foundation
- `architecture/workspace.md` — Workspace registry
- `architecture/storage.md` — SQLite storage layer

## Source verification

Verified 2026-10-23 against `crates/codegg-core/src/project_catalog.rs`,
`crates/codegg-core/src/project_discovery.rs`,
`crates/codegg-core/src/project_discovery_service.rs`,
`crates/codegg-core/src/session/schema.rs`,
`crates/codegg-config/src/schema.rs`, `src/core/daemon_refresh.rs`,
`src/core/project_activation.rs`, and
`crates/codegg-core/src/workspace_services.rs`.

Corrections made in this pass:

- **`ProjectCatalog` line reference `:432` → `:451`** (the only stale ref in
  the Key Types table; the other twelve refs — `Locator` `:69`,
  `CatalogLocatorRecord` `:90`, `ProjectCatalogRecord` `:292`,
  `HealthStatus` `:238`, `ProjectHealthRecord` `:276`,
  `WorkspaceSummary` `:318`, `LifecycleCounts` `:330`,
  `HydrationReport` `:343`, `LegacyAssociationReport` `:356`,
  `RegisterLocalProject` `:378`, `CatalogError` `:406`, `Scanner`
  `project_discovery.rs:406`, `DiscoveryRoot` `:100`, `ScanLimits` `:145`,
  `DiscoveryCandidate` `:232`, `ReconciliationOutcome` `:350`,
  `DiscoveryCoordinator` `project_discovery_service.rs:194` — were
  re-checked and are still exact).
- **Test target fix.** `cargo test --test command_routing_adversarial`
  selects nothing: `command_routing_adversarial` is a member of the root
  package's `command_git` family
  (`tests/command_git/command_routing_adversarial.inc`). Corrected to
  `cargo test --test command_git -- command_routing_adversarial`, and the
  `crates/codegg-core/tests/project_catalog.rs` integration target was
  added.
- **Scanner limits completed.** `ScanLimits::default()` also bounds
  `max_output_bytes` (256 KiB) and `max_diagnostics` (128); the previous
  pass listed only six of the eight bounds, and the doc's phrase "does not
  follow symlinks by default" was wrong — the scanner never follows
  symlinks at all (a symlinked root is refused, a symlinked entry is
  ignored with a diagnostic).
- **"no I/O" corrected to "read-only"** for `project_discovery.rs` in the
  Where It Lives table: the scanner *does* read filesystem metadata and
  probe Git lineage; what it never does is write, register, or activate.
- **Module paths added** for `activate_project_workspace` /
  `project_health` (`src/core/daemon_refresh.rs`),
  `ProjectActivationLease` (`src/core/project_activation.rs`), and
  `WorkspaceServiceRegistry`
  (`crates/codegg-core/src/workspace_services.rs`).

Verified accurate, no change: the five `CatalogError` variants
(Database/NotFound/InvalidValue/Conflict/AlreadyExists), the v28 tables
(`project_locator`, `project_health`,
`legacy_catalog_association_marker`), the v29 tables (`discovery_root`,
`discovery_scan`, `discovery_observation`), the five added
`logical_project` columns, `MAX_LOCATOR_FIELD_LENGTH = 512`,
`HydrationReport`'s four fields, `ScanLimits::default()`'s depth/entries/
candidates/elapsed/stat-concurrency/git-probe-concurrency values, the
`DISCOVERY_GENERATION_RETENTION = 20` scan-generation retention, the
`discovery` config root field names (`max_visited_entries`,
`max_elapsed_ms`, `stat_concurrency`, `git_probe_concurrency`,
`include_hidden`, `directory_markers`, `direct_child_only`), and the
`register_local_project` / `delete_project` / `update_project` signatures.

Checked 2026-12-19 remote registration against
`ProjectCatalog::register_remote_project`, `Locator::Ssh`,
`MAX_LOCATOR_PATH_LENGTH` and `validate_locator_path` in
`crates/codegg-core/src/project_catalog.rs`, plus
`WorkspaceRegistry::get_or_register_remote` in
`crates/codegg-core/src/workspace.rs`.

Checked 2026-12-19 the repositories-panel semantics against
`ProjectCatalog::{remove_project_for_panel,restore_project_for_panel}` in
`crates/codegg-core/src/project_catalog.rs`,
`ARCHIVE_CAUSE_PROJECT_REMOVAL` and `normalize_archive_cause` in
`crates/codegg-core/src/session/store.rs`, and the v106 `session`
`archive_cause` column and `session_pin` table in
`architecture/storage-catalog.md`.
