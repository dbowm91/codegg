# Maintainability and Quality Milestone 002 — Shared Primitives Consolidation

Status: implemented 2026-12-18 — closure `plans/closure/maintainability-quality-corrective/002-status.md`

Repository baseline: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde (review baseline 2026-12-18; original Goal 4 audit baseline cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467); worktree clean at review.

Source roadmap:

- plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-2--shared-primitives-consolidation

Long-term requirements:

- plans/000-long-term-specification.md#4-architectural-principles
- plans/000-long-term-specification.md#26-reliability-and-recovery
- plans/001-terminology-and-domain-model.md#17-review-checklist

Applicable ADRs:

- None proposed; preserve all existing policy and byte contracts.

Primary class: infrastructure

## 1. Objective

Consolidate three narrow repeated mechanics—capped exponential delay calculation, JSON object traversal for deterministic canonicalization, and the identical active MCP client notification DTO—without merging caller policies, changing serialized bytes, or expanding public protocol surface.

## 2. Why this milestone is ready

The audited implementations and current source have clearly bounded callers and existing behavior tests. Provider, LSP restart, CI watch, remote preflight, and ToolBroker each compute backoff independently; two canonicalizers intentionally encode keys differently; local and remote MCP clients have the same private Serialize-only JsonRpcNotification shape, whereas the IDE server copy derives Deserialize as well. Existing tests can pin each output. The proposed helper is limited to shared mechanics, not policy ownership.

## 3. Current implementation evidence

Backoff implementations are in src/agent/provider_turn.rs::backoff_cap/retry_delay, crates/egglsp/src/restart.rs::backoff_delay, src/scheduler/ci_watch.rs::advance_schedule, src/scheduler/eggwork.rs::preflight_with_wait, and src/tool/broker.rs::execute_with_retry. Their units, attempt indexing, jitter, deadlines, and retry admission differ. The attempt budget remains in codegg-providers/src/retry.rs. JSON canonicalizers are in src/context/mod.rs::canonicalize_json and src/permission/mod.rs::canonicalize_json; context renders keys through serde_json Value display, while the permission doom-loop key explicitly quotes keys for injectivity. src/mcp/local.rs and src/mcp/remote.rs each define the same private Serialize DTO; src/mcp/ide_server.rs has a different Serialize+Deserialize shape and is not assumed interchangeable.

## 4. Invariants that must not regress

- Retry budgets and nested RetryContext ownership remain in their current callers and codegg-providers.
- Provider full jitter, capped Retry-After handling, LSP policy initial/max and attempt indexing, CI deterministic jitter and attempt consumption, Eggwork deadlines/cancellation, and ToolBroker stable invocation/idempotency semantics remain unchanged.
- Canonicalized strings remain byte-for-byte identical for every JSON value, including keys containing separators or quotes; permission keys remain injective under their current encoding.
- Local/remote MCP notifications keep the exact JSON-RPC wire shape; IDE server DTO remains distinct unless its deserialize use is proven equivalent.
- Shared code must not acquire a dependency that callers do not need or re-resolve authority.

## 5. Scope

### In scope

- Extract the deterministic saturating exponential cap arithmetic used by the root-package backoff callers (`provider_turn`, `ci_watch`, `eggwork`, `broker`), keeping policy-specific jitter and floors in each caller. `egglsp::restart::backoff_delay` stays separate unless a dependency-neutral home is justified: `codegg-core` already depends on `egglsp`, so `egglsp` must not depend on `codegg-core`.
- Factor a canonical JSON object walker that accepts the current key-encoding rule and preserves output exactly.
- Share the active LocalClient/RemoteClient JsonRpcNotification structure through the existing MCP protocol module if privacy and serde behavior remain identical.
- Preserve and strengthen existing tests that pin schedule bounds and canonical output.

### Explicitly out of scope

- A universal retry policy, retry budget changes, jitter algorithm unification, caller-owned delay policy removal, or RetryContext redesign.
- Changing canonical output, hashing input, permission separators, or serialized protocol fields.
- Folding the IDE server DTO into the active notification DTO solely because field names match.
- Notification lease/state core, permission query API redesign, or unrelated allocations.

## 6. Required production changes

### Core/domain

Add a small reusable deterministic delay-cap helper in `codegg-core` for the root-package callers that already depend on it. The helper computes only bounded exponential growth; caller code retains its policy wrapper. Because `codegg-core` depends on `egglsp`, keep `egglsp::restart::backoff_delay` as an explicit separate implementation unless a dependency-neutral location is independently justified; do not add an `egglsp -> codegg-core` cycle.

### Storage and migrations

None.

### Protocol and DTOs

Factor the private active MCP notification DTO only if its visibility remains crate-local and local/remote serialized output is exactly equal. Do not alter the IDE server DTO or protocol negotiation.

### Runtime and concurrency

Each retry caller keeps its existing attempt numbering, saturating arithmetic, jitter placement, cancellation/deadline check, Retry-After processing, and retry-budget consumption. The common helper does not sleep or make admission decisions.

### Frontend or operator surface

None.

### Security and authorization

Preserve ToolBroker authority resolution and permission canonicalization semantics; no helper may bypass or recompute permissions.

### Documentation and static guards

Document the helper as policy-neutral. Add no new contract doc unless the shared API becomes an architectural authority; if that happens, stop and update architecture plus the matching skill together.

## 7. Ordered work packages

### Work package A — Pin existing behavior

Intent: establish equivalence before extraction.

Required changes: add deterministic table/fixture tests for delay caps and byte-for-byte canonical outputs; include nested objects, arrays, unusual keys, empty values, and the permission separator ambiguity case. Capture local/remote MCP JSON notification serialization.

Acceptance evidence: fixtures pass against the unshared implementations; existing test semantics are reviewed rather than weakened.

### Work package B — Extract pure shared mechanics

Intent: reduce duplicated implementation while leaving policy at callers.

Required changes: route each eligible backoff function through the cap helper; use one canonical walker parameterized by key formatting; replace clone-based key sorting with borrowed comparison when behavior is unchanged; share only the active identical MCP DTO.

Acceptance evidence: all caller-specific schedule, hash/key, and serialized-output fixtures remain unchanged; no caller policy fields or public surface are removed.

### Work package C — Verify dependency and boundary fit

Intent: ensure the helpers live in an existing shared dependency layer.

Required changes: confirm codegg-core can host the pure delay primitive without pulling UI/server dependencies; keep MCP protocol helper visibility crate-private; defer any helper whose dependency direction is not clean.

Acceptance evidence: boundary guard and crate checks pass; deferred extraction is documented rather than forced.

## 8. Failure, cancellation, restart, and contention semantics

Pure helpers do not own failure or restart. Callers continue to stop on cancellation/deadline, respect existing retry caps, and avoid replaying ambiguous non-idempotent effects. LSP restart attempt reservation remains the source of attempt order. CI persistence and Eggwork node targeting remain unchanged. If the helper changes a delay at a boundary value, the change is a regression.

## 9. Compatibility and migration

No schema migration. Keep existing public APIs and private DTO wire shape. The shared MCP type should not escape the crate. Changes to canonical strings require an explicit stop and a separate compatibility decision because those strings feed hashes or doom-loop keys.

## 10. Required tests

### Focused unit tests

Preserve and extend provider retry cap/jitter/Retry-After tests, LSP delay tests, CI scheduling tests, Eggwork backoff/deadline tests, ToolBroker retry tests, canonicalizer equivalence tests, and MCP notification serialization tests.

### Integration tests

Run relevant provider-turn, LSP scenario, scheduler, ToolBroker, and MCP client integration families for each modified caller.

### Restart and recovery tests

Ensure existing LSP restart counters and scheduler recovery tests remain green; no new restart model is introduced.

### Contention and cancellation tests

Keep provider/tool cancellation and remote preflight timeout tests; prove a shared arithmetic helper does not change when cancellation is observed.

### Security and negative tests

Permission canonicalization needs adversarial keys containing separator characters, backslashes, quotes, and nested objects; no collision or changed authority key is permitted.

### Migration and compatibility tests

No migration. Byte/payload fixtures are the compatibility tests for persisted canonical keys and MCP wire notifications.

## 11. Required verification commands

```bash
cargo test -p codegg-providers --lib
cargo test -p egglsp --test scenario_engine
cargo test -p codegg --lib
cargo test -p codegg --lib canonicalize_json
scripts/verify.sh scoped
```

Choose the repository test family names current at implementation time; the commands are future requirements and were not run during plan authoring.

## 12. Documentation updates

Update helper docs and in-code comments to define what is shared and what remains caller policy. Do not change architecture/provider retry budget ownership or MCP protocol docs unless the contract actually changes.

## 13. Acceptance criteria

- Every eligible caller that can depend on the shared helper uses the common cap primitive only where its existing function is mathematically equivalent; `egglsp::restart::backoff_delay` is either explicitly retained with the dependency-direction reason recorded or routed through an independently justified dependency-neutral helper.
- Existing jitter, floor, deadline, retry budget, side-effect, and cancellation behavior is unchanged.
- Canonical JSON outputs and hashes remain byte-identical for pinned fixtures.
- Local and remote MCP notification serialization remains identical; the IDE server DTO is not incorrectly unified.
- The shared layer passes boundary and focused tests without adding policy or protocol ownership.

## 14. Stop conditions

- Caller schedules cannot be preserved with one policy-neutral arithmetic primitive.
- Canonical outputs or hash keys differ, or permission key injectivity is uncertain.
- A shared MCP DTO changes serde defaults/omission or the IDE server needs deserialization.
- The proposed code location violates a crate boundary, requires a new authority, or would introduce a dependency cycle (`egglsp -> codegg-core`).
- Any verification requires widening into a separate subsystem roadmap.

## 15. Closure evidence required

Record caller-by-caller before/after delay tables, jitter and Retry-After evidence, deadline/cancellation and idempotency results, canonical output fixtures/hashes, MCP serialized payloads, dependency-boundary checks, all focused command results, and explicit confirmation that protocol and storage schemas did not change.

## 16. Handoff notes

Prefer the smallest pure helper; no generic retry framework. Do not reimplement provider policy in core. The review baseline is clean at `b8cb8e4d6`; revalidate the caller set at implementation-time HEAD and avoid unrelated files.

## Source verification

2026-12-17 — checked the five retry implementations and their distinct tests/policies, both JSON canonicalizers and key comments, RetryContext ownership, and all three MCP DTO definitions against current source. No Cargo, build, test, verify, or formatting command was run.

2026-12-18 — reviewed and promoted to `ready for handoff` at clean HEAD `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`: rechecked the five delay implementations, both `canonicalize_json` bodies and their key-encoding difference, the three `JsonRpcNotification` definitions, and the workspace dependency direction (`codegg-core` depends on `egglsp`, so the shared helper cannot be reached from `egglsp` without a cycle). Plan corrected to scope the shared helper to root-package callers and keep `egglsp::restart::backoff_delay` explicitly separate unless a dependency-neutral home is justified. No ADR required.
