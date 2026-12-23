# Workorder 9 Bug Hunt Milestone H002 — Provider and Context Robustness

Status: implemented

Repository baseline: `fef668d44`

Source roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h002--provider-and-context-robustness`

Long-term requirements:

- `plans/003-planning-process.md`

Applicable ADRs:

- None. The corrections preserve existing provider wire and context contracts.

Primary class: capability correctness

## 1. Objective

Fix `bugs.md` findings 4, 21, 22, 23 (`codegg-providers`) and 33, 34 (`eggcontext`).

## 2. Current implementation evidence

- `crates/codegg-providers/src/anthropic.rs`: the request URL is `format!("{}/v1/messages", self.base_url)` while `with_base_url` stores the operator string verbatim, so `https://proxy/v1` becomes `/v1/v1/messages` and a trailing slash doubles the slash (bug 4).
- `responses_api.rs`: SSE chunk bytes are decoded per chunk with `String::from_utf8_lossy`, corrupting multi-byte characters split across chunk edges (bug 21); `strip_prefix("data: ")` silently drops spec-legal `data:{...}` events (bug 22). `bedrock.rs` has the same mandatory-space `data: ` match.
- `discovery.rs`: `Option<i64>` cached values are cast with `as usize`, so a negative value becomes a huge context window (bug 23).
- `crates/eggcontext/src/lib.rs`: `TokenizerType::for_model` does not recognize the `o1` family its comment names (bug 33); tokenizer load failure becomes `.unwrap_or(0)` while `approximate` remains false (bug 34).

## 3. Invariants that must not regress

- Existing base URLs without a version prefix, with a version prefix, and with a trailing slash all reach the same correct endpoint; no new provider config key is added.
- SSE decoding remains incremental across arbitrary chunk boundaries and accepts both `data: ` and `data:`.
- Model metadata reads reject or clamp negative values rather than wrapping.
- Context estimates never report a failed tokenizer load as an exact zero count.

## 4. Scope

### In scope

- `crates/codegg-providers/src/anthropic.rs`, `responses_api.rs`, `bedrock.rs`, `discovery.rs` and their tests.
- `crates/eggcontext/src/lib.rs` and its tests.

### Explicitly out of scope

- Other providers' URL handling, new provider features, or tokenizer dependency upgrades.
- Changing model context semantics beyond recognizing the documented model families.

## 5. Required production changes

- `anthropic.rs`: normalize the base URL as the sibling OpenAI provider does, stripping a trailing slash and recognizing an existing `/v1` prefix; add a regression test for `https://proxy/v1`, trailing slash, and plain host.
- `responses_api.rs`: decode using accumulated bytes (or the shared `wire::SharedStreamDecoder`) so a split UTF-8 character becomes one character; parse `line.strip_prefix("data:")` and strip one optional leading space; add tests for split multi-byte chunks and `data:` without a space.
- `bedrock.rs`: use `strip_prefix("data:")` with optional space and a test for spec-legal `data:`.
- `discovery.rs`: replace lossy `as usize` casts with checked conversion that rejects or clamps negative values; test a negative cached row.
- `eggcontext/src/lib.rs`: add `o1` family detection to `for_model`; make tokenizer load failure produce an approximate fallback with `approximate=true` rather than an exact zero; add tests for `o1` models and a missing tokenizer asset.

## 6. Ordered work packages

### Work package A — Provider wire correctness

Fix strict URL constructor, incremental SSE decoding, optional SSE space, and negative stored metadata with regression tests.

### Work package B — Context accounting correctness

Fix `for_model` and tokenizer failure handling with tests.

### Work package C — Integration verification

Run focused crate tests and quick.

## 7. Failure, cancellation, restart, and contention semantics

All changes are local parsing or conversion; malformed stream bytes and negative stored rows fail closed or fall back. No background task or daemon restart is involved.

## 8. Compatibility and migration

No provider config or wire shape changes; no database migration. Context fallback is approximate and never claims exactness.

## 9. Security review

These paths consume untrusted network bytes and persisted integers; the fixes remove corruption, silent event drops, and wrapped sizes. No authorization or secret handling changes.

## 10. Required tests and verification commands

```bash
cargo test -p codegg-providers
cargo test -p eggcontext
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

## 11. Documentation updates

- `bugs.md` marks findings 4, 21, 22, 23, 33, and 34 fixed with evidence.
- Owning provider and context docs are corrected if they claim an exact count on failure or omit the accepted model family.

## 12. Acceptance criteria

Each bug is pinned by a regression test; focused crate tests and quick pass; no provider wire or context contract regresses.
