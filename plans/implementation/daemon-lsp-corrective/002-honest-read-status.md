# Daemon LSP Corrective M002 — Honest Read Status

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/daemon-lsp-corrective-addendum.md#m002`
Applicable ADRs: ADR-0012, ADR-0056; the closed roadmap's invariant 3
Primary class: capability / correctness

## 1. Objective

Report a read's failure as what it was. A restart race, a timeout, an exhausted process
budget and a genuinely broken server must produce four distinguishable outcomes, and both
error folds must be total over their inputs.

## 2. Why this milestone is ready

M001 is its only hard dependency (the resolver unification consumes the derived mapping). D2
chooses the taxonomy shape; either answer is implementable inside this milestone.

## 3. Current implementation evidence

- `src/core/daemon_lsp.rs` defines `LspReadDenial` with seven variants
  (`IncoherentRequest`, `InvalidPath`, `OutsideWorkspace`, `SessionNotFound`,
  `ServiceUnavailable`, `AttachmentNotFound`, `ServerFailed`). None is retryable, none means
  cold, none means capacity.
- `read_operation_error` maps only `LspError::Unavailable(_)` to an unsupported **result** and
  everything else to `LspReadDenial::ServerFailed`. That folds `ServerRestarted` (a generation
  race the caller should retry), `RequestTimeout` (retryable), and
  `LiveProcessBudgetExhausted` (a capacity answer) into a hard failure.
- `crates/egglsp/src/error.rs` maps every unlisted `LspError` to
  `SharedInitErrorKind::Other`, and `into_lsp_error` maps `Other` to
  `InitializationCancelled`. A capability error that passes through the shared-init fanout is
  therefore reported as a cancellation.
- `resolve_warm_client` in `src/core/daemon_lsp.rs` resolves by `target.extension()` and
  `servers_for_extension`; launch resolves by language id. A definition that declares no
  extensions cannot match, so a `Dockerfile` read falls through to `Ambiguous` whenever two
  clients are warm.

## 4. Invariants that must not regress

1. Denial messages stay non-enumerable: `OutsideWorkspace`, `SessionNotFound` and
   `AttachmentNotFound` share one message and one code on purpose. Every new variant must
   name no project, principal, path or secret.
2. A capability the server never advertised stays an `Unsupported` **answer**, not a failure.
3. Reads never start a server. The `*_for_warm_client` entry points are the only path, and no
   arm may reach `get_or_create_client`.
4. `NotReady`, `Unsupported` and `Ambiguous` stay three different facts.

## 5. Scope

In: `LspReadDenial` variants and their message/code; `read_operation_error`; the
`SharedInitErrorKind` fold in `crates/egglsp/src/error.rs`; the resolver's target→server step.

Out: retry policy and backoff (the caller owns retries); admission defaults (recorded M006
policy); any new wire field beyond an additive DTO value if a new denial must cross the
protocol.

## 6. Required production changes

**Daemon (`src/core/daemon_lsp.rs`).** Extend `LspReadDenial` per D2 with the missing
outcomes — a retryable restart/timeout family and a capacity outcome — each with a distinct
`message()` and `code()` that obey invariant 1. Make `read_operation_error` a total match:
`Unavailable` → unsupported result; restart and timeout → retryable denial; budget → capacity;
`NotInitialized`/`ServerNotFound` → not-ready; genuine request failures keep `ServerFailed`.

**Resolver.** Replace the extension-only target step with the M001 mapping
(`detect_language` → `language_id_to_server_id`), keeping the extension check as the case for
targets whose language is unknown. Keep the explicit-`server_id` step first and unchanged: it
is how a caller resolves the remaining ambiguity.

**Errors (`crates/egglsp/src/error.rs`).** Give `Unavailable`, `ServerUnavailable` and
`ServerDegraded` explicit kinds (or one explicit not-ready kind) instead of falling into
`Other`; and stop mapping `Other` onto `InitializationCancelled` — an unrecognised error must
not claim to be a cancellation.

## 7. Ordered work packages

**A — the taxonomy.** Add the variants and their message/code pairs. Acceptance: a unit test
asserts the message and code of every variant, including that the three non-enumerable ones
remain identical.

**B — the read fold.** Make `read_operation_error` total and add one test per `LspError`
variant that can reach it. Acceptance: a `ServerRestarted` test produces the retryable denial,
not `ServerFailed`.

**C — the init fold.** Correct `error.rs` and add the same one-test-per-variant coverage.
Acceptance: an `Unavailable` error no longer becomes `InitializationCancelled`.

**D — the resolver.** Unify target resolution behind the M001 mapping. Acceptance: a
`Dockerfile` target resolves to the Dockerfile server when it is warm, and an unknown-language
target keeps the extension fallback.

## 8. Failure, cancellation, restart semantics

This milestone is entirely about those semantics; the load-bearing rule is that a retryable
outcome must be *safe to retry*. Confirm no new variant lets a caller retry a mutating read:
the preview reads are non-mutating by construction, and apply remains a separate request with
its own authorization.

## 9. Compatibility and migration

`LspReadDenial` is internal. If a new outcome crosses the protocol as a `LspReadStatus` value,
the change is additive and an older client keeps its current behaviour; record that in the
plan's closure evidence rather than assuming it.

## 10. Required tests

Focused: one test per denial variant; one per folded error variant in each of the two folds; a
resolver test for a target with no extension; a test that the three non-enumerable denials
still share one message. Integration: the root `core_daemon` family and the TUI read path.

## 11. Required verification commands

```bash
cargo test -p egglsp
cargo test -p codegg --lib core_daemon
cargo test -p codegg-tui --test tui_render
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/lsp.md` (the read-status section and the native read surface), plus the
`lsp-ide` skill if it enumerates statuses.

## 13. Acceptance criteria

1. Restart-race, timeout, capacity, cold and unsupported are five distinguishable outcomes.
2. Both folds are exhaustive matches, not wildcards.
3. A target with no extension resolves through its language.
4. Denial messages remain non-enumerable.
5. Focused tests and `scripts/verify.sh quick` pass.

## 14. Stop conditions

- A new outcome cannot be expressed without a protocol change — report before adding it.
- A retryable classification would let a caller re-send a mutating request — stop.
- The resolver unification changes which server answers a healthy read — report the diff.

## 15. Closure evidence required

The variant table with message and code; the per-variant test output; the resolver test; the
`core_daemon` and `tui_render` runs; `scripts/verify.sh quick`.

## 16. Handoff notes

The tempting shortcut is a `retryable: bool` on `ServerFailed`. It preserves the message
contract but loses the reason, and the reason is what a user needs ("starting" and "timed
out" suggest different actions). Prefer variants; if the owner chooses the flag, record why.