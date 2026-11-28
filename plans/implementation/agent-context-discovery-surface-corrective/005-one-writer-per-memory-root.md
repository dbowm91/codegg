# Agent Context Discovery Corrective M005 — One Writer per Memory Root

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/agent-context-discovery-surface-corrective-addendum.md#m005`
Long-term requirements: `plans/000-long-term-specification.md` §§24, 26, 29
Applicable ADRs: none. §14 names the stop conditions.
Primary class: infrastructure

## 1. Objective

Give the store a root that comes from `DaemonPaths`, make it injectable for tests, remove the
empty-root default that can write relative to the process working directory, and permit exactly
one writer per root so a second process refuses instead of overwriting another's records.

## 2. Why this milestone is ready

It is confined to store construction and persistence. `DaemonPaths` already owns the
platform-default config root with the same value the store hardcodes, so production behaviour
is unchanged for default paths while overrides start to apply. `HabitStore::with_root` is the
in-repo precedent for testability.

## 3. Current implementation evidence

- The root is `dirs::config_dir()/codegg/memory`, built inline. It is not derived from
  `DaemonPaths`, so a daemon data-root override does not isolate memory.
- There is no root-injectable constructor. `MemoryStore::new()` is the only production
  constructor and `MemoryStore::default()` is the only test seam, and it has an empty root.
- `Default` sets an empty root and `auto_save = false`. Four `unwrap_or_else` sites in the CLI
  fall back to it, so a store that failed to open becomes a silent in-memory store instead of
  a reported unavailability.
- `tests/agent_loop/memory.inc` calls `MemoryStore::new()` and `add` with auto-save enabled,
  so the suite writes the developer's real memory directory. One test asserts that a search for
  a fixed string is empty, which depends on the developer's data.
- `save_unlocked` rewrites every namespace from this process's snapshot. `flock` around the
  write prevents a torn file, not a lost update: two live stores can drop each other's
  namespaces, and `migrate_project_namespace` removes the legacy directory outright.

## 4. Invariants that must not regress

1. Every store has an absolute root derived from an owner (`DaemonPaths` or an explicit test
   root). A relative or empty root is refused at construction.
2. At most one process writes a root. A second writer refuses writes and keeps reading.
3. A refused write is reported, not swallowed: the caller sees a typed error.
4. No test constructs the production store or writes a user directory.
5. A reader still observes a consistent file: the existing synced temporary file plus rename
   remains, and the per-save lock remains for the save-versus-read race.
6. A missing or unopenable store disables memory rather than substituting a working-looking
   empty one.

## 5. Scope

In: the constructors, the root policy, the writer lease, the CLI fallbacks, the test
isolation guard, and the removal of `App::memory_store` once M002 has moved consolidation.

Out: merge-on-save, deletion tombstones, a second store for any reason, the format (M004) and
the read scope (M001).

## 6. Required production changes

**Constructors.**

- `MemoryStore::with_root(root: PathBuf, auto_save: bool) -> Result<Self, MemoryError>`;
  refuses a relative, empty or non-directory root.
- `MemoryStore::from_paths(&DaemonPaths, auto_save)` using `paths.config_root().join("memory")`.
- `MemoryStore::new()` delegates to `from_paths(&DaemonPaths::default())` and stays as the
  convenience constructor for the CLI.
- Delete `impl Default`. Replace each fallback with `None` plus a warning, so the daemon
  reports `missing_memory_store` (existing behaviour for an absent store) and the tools are
  not registered.

**Writer lease.**

- On the first save, open `root/.writer` and take `flock(LOCK_EX | LOCK_NB)`. On success hold
  the descriptor for the process lifetime; on failure return
  `MemoryError::RootOwnedElsewhere { root }` and write nothing.
- Keep the existing per-save `.lock` around the temporary-file write and rename.
- `add`, `delete` and consolidation surface the typed error to their caller; they do not log
  and continue as if the write succeeded.
- `migrate_project_namespace` requires the lease before it removes a directory.

**Call sites.**

- `crates/codegg-cli/src/main.rs`: four construction sites become `Option<MemoryStore>`; a
  failed construction logs one warning and passes `None`.
- After M002, delete `App::memory_store`, `set_memory_store` and the TUI-only uses. A test
  that needs a store constructs one with `with_root`.

**Recurrence guard.** Add `scripts/check_memory_test_isolation.py`, which fails when a test
path or a `#[cfg(test)]` body constructs `MemoryStore::new`, and when any store construction
passes a relative path. It carries `--self-test`, injecting both defects. Wire it into
`scripts/verify.sh`'s guard list and the CI workflow so the two agree.

## 7. Ordered work packages

**WP1 — root policy and constructors.** Accept: a relative root is refused; `from_paths` uses
the override root; `new()` is byte-identical in behaviour to today for default paths.

**WP2 — remove the default and fix the fallbacks.** Accept: no `MemoryStore::default` remains;
a failed construction yields no memory tools and a reported unavailability.

**WP3 — writer lease.** Accept: a second store on one root refuses a save and the first
store's files are unchanged; killing the first process releases the lease for the second.

**WP4 — test isolation and the guard.** Accept: the whole suite passes with `HOME` pointed at
a temporary directory and nothing is created under the real config root.

**WP5 — remove the TUI store (after M002).** Accept: no TUI path constructs a store.

## 8. Failure, cancellation, restart, contention semantics

The lease is advisory and process-scoped: the kernel releases it when the descriptor closes or
the process dies, including SIGKILL. A reader never takes it. A writer that cannot acquire it
does not retry in a loop; it reports once per operation. A save interrupted before the rename
leaves the previous file; a save interrupted after the rename leaves the new one; neither is
partial because the temporary file is synced first.

## 9. Compatibility and migration

Default roots resolve to the same directory as before, so existing records are found without
a move. An operator using `CODEGG_DATA_HOME` now gets an isolated memory root for the data
root override; this is a behaviour change and belongs in the release note. No record is
rewritten by this milestone.

## 10. Required tests

- Unit: relative, empty and file-path roots are refused.
- Unit: `from_paths` honours an override root.
- Integration: second store on one root — save refused, first store's files byte-identical.
- Integration: drop the first store — the lease is released and the second save succeeds.
- Isolation: run the memory tests with a temporary `HOME`; assert nothing appears under the
  real config root.
- Guard: `--self-test` rejects an injected `MemoryStore::new` in a test and a relative root.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- memory
cargo test -p codegg --test agent_loop -- memory
python3 scripts/check_memory_test_isolation.py --self-test
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/memory.md`: replace the hardcoded storage path with the `DaemonPaths` rule, and
document the writer lease, what a refused write reports, and the test-isolation requirement.
`architecture/storage.md` (if it lists roots): add the memory root.

## 13. Acceptance criteria (externally observable)

1. Two processes on one root: the second is told it cannot write; the first's records are
   intact.
2. A relative root is refused at construction.
3. A store that cannot be constructed leaves memory reported unavailable, not silently empty.
4. The test suite creates no file under the developer's real config root.
5. An override data root isolates memory.

## 14. Stop conditions

- Stop if a legitimate design requires two simultaneous writers on one root (for example an
  in-process TUI and a daemon sharing a root by contract). D3 accepted one writer per root, so
  that case needs a merge protocol and an ADR; do not implement last-writer-wins.
- Stop if the writer lease cannot be acquired lazily without changing the store's public
  constructor shape beyond `with_root`/`from_paths`.
- Stop if the isolation guard cannot be made non-vacuous; report rather than wiring a guard
  that cannot fail.

## 15. Closure evidence required

- The contention and isolation test results.
- The guard's `--self-test` output and its placement in the guard list.
- `scripts/verify.sh quick` green.

## 16. Handoff notes

The empty-root `Default` is latent today, not active: `auto_save` is false and nothing saves
through a default store. Fix it anyway. The first caller that adds a store and flips auto-save
would write `.lock` and namespace directories relative to the daemon's working directory, and
that class of bug is invisible until a checkout is retargeted.
