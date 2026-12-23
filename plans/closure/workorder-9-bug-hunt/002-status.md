# Workorder 9 Bug Hunt Milestone H002 — Closure Status

Status: **closed** (2026-12-23)

Source implementation plan:

- `plans/implementation/workorder-9-bug-hunt/002-provider-and-context-robustness.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md#milestone-h002--provider-and-context-robustness`

Repository baseline reviewed: `fef668d44` (the worktree carries the Workorder 9 Goal 4 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 4 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

H002 is complete. All six assigned findings are fixed with regression coverage: Anthropic base URL normalization (4), incremental UTF-8-safe SSE decoding and optional data space in `responses_api` and `bedrock` (21, 22), checked cached integer conversion in model discovery (23), the `o1` model family and approximate failure fallback in `eggcontext` (33, 34). Focused provider and context suites pass with no unresolved high or medium finding.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Anthropic base URLs with `/v1`, a trailing slash or a plain host reach one messages endpoint (4) | `AnthropicProvider::with_base_url` calls `normalize_base_url`; `base_url_normalization_builds_one_messages_version_path` | pass | `https://proxy/v1`, `https://proxy/` and `https://proxy` all produce `https://proxy/v1/messages` |
| SSE bytes split across chunks decode as one UTF-8 character (21) | `responses_api` accumulates a byte buffer, `take_sse_event` finds the event terminator and parses only complete event blocks; `responses_sse_buffer_preserves_utf8_across_chunks` | pass | Split `caf\xc3` / `\xa9` produces `café` |
| Spec-legal `data:` without a space is accepted (22) | `parse_sse_data` and the bedrock parser strip `data:` then one optional space; `responses_sse_data_accepts_optional_single_space`, `bedrock_sse_data_accepts_no_space_after_colon` | pass | Two spaces preserve one leading space in the payload |
| Negative cached model limits do not wrap (23) | `discovery` uses `usize::try_from` with existing defaults; `negative_cached_model_limits_do_not_wrap` | pass | `-1` context falls back to 128,000 and `-2` max output becomes `None` |
| `o1` models use the `o200k_base` tokenizer (33) | `TokenizerType::for_model` recognizes the `o1` family; `tokenizer_for_model_o1_family` | pass | Covers `o1`, `o1-mini` and `o1-preview` |
| Tokenizer load failure reports an approximate count rather than exact zero (34) | `estimate_from_base_tokens` returns `approximate: true` on a missing or fallback encoding; `missing_tokenizer_uses_an_approximate_fallback`, `secondary_encoding_fallback_is_approximate` | pass | Doc comments now state heuristic or fallback counts are approximate |
| Focused tests and guards | §4 | pass | 402 provider, 24 context |

## 3. Production implementation evidence

- `crates/codegg-providers/src/anthropic.rs`: `normalize_base_url` trims a trailing slash and strips an existing `/v1` suffix before storing the base URL, so the request builder adds exactly one `/v1/messages` path.
- `crates/codegg-providers/src/responses_api.rs`: the stream loop accumulates raw bytes; `take_sse_event` extracts a complete event block at the first `\n\n` and `parse_sse_data` strips `data:` plus one optional leading space. Split multi-byte UTF-8 characters survive until the full event arrives.
- `crates/codegg-providers/src/bedrock.rs`: SSE parsing strips `data:` and one optional space, accepting both `data:` and `data: `.
- `crates/codegg-providers/src/discovery.rs`: cached `context_window` and `max_output_tokens` convert through `usize::try_from`; a negative value falls back to the existing default or `None` instead of wrapping.
- `crates/eggcontext/src/lib.rs`: `TokenizerType::for_model` matches the `o1` family to `O200kBase`; token estimates carry whether a fallback encoding was used and `approximate` is true when the encoding asset is unavailable or heuristic.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-providers --lib
cargo test -p eggcontext
cargo fmt --check --all
git diff --check
scripts/verify.sh quick
```

### Results

- `cargo test -p codegg-providers --lib`: 402 passed.
- `cargo test -p eggcontext`: 24 passed.
- `cargo fmt --check --all`: exit 0; `git diff --check`: clean.
- `scripts/verify.sh quick`: exit 0; 151 guards passed, 0 failed.
- These are local runs on the worktree; no live provider request or hosted CI run was made.

## 5. Invariant review

- All existing base URL shapes reach the same correct endpoint; no provider configuration key was added.
- SSE parsing stays incremental across arbitrary byte chunks and accepts both `data:` and `data: `.
- Model metadata never wraps a negative persisted value; context estimates never report a failed tokenizer load as an exact zero count.
- Provider wire shapes and tokenizer contracts are otherwise unchanged.

## 6. Failure and recovery review

- All changes are local parsing or conversion; malformed stream bytes and negative rows fail closed or fall back as described.
- No background task, daemon restart or contention path is involved.
- A malformed SSE event without a complete block stays buffered until another chunk or stream end; it is not fabricated into a partial event.

## 7. Migration and compatibility review

- No provider config, wire shape, database migration or public API change.
- Context fallback remains approximate and never claims exactness; existing exact encodings keep their counts.

## 8. Security review

- These paths consume untrusted network bytes and persisted integers; the fixes remove corruption, silent event drops and wrapped sizes.
- No authorization, secret handling or provider credential behavior changed.

## 9. Documentation and operations

- `crates/eggcontext/src/lib.rs` doc comments now state that heuristic and fallback counts are approximate.
- `bugs.md` records the resolution status for findings 4, 21, 22, 23, 33 and 34 with this evidence.
- No operator command changed.

## 10. Unresolved findings

None within H002.

## 11. Roadmap disposition

Milestone H002 is closed. H001 and H003–H005 are independent and were closed in the same local Workorder 9 Goal 4 pass. The blocked-work audit found no registered plan whose dependency is H002, so nothing moved to `ready`.

## 12. Registry updates

- `plans/subsystems/workorder-9-bug-hunt-roadmap.md`: H002 status row closed with this closure link.
- `plans/registry.md`: Workorder 9 bug-hunt row and H002 row marked closed; this closure linked.
- `plans/closure/workorder-9-bug-hunt/002-status.md` is the closure record.
