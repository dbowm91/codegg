# Remote Workspace Milestone R003a — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/remote-workspace/R003a-node-role-and-proxy.md`

Source subsystem roadmap:

- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` §7 (R003a)

Repository baseline reviewed: `fd8d6b9fe` (the tree R003a landed on)

Implementation commits:

- `4c60579e4` — `codegg node --run` / `--proxy`, `codegg-node-protocol`, fail-closed isolation preflight,
  the private socket and its deny-list row, and the proxy stdin fix

## 1. Executive finding

R003a is complete as an **infrastructure** milestone: it lands a local execution node and a stdio proxy
and it claims no execution, because `invoke` is R005. The plan's one design gate — whether the real
tool registry could be constructed at the node's scratch root without duplicating tool construction —
was **not** hit. `ToolRegistry`'s single authoritative constructor already accepts a run store, and the
session factory hard-coded the workspace path there; one optional run-store root now lets the node
select `<node-dir>/scratch/` while leaving the production construction sequence intact.

The milestone also found and fixed a real defect that its own process test had been mis-reporting as
bookkeeping: `tokio::io::stdin()` performs a blocking read that is not cancellation-safe, so a
`select!` arm holding it kept the runtime alive after the forwarding future was dropped. The daemon
closed, the proxy stayed, and its stdout never reached EOF. The proxy now reads stdin on a detached OS
thread and forwards through a bounded channel.

## 2. Requirement-to-evidence matrix

| Requirement (plan §13) | Evidence | Result |
|---|---|---|
| `codegg node --run` serves a Unix socket | `src/node/unix.rs`; `root_execution_node` test group | met |
| `codegg node --proxy` bridges stdio and starts the daemon when absent | real forked `--run` + `--proxy` over pipes in `crates/codegg-cli/tests/node.rs` | met |
| A types-only protocol crate with bounded framing | `crates/codegg-node-protocol`, 5 framing tests (round trip, over-long line, invalid JSON, partial line at EOF) | met |
| The real registry, not a duplicate | factory gains one optional run-store root; `invoke` absent | met |
| Isolation fails closed and is reported truthfully | backend probe + strict sibling helper check, typed refusal per reason | met |
| The socket is private | directory 0700, socket 0600, peer uid a mandatory accept check | met |
| The socket is denied to the sandbox | explicit deny row plus an exact-match regression test | met |
| Two proxies on one daemon; proxy death leaves the daemon serving | real-process test | met |
| A stale socket is recovered after SIGKILL | real-process test | met |
| Daemon death turns a request into a typed `remote_lost` | typed refusal on an absent socket with `--no-start` | met |
| Same-UID peer accepted | live, in the lifecycle test | met |
| Different-UID peer refused | synthetic unit coverage only | **partially met** — see §10 |

## 3. Production implementation evidence

`src/node/unix.rs` holds the listener, the per-connection initialization, the canonical attach-root
check, the preflight and helper checks, the peer-credential check through the project's existing safe
`nix` wrappers, the lock, the stale-socket recovery, and the bounded JSONL lifecycle. `src/node/mod.rs`
exposes the lifecycle only. `crates/codegg-cli/src/main.rs` gains the role flags, with clear-the-input
validation that rejects `--run --no-start`. `crates/codegg-sandbox/src/policy.rs` carries the socket
deny row. `docs/execution-ownership.toml` and `docs/writer-disposition.toml` carry the process and
writer entries; `scripts/check_writer_disposition.py`'s `PROCESS_SURFACE_FILES` names the launcher.

`architecture/remote-workspace.md` and `docs/remote-workspace.md` document the lifecycle-only contract
and distinguish the backend/helper **preflight** from per-process enforcement, which this milestone does
not exercise.

## 4. Verification executed

Locally, on `darwin` (macOS), in this worktree:

- 10 node unit tests, 5 protocol tests, and the CLI lifecycle integration — all pass.
- The real-process lifecycle test exercised handshake, attach/detach, two concurrent proxies, proxy
  death with the daemon still serving, a SIGKILL leaving a stale socket that auto-start recovered, and
  graceful shutdown reaching proxy stdout EOF and process exit. The run recorded Seatbelt as the
  obtained backend, the validated helper path, the node scratch path, 0700/0600 modes, and 65 registry
  tools.
- `cargo check --workspace --all-targets` — clean (pre-existing manifest warnings only).
- `scripts/verify.sh quick` — passed at `4c60579e4`.
- `python3 scripts/{check_execution_ownership,check_writer_disposition,check_daemon_cwd_usage,check_test_ownership}.py` — pass.

**Not run:** hosted CI, the Windows qualification lane, and any run of a *second* release of the node.
Nothing in this closure is hosted evidence.

## 5. Invariant review

- **Lifecycle only.** No `invoke`, no `cancel`, no tool call crosses the wire. The registry is built and
  never used, which is why the closure claims no execution.
- **Fail closed.** A missing backend or a missing sibling helper refuses before the socket is bound; the
  refusal is typed and carries the probe reason.
- **Private by construction.** The socket parent is created 0700 without a broad `~/.codegg` grant, the
  socket is 0600, and the peer uid is checked on accept rather than trusted from the path.
- **Byte-transparent proxy.** Daemon EOF closes the proxy; the proxy synthesises no response.
  `remote_lost` is the typed error for a *request* that meets a dead daemon, which the stale-socket path
  covers. The plan required exactly this shape.

## 6. Failure and recovery review

Covered by the real-process test: daemon crash (stale socket recovered, next request typed), proxy death
(daemon keeps serving, the next proxy is a new attach), repeated attach/detach, lock contention, and
bounded idle shutdown. The proxy stdin change is the fix for the one failure this milestone actually
observed live.

## 7. Migration and compatibility review

No storage change, no migration, no version bump. The node is a new binary role and a new types-only
crate; an existing installation is unaffected until `codegg node` is invoked.

## 8. Security review

- The new process surface is declared in both manifests and named in the disposition guard's launcher
  list, so a new launcher cannot appear silently.
- The socket deny row is exact-match and regression-tested, so a widened pattern cannot pass unnoticed.
- The node directory is not granted as a general scratch root; the registry's run store is the only
  node-local path it writes.
- The peer uid check is the mitigation that makes a per-user socket directory meaningful; it is a
  printed-credential check (`SO_PEERCRED`-equivalent), not path trust.

## 9. Documentation and operations

`architecture/remote-workspace.md` (new), `docs/remote-workspace.md`, `docs/execution-ownership.toml`,
`docs/writer-disposition.toml`, `docs/test-ownership.toml`, `.github/workflows/ci.yml`,
`scripts/verify.sh`. The operator-facing statement is explicit that v1 requires a hand-installed node,
because `RELEASING.md` records no automated release pipeline.

## 10. Unresolved findings

1. **Mismatched-UID rejection is synthetic only.** The live lifecycle test runs both ends as the same
   user. Producing a second uid on this host would need a privilege the worktree does not hold, so the
   refusal path is unit-tested rather than observed. Severity: low — the check is a printed credential,
   not a heuristic.
2. **No hosted evidence.** The milestone passed `quick` locally on macOS only. The Windows path has no
   registered isolation backend and therefore refuses by construction, but that refusal has not been
   exercised by a Windows lane.

## 11. Roadmap disposition

R003a is closed. R003 becomes eligible: it needs R001, R002 **and** R003a, and all three now have closure
records — R002 conditionally, on its two live-host criteria, which are R002's own and do not gate R003.
R005 remains the first milestone with a user-visible capability, and this closure claims none.

## 12. Registry updates

- Roadmap §12: R003a `active` → `closed`.
- `plans/registry.md`: the R003a row moves from the dependency-ready table to *Recently closed or
  conditionally closed work*; the remote subsystem row records R001 closed, R002 conditionally closed,
  R003a closed, and R003 eligible.