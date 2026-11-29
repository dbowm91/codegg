# Remote Workspace Milestone R001 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/remote-workspace/R001-target-model-and-storage.md`

Source subsystem roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 (R001)

Repository baseline reviewed: `77f32ebed` (the plan's baseline); implementation landed on
`feat/auto-20261128-eff72923`

Implementation commits:

- `958010a75` — workspace execution target and the remote-root type boundary (R001)
- `6c288a1e8` — thread `target` through the six integration-family `WorkspaceRecord` literals
- `63c53c9c6` — make `migrate_v97` replayable and the v69 fixture representative

## 1. Executive finding

R001 is complete as an **invariant** milestone, and it is complete in the only sense it claimed:
the illegal state is now unrepresentable, and **no behaviour changed**. A remote root cannot be
turned into a `PathBuf` anywhere in the tree, `ExecutionContext` carries a target whose remote arm
holds text-only roots, the `workspace` table carries a target-qualified unique key, and every
existing entry point still refuses a remote workspace. No SSH code, no node, no protocol variant and
no user-visible capability was added.

## 2. Requirement-to-evidence matrix

| Plan §13 criterion | Evidence | Result |
|---|---|---|
| 1. A remote root cannot become a `PathBuf`; the guard fails when an accessor is added | `TargetRoot` exposes `as_str`/`is_absolute`/`is_root` only and implements no `AsRef<Path>` or `Deref`; `ResolvedWorkspacePath::into_local_path` returns a typed error for the remote arm. `check_project_catalog_invariants.py --self-test` rejects an injected `TargetRoot` path accessor, an injected `AsRef<Path>` conversion, an injected remote `Locator` accessor and a materialization at a call site (13 cases) | met |
| 2. Every pre-existing local workspace resolves identically after migration, proven on a populated database | `migrate_v96` rebuilds the table inside one transaction and copies every row as `local`; the populated-v95 test asserts row count, ids, canonical roots, a referencing foreign key and the indexes survive; a forced-DDL-failure test proves rollback to 95 with foreign-key enforcement restored | met |
| 3. Two workspaces on one host cannot share a path; two hosts may hold the same path | The inline `UNIQUE` is replaced by a unique index over `(target_kind, host_ref, canonical_root)`; storage tests assert the duplicate `(local, '', root)` is refused and the same root under two hosts is accepted | met |
| 4. A remote target cannot be created through any existing request entry point | `get_or_register_remote` is a typed `RemoteWorkspaceUnavailable` refusal; no `CoreRequest` variant exists; the remote arm of `ExecutionContext` is never constructed by a request path | met |
| 5. `scripts/verify.sh quick` passes and no test was skipped to make it pass | `Quick verification passed.` at `6c288a1e8` and again at the tip after `63c53c9c6`; no test was skipped, ignored or weakened | met |

## 3. Production implementation evidence

- `crates/codegg-core/src/workspace.rs` — `RemoteHostRef`, `TargetRoot`, `WorkspaceTarget`,
  `ResolvedWorkspacePath`, the target on `WorkspaceRecord`, the target-aware resolvers, the typed
  remote refusal, and `ExecutionContext`'s separate text-only remote roots.
- `crates/codegg-core/src/session/schema.rs` — `migrate_v96`, dispatched through
  `migrate_v96_and_record`, which disables foreign keys on one checked-out connection, runs the
  rebuild and the version write in one transaction, and restores enforcement before returning the
  connection to the pool. The rebuild creates `workspace_v96` with the local/ssh `CHECK`, copies
  every row as local, drops the old table, renames, and recreates both indexes.
- `crates/codegg-core/src/project_storage.rs`, `project_catalog.rs` — hydration and the local-only
  catalog registration.
- `src/interactive_process.rs` — the only production consumer of `resolve_relative_cwd` rejects
  remote materialization with a typed workspace-policy error.
- `scripts/check_project_catalog_invariants.py` — rewritten into its successor invariant.

## 4. Verification executed

All commands local, in this worktree.

| Command | Result |
|---|---|
| `cargo test -p codegg-core` | 1,056 library tests and every integration family passed |
| `cargo check --workspace --all-targets` | clean |
| `python3 scripts/check_project_catalog_invariants.py` | 9/9 checks passed |
| `python3 scripts/check_project_catalog_invariants.py --self-test` | 13/13 cases passed |
| `./scripts/check-core-boundary.sh` | passed |
| `python3 scripts/check_storage_catalog.py` | passed |
| `scripts/verify.sh quick` | `Quick verification passed.` |

Not run: a full workspace `nextest` sweep and a clippy pass. They are not required by R001 §11 and
no claim rests on them.

## 5. Invariant review

- **Local uniqueness is preserved verbatim.** Two local workspaces still cannot share a canonical
  root; the key merely gained two constant columns on the local arm.
- **Existing workspaces are unchanged.** Same ids, same roots, same bindings; the migration copies
  rows rather than recomputing anything.
- **One authority, one daemon.** No new store, scheduler or authority was introduced.
- **The guard keeps its teeth.** It is a rewrite, not a deletion, and its self-test proves it
  rejects each class of injected accessor.
- **`codegg-core` stays free of transport.** `TargetRoot` carries no SSH detail; the core-boundary
  guard passes.

## 6. Failure and recovery review

Migration failure leaves the marker at 95 and the original table intact, because the rebuild and
the version write share one transaction; a crash mid-migration retries from 95. A partial rebuild is
not a recoverable state, and the code does not create one. Concurrent registration of one target is
arbitrated by the unique index; the losing caller re-reads. A session bound to a target reloads with
the same target.

## 7. Migration and compatibility review

One additive migration. `STORAGE_LAYOUT_VERSION` moved 95 → 96 here and then 96 → 97 with M001, and
`architecture/storage-catalog.md` was regenerated from the migration chain rather than hand-edited.
Every pre-existing column keeps its meaning; the two new columns are `NOT NULL DEFAULT` with a
`CHECK` that ties `target_kind` to whether `host_ref` is empty. `migrate_v97` is replayable because
this repository's tests rewind the marker and re-run the chain.

## 8. Security review

No credential material enters a domain type, a log line or a debug rendering: a host is an opaque
bounded reference and a root is validated text. The remote arm is unreachable from every
authenticated request, and a test asserts that rather than assuming it. The guard prevents the one
coercion that would silently reinterpret a remote path as a local one.

## 9. Documentation and operations

`architecture/workspace.md`, `architecture/storage-catalog.md` (generated) and
`architecture/project_catalog.md` state the successor invariant in the same words the guard
enforces; `docs/tools.md` no longer claims a local-only workspace root. There is no operator surface
to document: nothing a user can do changed.

## 10. Unresolved findings

- **Low — the local path fields are empty on a remote record/context.** `WorkspaceRecord::canonical_root`
  is `PathBuf::new()` for a remote target, and `ExecutionContext`'s path fields are empty for a remote
  context. Nothing in production can build either this milestone, and the guard fails on any
  materialization, so the state is unreachable rather than unsafe. It must be closed by the milestone
  that first creates a real remote record (R003/R005), either by refusing every local-only consumer or
  by making the field an `Option`.
- **Low — registration contention is proven at the index, not through a successful registration.** No
  successful remote registration exists by design, so the convergence test operates on the unique
  index directly. The successful-path contention test belongs to R003.
- **Low — one unreachable dispatch arm remains.** `migrate_and_record`'s `96 => migrate_v96(&mut tx)`
  arm is unreachable because `migrate_and_record` delegates version 96 to the foreign-key-off wrapper
  first. The arm is harmless but should be removed the next time that function is touched.

## 11. Roadmap disposition

R001 is closed. R002 and R003a were independent first tracks and remain so; R003 now needs all three
and is still not started. No downstream plan was unblocked by this closure beyond the removal of
R001's own gate.

## 12. Registry updates

- Remote-workspace row: R001 **closed** (this record), R002 **conditionally closed**, R003a in
  flight.
- The registry's blocked-work rows for R001/R002/R003a were already moved to dependency-ready when
  ADR-0072 and ADR-0073 were accepted; R001's row moves from ready to closed here.
