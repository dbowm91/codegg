# Daemon LSP Corrective M003 — Single Service Identity

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/daemon-lsp-corrective-addendum.md#m003`
Applicable ADRs: ADR-0010 (shared client), ADR-0056
Primary class: infrastructure

## 1. Objective

No production path constructs an `LspService` of its own when a daemon-owned service was
intended. A turn or registry with no threaded service refuses the LSP tools instead of
silently acquiring an empty-config authority with its own process pool.

## 2. Why this milestone is ready

No hard dependency. The correct behaviour already exists one branch away — the constrained
profile registers a `DisabledTool` with a reason — so this milestone generalises an existing
decision rather than inventing one. D3 chooses refuse-vs-document; refuse is the recommended
reading of the closed roadmap's invariant 1.

## 3. Current implementation evidence

- `src/tool/mod.rs` threads one service into both `lsp` and `lsp_read`, with an explicit
  comment that the two must observe identical server state.
- When the profile requires containment and no matching M004 scope exists, the registry
  registers `DisabledTool` for both names with the reason "LSP process isolation is
  unavailable for constrained profiles". That is the intended refusal.
- In the else branch, `options.lsp_service.unwrap_or_else(...)` constructs
  `LspService::new_arc(config_lsp_to_egglsp(LspConfig::default()))`. `LspConfig::default()` is
  `Rules(HashMap::new())`, so the substitute service has no rules, no shared state, and its own
  process pool.
- Precedent already exists for making an unattached constructor hard to reach:
  `LspService::new` is `pub(crate)` and documented as test-only precisely so production
  callers cannot create an un-supervised service.
- Runtime ownership differs by mode and is correct as designed: the daemon owns one service;
  the standalone/stdio TUI builds a local one only when `!is_socket_mode`, and stdio runs its
  core as a separate process; constrained Linux turns get a per-turn
  `M004LspServiceScope`. The defect is not those splits — it is the *silent* substitution inside
  a daemon-connected turn.

## 4. Invariants that must not regress

1. A constrained turn never receives the daemon-wide FullHost client map.
2. The constrained and unconstrained branches both end with the tools either bound to a
   verified service or refusing with a reason. Neither may end with an unbound tool.
3. Standalone mode retains its documented local behaviour; this milestone does not delete it.
4. `lsp` and `lsp_read` always share one service identity within a turn.

## 5. Scope

In: the unconstrained fallback in `src/tool/mod.rs`; an audit of every `LspService::new_arc`
construction site; a guard that keeps unattached construction out of production code; the
runtime/service matrix in `architecture/lsp.md`.

Out: changing which runtime owns which service (recorded and correct); the daemon's own
construction; admission policy.

## 6. Required production changes

**Registry (`src/tool/mod.rs`).** Replace the fallback with the same `DisabledTool` shape the
constrained branch uses, with a reason that names the actual fact ("LSP service is not
attached to this turn"). Per D3, if the owner prefers to keep the local service, the
substitution must be logged and documented as a second authority — but the recommendation is
refusal, because a silent second authority is exactly what the closed roadmap forbids.

**Constructor (`crates/egglsp/src/service.rs`).** Follow the `new`/`new_arc` precedent: give
unattached construction a name that says so and confine it, so a future caller cannot repeat
the fallback by accident. Do not change `new_arc`'s behaviour for the daemon's own paths.

**Guard.** Either a `scripts/check_*` rule or a compile-time shape: production code may
construct a service only through the daemon's configured constructor, and `#[cfg(test)]` code
may use the unattached one.

## 7. Ordered work packages

**A — the fallback.** Replace it; run the registry construction tests. Acceptance: a registry
built without a service reports both LSP tools disabled with a reason.

**B — the site audit.** Enumerate every `LspService::new_arc` call site and classify it
daemon, frontend-local-by-design, or test. Acceptance: the classification is recorded with
counts, and any site that is none of the three is reported.

**C — the guard.** Add the rule and its `--self-test` if it is a script (the repository's
guards carry one). Acceptance: injecting the fallback makes the guard fail.

**D — the matrix.** Document, in `architecture/lsp.md`, which runtime mode shares which
service and why stdio and constrained turns differ. Acceptance: the section states the rule
once, without restating the milestone list.

## 8. Failure, cancellation, restart semantics

A turn with no threaded service now fails closed. The tool result must name the fact, not
imply the server crashed: `DisabledTool` already carries a reason, and the reason is what the
model sees.

## 9. Compatibility and migration

No config or protocol change. A user who relied on the fallback to get *some* LSP in a
daemon-connected turn will see a disabled tool instead; that is the intended correction and
belongs in the docs change, not in a compatibility shim.

## 10. Required tests

A registry-construction test for each of: unconstrained with a service (bound), unconstrained
without a service (refused), constrained with a matching M004 scope (bound), constrained
without one (refused). The last already exists; the first three are the new coverage. Plus the
guard's injected-defect run.

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::
scripts/check_writer_disposition.py --self-test   # if a launcher disposition changes
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/lsp.md` (service ownership matrix), `architecture/tool.md` if it documents the
`lsp` registration branches, and the audit record in `agentfindings.md`.

## 13. Acceptance criteria

1. No production path constructs an LSP service from an empty config.
2. The four construction cases have four tests.
3. The guard fails on an injected fallback.
4. The runtime matrix is documented once.
5. `scripts/verify.sh quick` passes.

## 14. Stop conditions

- A legitimate non-daemon consumer needs its own service and is not in the recorded matrix —
  report instead of widening the exception.
- The guard cannot distinguish test from production construction without a cfg change the
  repository does not already use — report; do not add a runtime flag as a substitute.

## 15. Closure evidence required

The construction-site classification with counts; the four registry tests; the guard's
self-test; `scripts/verify.sh quick`.

## 16. Handoff notes

`src/core/runtime_deps.rs` constructs `LspConfig::Disabled(false)` in one place. Read it before
changing constructor names: `Disabled(false)` means "not disabled", not "disabled", and a
rename that reads like the opposite is a trap for the next reader.