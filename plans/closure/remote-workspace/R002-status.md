# Remote Workspace Milestone R002 — Closure Status

Status: conditionally closed

Source implementation plan:

- `plans/implementation/remote-workspace/R002-ssh-connection-manager.md`

Source subsystem roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 (R002)

Repository baseline reviewed: `77f32ebed` (the plan's baseline); implementation landed on
`feat/auto-20261128-eff72923`

Implementation commits:

- `c1a8a79a7` — ssh transport foundation, trust store and probe (R002)
- `6c288a1e8` — register the `remote_workspace` test target and re-measure the integration count
- `3423a298e` — bank the comment budget for the line

## 1. Executive finding

The transport foundation is complete and its invariants are enforced by two static guards: no
`accept-new` outside the confirmed trust verb, no permissive host-key option on any daemon channel,
one `ControlMaster` per host, an own process group with an overall deadline, and no credential
material in a type, a log line or an audit record. **The condition is live-host evidence**: every
deterministic test uses a fake `ssh` executable, and the plan's criteria 1 and 5 name behaviour on a
real host that this environment did not exercise.

## 2. Requirement-to-evidence matrix

| Plan §13 criterion | Evidence | Result |
|---|---|---|
| 1. `remote probe` prints the measured fact set, and every failure is a typed code with an actionable message | The one fixed stdin-fed script, its parser and the taxonomy are covered by 24 library tests and 2 integration tests; the shape and every refusal are asserted. **A real host's fact set was not printed** | partial — condition |
| 2. An absent host refuses with `unknown_host_key` and prints an unauthenticated fingerprint; `trust` records it only after an explicit confirmation | `trust_after_confirmation` refuses a declined answer without touching trust state, validates the CodeGG store's mode, runs the single `AcceptNew` invocation, and re-validates; the test asserts one entry, idempotent repeats and the decline path | met |
| 3. A changed host key refuses and has no override path | The strict policy is the only non-trust mapping; the taxonomy carries a distinct changed-key code and no option grants an override | met |
| 4. The child's argv contains every pin and no permissive option | The argv test asserts `BatchMode=yes`, `StrictHostKeyChecking=yes`, explicit `UserKnownHostsFile`, `GlobalKnownHostsFile=/dev/null`, `PermitLocalCommand=no`, `ForwardAgent=no`, `ForwardX11=no`, `ControlMaster`/`ControlPath`/`ControlPersist`, `ConnectTimeout`, `ServerAlive*`, `RequestTTY=no`, `ClearAllForwardings=yes`, password and kbd-interactive refusal — and the **absence** of `accept-new` and `StrictHostKeyChecking=no` | met |
| 5. Cancelling a forking remote command leaves no surviving process on the host | The local process-group cancellation test proves the group is killed and no local orphan survives; the on-host forked survivor was **not** measured | partial — condition |
| 6. Both static guards fail when the new spawn site's declaration is removed | `check_writer_disposition.py` passes, and `check_remote_trust_policy.py`'s self-test rejects a non-trust `accept-new` injection and a pre-confirmation call, while ordinary prose is not mistaken for a policy token | met |
| 7. Nothing is persisted except the trust entry, and no workspace can be registered | No storage, no migration, no host table, no `CoreRequest` variant; the only durable footprint is `<data-dir>/remote/known_hosts` | met |

## 3. Production implementation evidence

- `src/remote/mod.rs` — the host descriptor and the typed taxonomy.
- `src/remote/launcher.rs` — argv construction with fallible, quoted option paths, the process
  group, the overall deadline, capped output readers, `/bin/sh -s` stdin scripts, the ControlMaster
  path and the strict/trust policy mapping.
- `src/remote/trust.rs` — the store validator, the system-store variant, the single writer path and
  the terminal refusal.
- `src/remote/probe.rs` — the fixed script and its parser.
- `crates/codegg-cli/src/main.rs` — `codegg remote probe|trust`.
- `scripts/check_remote_trust_policy.py` — the policy guard and its self-test, wired into
  `scripts/verify.sh quick`.
- `docs/remote-workspace.md` — how to trust a host, what the two config sources mean, what the probe
  reports.

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg --lib remote::` | 24 passed |
| `cargo test -p codegg --test remote_workspace` | 2 passed |
| `cargo check --workspace --all-targets` | clean |
| `python3 scripts/check_remote_trust_policy.py` | passed |
| `python3 scripts/check_remote_trust_policy.py --self-test` | passed |
| `python3 scripts/check_execution_ownership.py` | passed |
| `python3 scripts/check_writer_disposition.py` | passed |
| `python3 scripts/check_daemon_cwd_usage.py` | passed |
| `scripts/verify.sh quick` | `Quick verification passed.` |

Not run: any invocation against a real host. `ssh`, `sshd` and `ssh-keygen` are installed on this
machine, but no loopback sshd fixture was brought up, so no live fact set and no on-host survivor
check exists. This is the whole of the condition below.

## 5. Invariant review

- **No automatic trust.** `HostKeyPolicy::AcceptNew` is reachable only from `trust_connection`, and
  the guard fails if any other file contains the token or if the call precedes the confirmation.
- **No TTY wait.** Every daemon channel is `BatchMode=yes`; a host needing interaction is a typed
  refusal.
- **No credential copies.** The descriptor holds a reference; the launcher passes it to `ssh` and
  logs neither it nor anything derived from it.
- **No unbounded wait.** Deadline plus process group, and capped readers on both pipes.
- **No local path authority.** The probe runs one fixed script on stdin; no user value reaches a
  shell.

## 6. Failure and recovery review

A dropped link exits the child and returns a typed transport failure; nothing durable changed, so a
retry is a fresh attempt. Cancellation kills the process group and then reaps. Raw stderr is mapped
to a bounded code and never reaches a user-facing message or a record.

## 7. Migration and compatibility review

None. No storage, no migration, no protocol variant, no new dependency. The trust store's format is
OpenSSH's, owned by the `ssh` binary.

## 8. Security review

The trust verb is the only writer, it displays the `ssh-keyscan` fingerprint labelled
unauthenticated, and it refuses without a terminal. `GlobalKnownHostsFile` is pinned to `/dev/null`
so a system-wide entry cannot silently satisfy the daemon. A changed key refuses with no override.
The child's environment is cleared and rebuilt, so no inherited variable can change the resolved
host-key policy.

## 9. Documentation and operations

`docs/remote-workspace.md` covers trust, the two config sources and the probe's report.
`architecture/remote-workspace.md` is R003a's document and is not created here.

## 10. Unresolved findings

- **Condition (not a defect) — live-host evidence is absent.** Criterion 1's measured fact set and
  criterion 5's on-host forked survivor need a reachable host. The future evidence is exact: run
  `codegg remote probe` against a loopback sshd with a known key, record the printed facts, and run
  a backgrounded long sleep on that host, cancel the child, and show no surviving process.
  **Risk if never obtained**: the parser and taxonomy are proven against recorded samples, not
  against a live distribution's actual output.
- **Low — the trust guard's confirmation-ordering check is source-order based.** It asserts the
  confirmation text precedes the trust call in `trust.rs`, which is a structural proxy for the
  behavioural test the suite also has. It would be stronger as a call-graph check if the guard ever
  grows one.

## 11. Roadmap disposition

R002 is conditionally closed. R001 closed; R003a is in flight. R003 remains the first milestone that
needs all three, and R005 remains the first with a user-visible capability.

## 12. Registry updates

- Remote-workspace row: R001 **closed**, R002 **conditionally closed** (this record), R003a in
  flight.
- No downstream plan is unblocked by this closure: R003 also needs R001 and R003a, and R003a is not
  closed.
