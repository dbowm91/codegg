# Hosted CI Signal Recovery Milestone M001 — Windows Build Restoration

Status: ready for handoff

Repository baseline: `fc5312865` (`origin/main` at `4f46a948a`)

Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md#m001--windows-build-restoration`

Long-term requirements:

- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic;
- `plans/003-planning-process.md` §2.3–2.4.

Applicable ADRs: none. This milestone changes no identity, authority, protocol, storage or
compatibility contract. It removes a reference to a constant that does not exist on the target and
replaces a raw signal number with a platform-neutral intent that both platform arms already
distinguish.

Primary class: **invariant** — a supported build target must compile — with an infrastructure
obligation.

Predecessor record this milestone discharges: `plans/closure/planning-corpus/005-status.md` §4 and §10
classify the Windows build break as **Medium**, state that it predates both Windows lanes, and leave
it unrepaired because it was outside that closure's scope. This milestone is the repair.

---

## 1. Objective (one bounded outcome)

`cargo test --locked -p codegg --features windows-sandbox-test-support --test security_permission --no-run`
succeeds for a Windows target, so `Windows native probe contract` and `Windows process launcher`
reach test execution instead of failing at compile.

The milestone is satisfied by a compiling Windows target and unchanged Linux/macOS behaviour. It is
**not** satisfied by making the Windows lanes green: once they compile they will report whatever the
probe matrix actually finds, and that result belongs to the Windows roadmap, not to this milestone.

## 2. Why this milestone is ready

- **Hard dependencies:** none. Both defects are in the tree at the baseline.
- **Interface dependencies:** stable. `codegg_sandbox::SANDBOX_ACK_FD` and `SANDBOX_STATUS_FD` are
  `pub const`s under `#[cfg(unix)]`; `src/remote/launcher.rs`'s `signal_group` is already split into
  `#[cfg(unix)]` and `#[cfg(not(unix))]` arms, so the platform seam exists and only its argument type
  is wrong.
- **Precedent:** the repository already gate-names the Windows-only surface elsewhere —
  `src/security/sandbox.rs` carries `#[cfg(target_os = "macos")] pub use codegg_sandbox::LEGACY_HELPER_BACKEND;`
  and `#[cfg(target_os = "linux")] pub use codegg_sandbox::{linux_launch, linux_mount_view, linux_seccomp};`.
  Pulling two `#[cfg(unix)]` constants out of an unconditional `pub use` is the same idiom, not a new
  mechanism.
- No new dependency, feature, migration or protocol variant is required.

## 3. Current implementation evidence

Both failures are hosted, reproduced on the branch and on `origin/main`'s tip.

### 3.1 The descriptor constants are re-exported unconditionally

`crates/codegg-sandbox/src/lib.rs` defines them for Unix only:

```rust
#[cfg(unix)]
pub const SANDBOX_STATUS_FD: i32 = 3;
#[cfg(unix)]
pub const SANDBOX_ACK_FD: i32 = 198;
```

`src/security/sandbox.rs` re-exports them inside a single unconditional block:

```rust
pub use codegg_sandbox::{
    ...
    MAX_SANDBOX_STATUS_BYTES, PROCESS_SCOPE_ABI_RECORD, SANDBOX_ACK_FD, SANDBOX_STATUS_FD,
    SANDBOX_STATUS_VERSION, UNCONTAINED,
};
```

On a Windows target the compiler reports:

```text
error[E0432]: unresolved imports `codegg_sandbox::SANDBOX_ACK_FD`, `codegg_sandbox::SANDBOX_STATUS_FD`
```

The consumers of the re-export are already Unix-only:
`src/managed_process.rs` uses all three sites (`libc::dup2`, `libc::fcntl`) inside `#[cfg(unix)]`
functions, so gating the re-export does not remove a Windows consumer.

### 3.2 The launcher passes Unix signal numbers to a platform-split function

`src/remote/launcher.rs`:

```rust
async fn terminate_child(child: &mut Child, pid: Option<u32>) {
    signal_group(pid, libc::SIGTERM);      // :486
    ...
    signal_group(pid, libc::SIGKILL);      // :488
    ...
}

impl Drop for ProcessGroupDropGuard {
    fn drop(&mut self) {
        if self.armed {
            signal_group(self.pid, libc::SIGKILL);   // :502
        }
    }
}

#[cfg(unix)]
fn signal_group(pid: Option<u32>, signal: libc::c_int) { ... libc::kill(-(pid as libc::pid_t), signal) ... }
#[cfg(not(unix))]
fn signal_group(_pid: Option<u32>, _signal: i32) {}
```

The function is already split; the **arguments** are not. On Windows, `libc::SIGKILL` does not exist:

```text
error[E0425]: cannot find value `SIGKILL` in crate `libc`   (reported at :488 and :502)
```

At `libc` 0.2.186 the compiler reports no error for `libc::SIGTERM` at `:486`. That is a property of
this `libc` version, not a licence to keep a raw Unix signal number in a platform-neutral call: the
fix removes all three references so the call site cannot drift back into a per-version accident.

### 3.3 Hosted runs

| Tree | Workflow | Run | Outcome |
|---|---|---|---|
| `fc5312865` | Windows native probe contract | `46509925144` | failure at `C019 independent actual-child probe matrix` (compile) |
| `fc5312865` | Windows process launcher | `46509924788` | failure at `Windows managed process launcher tests` (compile) |
| `4f46a948a` (main) | Windows native probe contract | `46478456106` | identical E0432/E0425 |
| `4f46a948a` (main) | Windows process launcher | `46478456208` | identical E0432/E0425 |

The two lanes are red at compile on both trees, so today they cost their full duration and report no
test result at all.

## 4. Invariants that must not regress

- **I1 — the constants stay Unix-only.** Publishing them on Windows would declare a descriptor
  contract for a helper protocol that Windows does not implement. The fix gates the re-export; it
  never un-gates the definition.
- **I2 — no fabricated value.** The Windows arm of `signal_group` must not be given a plausible-looking
  number so the call compiles. A no-op that is visibly a no-op is correct; a fake `SIGKILL` value is a
  false contract and is forbidden.
- **I3 — Windows behaviour is unchanged.** `signal_group` is already a no-op off Unix, so a Windows
  child process group is not signalled before or after this change. This milestone is
  behaviour-preserving; it is a compile repair.
- **I4 — Linux and macOS behaviour is unchanged.** The Unix arm must still deliver `SIGTERM` then
  `SIGKILL` in that order, and the drop guard must still send the kill signal.
- **I5 — no test is deleted, ignored or relaxed.** Neither lane's test invocation changes.
- **I6 — the workspace stays warning-clean.** Any unused-import or unused-variable warning introduced
  by gating is a failure under `-D warnings`.

## 5. Scope

### In scope

- `src/security/sandbox.rs` — gate the two descriptor re-exports.
- `src/remote/launcher.rs` — replace the raw signal argument with a platform-neutral intent and map it
  inside the `#[cfg(unix)]` arm.
- A focused compile check for the Windows target, and the existing Linux/macOS checks.

### Out of scope

- Implementing Windows process containment, job objects, or any Windows sandbox backend.
- Changing the probe matrix, the `--features windows-sandbox-test-support` surface, or the workflow
  files. M002/M003 own the workflows.
- Making the Windows lanes green. Their assertions are the Windows roadmap's subject.
- Removing or renaming the two descriptor constants.
- Any change to `src/managed_process.rs`; its uses are already `#[cfg(unix)]`.

## 6. Required production changes

### 6.1 `src/security/sandbox.rs`

Remove `SANDBOX_ACK_FD` and `SANDBOX_STATUS_FD` from the unconditional `pub use codegg_sandbox::{...}`
block and add a gated re-export beside the existing platform-gated re-exports:

```rust
#[cfg(unix)]
pub use codegg_sandbox::{SANDBOX_ACK_FD, SANDBOX_STATUS_FD};
```

The public path `codegg::security::sandbox::SANDBOX_STATUS_FD` must remain valid on Unix, because
`src/managed_process.rs` names it through that path.

### 6.2 `src/remote/launcher.rs`

Introduce a two-variant intent and make the platform arms own the mapping:

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupSignal {
    Terminate,
    Kill,
}

#[cfg(unix)]
fn signal_group(pid: Option<u32>, signal: GroupSignal) {
    let signal = match signal {
        GroupSignal::Terminate => libc::SIGTERM,
        GroupSignal::Kill => libc::SIGKILL,
    };
    if let Some(pid) = pid {
        let _ = unsafe { libc::kill(-(pid as libc::pid_t), signal) };
    }
}

#[cfg(not(unix))]
fn signal_group(_pid: Option<u32>, _signal: GroupSignal) {}
```

Update the three call sites to pass `GroupSignal::Terminate` and `GroupSignal::Kill`.

Order and count at the call sites are preserved exactly: `terminate_child` sends terminate, waits
100 ms, sends kill, waits up to 1 s, then falls back to `start_kill`; the drop guard sends kill. If a
narrower refactor would change that sequence, do not take it in this milestone.

## 7. Ordered work packages

### WP1 — gate the descriptor re-export

Intent: make the re-export's platform claim match the definition's.

Changes: `src/security/sandbox.rs` as in §6.1.

Acceptance evidence: `cargo check -p codegg --all-targets` green on the host; the Windows compile
error for E0432 is gone.

### WP2 — platform-neutral group signal

Intent: the call site no longer names a Unix constant.

Changes: `src/remote/launcher.rs` as in §6.2.

Acceptance evidence: the Windows compile error for E0425 is gone; the Unix arm's mapping is asserted
by reading the code path and by the existing remote-launcher tests.

### WP3 — prove the Windows target compiles

Intent: the milestone's actual acceptance property.

Changes: none; evidence only.

Acceptance evidence: a Windows-target `--no-run` compile of the probe test target succeeds. Record the
exact command and the tree it ran on. Prefer the hosted lane; if a hosted Windows runner is not
available for this worktree, record the milestone as `conditionally closed` with that exact missing
condition and do not claim it green.

### WP4 — prove nothing else moved

Intent: the repair is behaviour-preserving.

Changes: none; evidence only.

Acceptance evidence: Linux/macOS host checks and the scoped remote tests; `scripts/verify.sh quick`.

## 8. Failure, cancellation, restart, contention semantics

- **Failure:** a Windows compile still failing after WP1 and WP2 means a third un-gated reference
  exists. Search for the identifier rather than guessing; do not add a blanket `#[cfg]` to a module
  that a Windows consumer needs.
- **Cancellation:** none. The change is compile-time only and adds no task, wait or deadline.
- **Restart:** none. No durable state, no protocol, no migration.
- **Contention:** none. `signal_group` is called on the remote-launcher path only; the milestone adds
  no shared state and takes no lock.
- **Ordering hazard:** the two work packages are independent, but WP3 cannot pass until both land.

## 9. Compatibility and migration

- **Public surface:** on Unix, unchanged — the same names remain reachable at the same path. On
  Windows, the names stop resolving, which is the correct contract because the constants do not exist
  there. No shipped Windows consumer references them; the only consumers are `#[cfg(unix)]`.
- **No migration**, no storage change, no protocol change, no config change.
- **No dependency change.** If the fix appears to need a new crate for Windows signalling, stop: that
  is M001's stop condition, not its scope.

## 10. Required tests

- **Focused:** the existing `src/remote/launcher.rs` unit tests (if any) and the remote probe tests
  continue to pass. Add no test that only asserts compilation.
- **Windows compile:** the acceptance property is a compile, so the evidence is a compile command and
  its exit status, quoted with the tree.
- **Behaviour:** if a test can observe the terminate-then-kill sequence on Unix without adding a
  flaky timing dependency, add it. If doing so requires a sub-second margin, do not: M004 exists to
  remove that class, and this milestone must not add to it.
- **No test duplication.** Do not restate an existing remote-launcher assertion.

## 11. Required verification commands

```text
cargo fmt --check --all
cargo check -p codegg --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
scripts/verify.sh quick
```

Windows compile evidence (hosted lane, or a Windows runner):

```text
cargo test --locked -p codegg --features windows-sandbox-test-support --test security_permission --no-run
cargo test --locked -p codegg --features windows-sandbox-test-support --test windows_sandbox_test_support --no-run
```

Quote the run id for any hosted result. A local result is labelled local.

## 12. Documentation updates

- `architecture/security.md` states that the helper protocol uses the fixed descriptor numbers. If it
  presents them as a cross-platform contract, correct that sentence: they are Unix-only and now say
  so in the re-export.
- Do not edit the workflow files; M002/M003 own them.
- Record the fix in the milestone closure record, naming
  `plans/closure/planning-corpus/005-status.md` as the finding it discharges.

## 13. Acceptance criteria (externally observable)

1. A Windows target compiles the `security_permission` and `windows_sandbox_test_support` test
   binaries. Evidence: the `--no-run` commands exit zero, quoted with the tree and runner.
2. `Windows native probe contract` and `Windows process launcher` no longer fail at compile. Their
   subsequent pass or fail is reported, not claimed as this milestone's outcome.
3. Linux and macOS builds are unchanged: the host checks, clippy and `quick` are green.
4. `codegg::security::sandbox::SANDBOX_STATUS_FD` still resolves on Unix and no longer resolves on
   Windows.
5. No new test depends on a sub-second wall-clock margin.

## 14. Stop conditions

Report rather than improvise when any of these is true:

- the Windows fix appears to need Windows process-containment authority, a new crate, or a new
  platform module;
- a Windows consumer of the descriptor constants is found outside `#[cfg(unix)]` — that is a different
  defect with its own authority question;
- the Unix terminate sequence cannot be preserved without changing behaviour;
- satisfying the compile requires `#[allow(dead_code)]`, an unused-import suppression, or a fabricated
  constant;
- the hosted Windows lanes fail on a **probe assertion** after compiling. That is a real result for the
  Windows roadmap; this milestone stops at "it compiles and reports".

## 15. Closure evidence required

- The tree and SHA the fix landed on.
- Both `--no-run` commands with exit status, and the runner that produced them.
- The hosted run ids for both Windows lanes, with their post-compile outcome stated truthfully.
- `scripts/verify.sh quick` output on the host, labelled local.
- A statement that Linux and macOS behaviour is unchanged, with the evidence for it.
- If no hosted Windows run exists for the tree: `conditionally closed`, the exact missing condition
  named, and no green claim.

## 16. Handoff notes

- The two defects are independent; fix both, but keep them in separate commits so a bisect can tell
  them apart.
- `signal_group`'s non-Unix arm already exists. Do not delete it and do not "implement" it — the
  absence of a Windows process-group signal is pre-existing and out of scope.
- `libc::SIGTERM` resolving on Windows at `libc` 0.2.186 is a coincidence of that version's surface,
  not evidence that the call is portable. Remove all three raw references.
- The lane durations this milestone is trying to make worthwhile are recorded in the source roadmap
  §4.1. Do not quote them as this milestone's saving: it removes zero lanes.
