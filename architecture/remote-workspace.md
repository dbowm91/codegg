# Local execution node (R003a)

`codegg node` is a Unix-only, local execution-node role with two modes:

- `codegg node --run [--socket ABSOLUTE_PATH]` serves a private local Unix socket.
- `codegg node --proxy [--socket ABSOLUTE_PATH] [--no-start]` bridges raw stdin/stdout bytes to the socket. Unless `--no-start` is set, a missing listener is started from the same installed `codegg` executable and the proxy waits for a bounded startup interval.

The default socket is `~/.codegg/node/node.sock`. The default data directory and node directory are created owner-only (`0700`); the socket is `0600`. An explicit socket path must be absolute, have no `..` component, and name a file under an existing same-UID `0700` parent directory. A symlinked socket, non-socket collision, live listener, or lock contention is refused. Proven stale socket files are removed. The listener is Unix-only: it uses Linux `SO_PEERCRED` or macOS `LOCAL_PEERCRED`, rejects an unverifiable or different-UID peer, and never opens TCP.

## Wire and lifecycle

The private JSON-RPC 2.0 wire is newline-delimited UTF-8 JSON, with a 1 MiB maximum frame. `initialize` accepts API version 1 and only the `lifecycle` capability. A successful connection may then call `attach`, `detach`, `health`, or `shutdown`. Invalid framing and parameters return typed errors; unknown capabilities and methods are refused. `attach` canonicalizes the workspace and optional working directory, constructs the canonical session tool registry for that root, and reports the count and requested isolation profile. Multiple roots may be attached; the coordinator, not the node, owns workspace arbitration.

The real registry factory is reused. The node passes `<node-dir>/scratch/` as the RunStore root instead of creating `<workspace>/.codegg/runs/`. This scratch is node-local disposable working state, not a session artifact store. Registry construction grants no new authority and performs no invocation.

## Isolation and authority boundary

Startup probes registered filesystem sandbox backends and validates the installation-owned sandbox-helper sibling. If no backend or helper is available, the node refuses with `isolation_not_obtained`, including the backend probe reasons. The attach response's isolation facts name the backend availability and validated helper; they do **not** claim a policy was applied to a process. R003a implements no `invoke` method, so per-process enforcement is not exercised and no tool is executed. A requested profile is retained separately from those observed facts.

The node holds no approval or policy decision, audit authorship, session, project, scheduler, or job authority. The registry is constructed only to bind the canonical root and report its actual size. `invoke`, cancellation, and tool dispatch belong to later milestones. Proxy death closes one connection but leaves the node serving; `shutdown` is graceful and bounded, and an idle listener exits after its timeout.

The socket and scratch live below the user-scoped `.codegg` tree and are an explicit sandbox deny root. A workspace process must not be able to replace the local node listener, send it lifecycle requests, or tamper with its disposable RunStore.
