# Hosted CI Signal Recovery M001 — Windows Build Restoration

Status: closed (recommended; owner acceptance outstanding)

Milestone plan: `plans/implementation/hosted-ci-signal-recovery/001-windows-build-restoration.md`
Source roadmap: `plans/subsystems/hosted-ci-signal-recovery-roadmap.md`

## 1. Implementation commits

- `ba4a526b3` — `fix(sandbox): gate the helper descriptor re-exports to unix`
- `1b1872391` — `fix(remote): name the group signal by intent, not by a unix constant`

## 2. Requirement-to-evidence matrix

| Requirement | Evidence |
|---|---|
| A Windows target compiles the two probe test binaries | Hosted probe lane `46525977947` is **green**: `security_permission` 283 passed / 0 failed, `windows_sandbox_test_support` 10 passed / 0 failed |
| The launcher lane reaches test execution | Hosted launcher lane `46525978165` **completed `success`, 22/22 steps**, including step 8 "Windows managed process launcher tests", where the previous run died compiling. Corroborated on the settled tree by `46534026803` (**success**, 1432 s) |
| The constants stay Unix-only (I1) | `src/security/sandbox.rs` re-export is `#[cfg(unix)]`; the definitions are unchanged |
| No fabricated value (I2) | `GroupSignal`'s `#[cfg(not(unix))]` arm is the same explicit no-op; no signal number is invented |
| Windows behaviour unchanged (I3) | The non-Unix arm was already a no-op; only the argument type changed |
| Linux/macOS behaviour unchanged (I4) | The Unix arm maps `Terminate`→`SIGTERM`, `Kill`→`SIGKILL`; call order and count unchanged |
| No test deleted, ignored or relaxed (I5) | No test file touched by either commit |
| Warning-clean (I6) | `cargo clippy --workspace --all-targets --locked -- -D warnings` passed |

## 3. Tests and guards run

- `cargo fmt --all -- --check` — pass.
- `cargo check -p codegg --all-targets --locked` — pass (1 m 09 s, local).
- `cargo clippy --workspace --all-targets --locked -- -D warnings` — pass (local).
- `scripts/verify.sh quick` — **passed** (local).
- Hosted: `46525977947` (green) and `46525978165` (completed success, 22/22 steps); settled tree `46534026590` and `46534026803` both green.

## 4. Migration and compatibility

None. The public path `codegg::security::sandbox::SANDBOX_STATUS_FD` still resolves on Unix and no
longer resolves on Windows, which is the correct contract: the helper protocol does not exist there.
No shipped Windows consumer referenced either name; every consumer is inside `#[cfg(unix)]`
(`src/managed_process.rs:2033`, `:2123`).

## 5. Security and contention

No containment authority, claim or gate moved. The milestone adds no task, deadline, lock or durable
state.

## 6. Documentation evidence

`architecture/security.md` now says "Unix-only" where it names the two descriptors. `AGENTS.md` and
`architecture/tool.md` needed no change (they do not describe the re-export's platform scope).

## 7. Known limitations

- **No local Windows compile evidence is possible on this host.** `cargo check --target
  x86_64-pc-windows-msvc` fails inside `ring`'s C build before the workspace is reached
  (`WIN_EXIT=101`), because no MSVC toolchain exists here. The hosted lane is the only source.
- The probe lane being **green** is a result for the Windows roadmap, not this milestone's acceptance
  criterion. M001 required "compiles and reports"; it got both, and does not claim ownership of the
  Windows result.

## 8. Unresolved findings

None raised by this milestone.

## 9. Recommendation

**closed.** The acceptance property (a compiling Windows target, evidenced by two hosted lanes that
now run their tests) is met, and Linux/macOS behaviour is unchanged.
