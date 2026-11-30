# Agent Context Discovery Corrective M005 — Closure Status

Status: closing

Source implementation plan:
`plans/implementation/agent-context-discovery-surface-corrective/005-one-writer-per-memory-root.md`

Source roadmap: `plans/subsystems/agent-context-discovery-surface-corrective-addendum.md` §7 M005.

Repository baseline reviewed: `cf2edc632`.

## 1. Executive finding

The memory store no longer derives its root from a hardcoded `dirs::config_dir()` path, the
empty-root `Default` that could write relative to the process working directory is deleted, and
exactly one process per root may write: a second writer is refused with a typed error while
reads stay available. The milestone is **`closing`, not `closed`**: the code, the documentation
and the recurrence guard are in the tree and the guard has been observed passing, but the
verification commands the plan names are run by the parent session's integration gate and are
not yet recorded below.

## 2. Production evidence

- `crates/codegg-core/src/memory/mod.rs`: `MemoryError::InvalidRoot` and
  `MemoryError::RootOwnedElsewhere`; `MemoryStore::with_root(root, auto_save)` refuses a
  non-absolute or non-directory root, `from_paths(&DaemonPaths, auto_save)` resolves
  `paths.config_root().join("memory")`, and `new()` delegates to `from_paths` with the default
  paths. `impl Default for MemoryStore` is **gone**.
- `ensure_writer_lease` opens `root/.writer`, takes `flock(LOCK_EX | LOCK_NB)` via
  `flock_try_lock`, returns `RootOwnedElsewhere` on contention and otherwise keeps the
  descriptor in `writer_lease: Mutex<Option<fs::File>>` for the store's lifetime. The per-save
  `.lock` around the synced temporary file and rename is retained, so the save-versus-read race
  is still covered.
- `crates/codegg-cli/src/main.rs`: the construction sites yield `Option<MemoryStore>` and log one
  warning rather than substituting an empty store that looks usable.
- Test sites now construct isolated roots: `tests/agent_loop/memory.inc`, `src/tool/memory.rs`,
  `src/agent/turn_runtime.rs` and the store's own unit tests all pass an explicit temporary root.

## 3. Acceptance criteria, item by item

| Criterion (plan §13) | State |
|---|---|
| 1. Two processes on one root: the second is told it cannot write; the first's records are intact | met in-process by `a_second_writer_is_refused_and_the_first_store_is_unchanged` (`mod.rs:1573-1587`): the second store still `list`s, its `add` returns `RootOwnedElsewhere`, the index file is byte-identical, and `drop(first)` lets the second save |
| 2. A relative root is refused at construction | met — unit cases cover empty, relative and file roots (`mod.rs:1549-1555`) |
| 3. A store that cannot be constructed leaves memory reported unavailable, not silently empty | met — `impl Default` removed and the CLI carries `Option<MemoryStore>` |
| 4. The test suite creates no file under the developer's real config root | guarded mechanically (§4); the cargo run itself is recorded in §5 |
| 5. An override data root isolates memory | met by `from_paths` resolving through `DaemonPaths` |

## 4. Recurrence guard

`scripts/check_memory_test_isolation.py` fails when a test source path or a `#[cfg(test)]` body
constructs `MemoryStore::new`, and when a `with_root` call passes an obviously relative literal.
It is built on the shared `scripts/rust_test_scan.py` scanner rather than a regex, because a
regex scan misreads Rust lifetimes. It is wired into `scripts/verify.sh` `run_guards()` and into
`.github/workflows/ci.yml` with the same two steps, so the two agree.

Observed in this worktree, by the parent session:

```
python3 scripts/check_memory_test_isolation.py --self-test
  rejected cfg(test) MemoryStore::new: src/memory_probe.rs:1
  rejected relative with_root path: tests/memory_probe.rs:1
  memory test isolation guard self-test passed
python3 scripts/check_memory_test_isolation.py
  memory test isolation guard passed
```

## 5. Verification

**Pending.** This record is written before the integration gate runs; the parent session owns
`scripts/verify.sh quick`. The plan's commands — `cargo test -p codegg-core -- memory`,
`cargo test -p codegg --test agent_loop -- memory`, the guard's `--self-test`, `verify.sh scoped`
and `verify.sh quick` — are to be recorded here with their results. No cargo result is claimed in
this section, and hosted CI was not run for this worktree.

## 6. Deviations and notes

- **WP5 needed no work.** The plan sequences the removal of the TUI store after M002; M002 landed
  as `aeaf4e39a` and had already deleted it, so no TUI path constructs a store.
- **The lease is advisory and process-scoped by design.** The kernel releases it when the
  descriptor closes or the process dies, including `SIGKILL`, which is what the plan's §8 asks
  for; a writer that cannot acquire it reports once per operation rather than retrying in a loop.
- **A behaviour change worth a release note** (plan §9): an operator using an explicit config-root
  override now gets an isolated memory root. Default paths resolve to the same directory as
  before, so no record moves.

## 7. Documentation

`architecture/memory.md` now states the `DaemonPaths` root rule, the `.writer` lease, what a
refused write reports, the `writer_lease` field, and the isolation requirement; its constructor
table lists `with_root` and the rejection rule. A historical audit section that quotes the old
`dirs::config_dir()` path was left as written, because it records what was true when it was
measured.
