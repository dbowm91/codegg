# Legibility and Agent-Context Milestone Q003 — One Implementation of One Behaviour

Status: implemented
Repository baseline: `d32161e87`

Source roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
Long-term requirements: `plans/000-long-term-specification.md` §4.2
Applicable ADRs: none. No authority, protocol or storage boundary moves; every change is a deletion or an extraction behind an existing signature.
Primary class: polish

## 1. Objective

Each routine the audit found written more than once has one definition, and the two functions that no caller reaches are gone. No public behaviour changes.

The TUI is deliberately out of scope: `crates/codegg-tui` is Q002's, so the two milestones can run in parallel without touching one file twice.

## 2. Why this milestone is ready

Independent. Every candidate is a pure function of its arguments with a single caller-facing contract, and the shared home already exists in `codegg-core` for the two that move. The dead code is confirmed caller-free by a workspace search that returns the definition alone.

## 3. Current implementation evidence

Verified on the baseline:

- **`canonicalize_json`** is defined four times over identical input: `src/context/block_builder.rs:17`, `src/context/tool_hash.rs:206`, `src/mcp/mod.rs:1045`, `src/permission/mod.rs:2803`. Fourteen call sites across `src/`.
- **`canonicalize_existing_prefix`** is defined twice, including the longest-existing-prefix loop and tail re-append: `src/tool/writer_fence.rs:448` and `crates/codegg-core/src/checkout_reservation.rs:359`. Two near-variants exist in `src/git_publication/publisher.rs` and `crates/codegg-core/src/workspace.rs`; they are inspected, not assumed.
- **Exponential backoff** is implemented twice with different caps and different inputs: `src/agent/provider_turn.rs:675` (`backoff_cap`, shift capped at 5, Retry-After raises the floor) and `crates/egglsp/src/restart.rs:553` (`backoff_delay`, policy-driven initial and max).
- **Two functions have no caller**: `auto_compact_async_cancellable` (`src/context/compaction.rs`, whose own doc says it is no longer the normal path) and `_keep_recovered_import` (`src/tool/job.rs`, whose body is only `size_of::<RecoveredJobTerminal>()`). A workspace search for each returns the definition alone. One field is also dead: `ProfileRunner.config` (`crates/eggsentry/src/profile.rs`) is never read on any profile arm.
- **`Result<T, String>` appears 240 times in `src/`.** This is an occurrence count, not a defect count: a string error is legitimate at a tool or CLI boundary. The defect is the library-internal case where a caller must match on the message.
- **Four `&Vec<T>` parameters**: `src/mcp/mod.rs:684`, `src/search_backend/framing.rs:130` and `:168`, `src/scheduler/eggwork.rs:359`.
- **Two daemon handlers are too long to read**: `handle_chat_request` (`src/core/daemon.rs:2012`, one arm per chat variant) and `handle_chat_action_submit` (`src/core/daemon.rs:3017`).

## 4. Invariants that must not regress

- **`canonicalize_json` is a determinism boundary.** Two call sites hash its output and one compares hashes across a restart. The single implementation must be byte-identical to all four current ones on the same input; the test is a table of JSON values including key order, floats and unicode escapes, run against the old and new functions before the old ones are deleted.
- **The two backoffs are not the same policy.** Unifying them must not change either's schedule: the provider path must keep its cap of 5 and its Retry-After floor, and the LSP path must keep its policy-driven initial and max. The helper takes policy as arguments; it does not pick one.
- **`canonicalize_existing_prefix` is a fence input.** Both callers use it to admit a path for a write; the unified function must keep the longest-existing-prefix semantics exactly, or a fence admits a path it used to refuse.
- **No error type is replaced at a boundary.** Where a tool already answers a model with a message, it keeps answering with a message.
- **The daemon handlers keep their authority.** Splitting a match into per-variant helpers moves code, not admission, and every guard on the daemon's command and tool surfaces stays green.

## 5. Scope

**In:** the four `canonicalize_json` definitions, the two `canonicalize_existing_prefix` definitions (and the two near-variants if they are the same behaviour), the two backoffs, the three dead items, the four `&Vec` parameters, the library-internal `Result<T, String>` cases, and the two daemon handlers.

**Out:** `crates/codegg-tui` (Q002), `apps/desktop`, any change to a public signature that a frontend or a plugin calls, any new error enum, and any function that is long because it is a table rather than a procedure.

## 6. Required production changes

### 6.1 Dead items

Delete `auto_compact_async_cancellable` and its doc, `_keep_recovered_import`, and `ProfileRunner.config` — or, for the field, thread `max_bytes` into the report limits so the stored config is consumed. Prefer deletion: a field kept for a future reader is the same defect with a longer life.

### 6.2 `canonicalize_json`

Move one copy to `codegg-core` as `pub(crate)` (or public if the crate boundary requires it), delete the other three, and replace the calls. The test in §4 lands **before** the deletion, so "identical output" is a measurement rather than a claim.

### 6.3 `canonicalize_existing_prefix`

One function in `codegg-core` beside the checkout reservation path logic; both fences call it. Inspect the two near-variants and record one of: same behaviour (delete), different behaviour (keep, with a comment saying what differs and why), or a bug (report, do not silently merge).

### 6.4 Backoff

One `retry::backoff(attempt, initial, max, hint)` helper with the two policies expressed as arguments. Both sites keep their constants and their tests. If the LSP path cannot be expressed without changing its schedule, leave it alone and record why.

### 6.5 `&Vec<T>` → `&[T]`

Four signatures. Mechanical; the call sites are unchanged because a `&Vec` coerces.

### 6.6 `Result<T, String>`

Classify before changing. Report the 240 occurrences grouped by (a) tool/CLI boundary — keep, (b) library-internal where a caller matches on the message — convert to the typed error that already exists for that module, (c) test-only — leave. Only (b) changes, and the plan's closure record states the count in each group. No new error enum is introduced: if a module has no typed error, it stays in group (a).

### 6.7 The two daemon handlers

Split each along the branches it already names — one helper per chat variant, one per action variant — with no change to the request flow. The test family for the daemon's command surface is the acceptance property.

## 7. Ordered work packages

1. **W1 — dead items.** Smallest, independent, and it removes three `#[allow(dead_code)]` sites the Q001 ratchet reads.
2. **W2 — `canonicalize_json`**, test first.
3. **W3 — `canonicalize_existing_prefix`**, with the near-variant disposition.
4. **W4 — backoff.**
5. **W5 — `&Vec`.**
6. **W6 — `Result<T, String>` classification**, report then convert.
7. **W7 — the two handlers.**

## 8. Failure, cancellation, restart, contention semantics

No change. The canonicalisation and backoff functions are pure; the fence function is called before a write, not during one; the daemon split moves arms without changing when a lock is taken or released. If a split would move a lock acquisition across an await, stop — that is a concurrency change wearing a legibility change's clothes.

## 9. Compatibility and migration

No wire, storage or config change. `canonicalize_json` and `canonicalize_existing_prefix` move between crates, which is an internal dependency edge: confirm it against `scripts/check-core-boundary.sh` — `codegg-core` may not gain a TUI, server or plugin dependency, and this milestone adds none.

## 10. Required tests

- **`canonicalize_json`:** a table-driven identity test over key order, nested objects, floats, unicode escapes and empty input, asserting the new function equals the recorded output of each old one before deletion.
- **`canonicalize_existing_prefix`:** the existing fence tests must pass unchanged; add one case per difference found in the near-variants.
- **Backoff:** each site keeps its current tests; add one test per policy proving the cap and the floor.
- **Dead items:** the build is the test. Record the search that found no caller.
- **Handlers:** the existing daemon test family; no new test unless a split exposes an untested branch, in which case add the branch test rather than a handler-shaped test.

## 11. Required verification commands

```bash
cargo test -p codegg-core
cargo test -p egglsp
cargo test -p codegg --lib
python3 scripts/check_core_boundary.py 2>/dev/null || ./scripts/check-core-boundary.sh
python3 scripts/audit_legibility.py --check
scripts/verify.sh quick
scripts/verify.sh full
```

## 12. Documentation updates

- The `architecture/` document that owns each moved function keeps its description; only the path in it changes.
- No skill is edited here. Q007 owns the skills; if a skill cites a moved path, this milestone corrects that one line and says so.

## 13. Acceptance criteria

1. One definition each of `canonicalize_json` and `canonicalize_existing_prefix`, and the near-variants either deleted or recorded with a stated difference.
2. One backoff implementation with both policies expressed as arguments and both schedules unchanged.
3. The three dead items are gone; `#[allow(dead_code)]` count has fallen by three or more.
4. Zero `&Vec<T>` parameters in `src/`.
5. `Result<T, String>` occurrences in group (b) are converted, and the closure record states the three group counts.
6. Both daemon handlers are under 300 lines, with behaviour unchanged.
7. `verify.sh full` passes.

## 14. Stop conditions

- If the four `canonicalize_json` bodies are **not** byte-identical, stop: they are not one behaviour, and the difference is the finding.
- If unifying the backoffs would change either schedule, stop at §6.4's fallback (leave both, record why).
- If `codegg-core` cannot host a helper without a new dependency edge, stop: the boundary is the invariant.
- If splitting a handler would move a lock, a channel send or an authority check across an await, stop.

## 15. Closure evidence required

The identity test output, the caller-free searches, the `#[allow(dead_code)]` and `&Vec` counts before and after, the `Result<T, String>` classification table, the handler line counts, and the full-sweep exit status.
