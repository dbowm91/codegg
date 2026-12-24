# Harness Token Efficiency and Latency Corrective Milestone 001 — Truthful read pager continuation

Status: closed

Closure record: `plans/closure/harness-token-efficiency-and-latency-corrective/001-status.md`

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Source roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#7-milestones` (EFF001)

Long-term requirements:

- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/000-long-term-specification.md#46-progressive-disclosure`
- `plans/000-long-term-specification.md#24-protocol-and-storage-requirements`

Applicable ADRs:

- None. This milestone changes no schema, protocol, configuration key or persisted state.

Primary class: invariant

## 1. Objective

Make `read`'s inline truncation continuation text truthful and actionable under the
existing line-paging contract: no hint may name an undeclared byte parameter, point past
end-of-file or send a caller on a loop or across omitted lines without a reachable
progression.

## 2. Why this milestone is ready

No hard or interface dependency. The line-only schema, default line limit, inline byte
budget, sanitization, non-UTF-8 handling and success projection path already exist and are
stable; the defect is confined to the continuation text constructed after selection and
byte cutting. Because this is a deterministic correctness invariant rather than an
efficiency claim, it does not depend on EFF002's live measurement and can be verified
entirely with local tests.

Completion of this plan does not authorize any follow-on efficiency claim; it removes a
false tool contract so subsequent measurement is not polluted by the old failure mode.

## 3. Current implementation evidence

At baseline `923d39792a225466b3bba12f9009cfff4363a374`:

- `ReadTool::parameters` in `src/tool/read.rs` declares only `path`, `offset`
  (1-indexed starting line) and `limit` (maximum lines). There is no byte-selection
  parameter.
- `ReadTool::execute` defaults `limit` to 300, selects the line range, sanitizes each
  line through `crate::tool::util::sanitize_tool_output`, and before applying the byte
  budget appends a line continuation naming `offset={end + 1}` when
  `total_lines > end`.
- It then enforces `const INLINE_BYTE_BUDGET: usize = 7500` as a char-boundary-safe
  head-and-tail cut. The byte-cut replacement text still says
  `use offset={end + 1} to continue`. If the selected window already ended at EOF,
  `end + 1` is past EOF. If the cut omitted the middle of the selected window, following
  `end + 1` skips those omitted lines. A single-line over-budget branch and its defensive
  sibling instead emit `byte_offset` and `offset_bytes`, neither of which is declared by
  the schema.
- Existing tests in `src/tool/read.rs` include
  `single_line_over_budget_carries_byte_anchored_hint`, which asserts only that the output
  contains `byte_offset`; it does not validate schema/hint agreement, valid next offsets or
  follow-up progress. `src/context/projection.rs` uses
  `max_success_tokens.max(4_000)` on the read success path and must not be changed by
  this corrective.
- `docs/test-ownership.toml` maps `src/tool/read.rs` to test family
  `session_replay`.

**Why existing verification missed it.** The tool schema test and the truncation-text tests
assert separate properties: the schema is checked for `path`/`offset`/`limit`, while
the truncation tests assert selected content and substrings without parsing the emitted
hint or performing the suggested follow-up read. The single-line test even encodes the
false byte-parameter contract. No test asserts that a continuation target is within
`1..=total_lines`, that following it advances, or that every named field is declared.

## 4. Invariants that must not regress

- **Line paging is the only continuation contract.** `ReadTool::parameters` remains
  `path`, `offset`, `limit`, with `offset` 1-indexed; no byte parameter, tool or
  config key is added.
- **Hints never name undeclared fields.** No `byte_offset`, `offset_bytes` or any other
  field outside the declared schema appears in model-visible read output.
- **Only actionable continuations.** A continuation hint appears only when a subsequent
  line read at the named offset is valid (`1..=total_lines`) and can make progress to
  content not fully visible in the current response. Repeatedly following hints must not
  loop or skip an unshown line range; when line paging cannot expose omitted bytes inside an
  over-budget line, the response states that limitation instead of fabricating a byte
  parameter or an offset that does not advance.
- **No false EOF continuation.** When the selected window reaches end-of-file and no line
  content remains unshown, no hint points past EOF; after a head-and-tail cut, the omission
  notice still reports truncation and byte totals truthfully.
- **Existing read behavior is preserved.** The 300-line default, `INLINE_BYTE_BUDGET`
  (7500), line-number formatting, sanitization, character-boundary handling, non-UTF-8
  diagnostic, empty-file/beyond-EOF messages, image/PDF behavior and
  `max_success_tokens.max(4_000)` projection budget remain unchanged.
- **Tool identity is stable.** The `read` schema and description remain compatible with
  the existing tool catalog; no generated catalog edit is expected.

## 5. Scope

### In scope

- The continuation/truncation message construction in `ReadTool::execute` in
  `src/tool/read.rs`, including a small pure helper if useful for boundary tracking and
  testing.
- Unit tests in `src/tool/read.rs` (and any focused integration coverage owned by
  `session_replay`) that enforce schema agreement, valid targets, progress and EOF rules.
- User-facing read truncation guidance in `docs/tools.md`.

### Explicitly out of scope

- Adding or changing read parameters, byte offsets, byte limits or any byte-oriented read
  tool.
- Changing the byte budget, line default, projection budget, output transport cap or
  sanitization rules.
- Changing how selected lines are rendered or how image/PDF/non-UTF-8 files are handled.
- Context projection, prompt packing, tool search, MCP disclosure or efficiency
  measurement infrastructure.
- Live provider calls or claims of measured token/latency savings.

## 6. Required production changes

### Core/domain

- `src/tool/read.rs`: after selecting and rendering the requested line range, build the
  final visible response and compute at most one continuation decision from the final
  rendered line boundaries and byte cut. Do not append one hint before the byte cut and a
  second hint after it.
  - Without a byte cut: emit one `offset={end + 1}` hint only when
    `end < total_lines`, so the target is within the file and names the next unselected
    line.
  - After a byte cut: identify the first source line whose rendered content is not fully
    visible in the head portion (the first omitted line). If a line read from that target
    can reveal unshown content, emit one hint naming that in-range line offset. If the
    omitted bytes lie inside a single over-budget line (including a single-line file), do
    not emit a loop-forming offset or a byte-parameter name; state that line-based paging
    cannot reach the omitted bytes. If later lines exist beyond that over-budget line, a
    continuation to the first reachable later line may be offered only with a truthful
    statement that the over-budget line's interior was not retrieved.
  - If the selected window ends at EOF and the only omitted bytes are inside already
    selected line content that line paging cannot subdivide, omit any offset hint and retain
    the truthful truncation/total-byte notice. Never emit a target greater than
    `total_lines`.
  - Emit at most one model-visible continuation hint per response. Keep the existing
    head-and-tail shape, char-boundary-safe cut, line numbering, sanitization and total-byte
    accounting; ensure the final response stays within the existing inline budget treatment
    and does not panic on non-ASCII boundaries.

### Storage and migrations

None. The read operation remains stateless and reads the file on each call.

### Protocol and DTOs

None. `ReadTool::parameters`, `ToolContract` and any frontend/provider message shape are
unchanged.

### Runtime and concurrency

No new task, lock, cache or background work. The existing `spawn_blocking` file read and
cancellation behavior remain unchanged. Continuation computation is local to the request.

### Frontend or operator surface

No frontend change. The only visible surface change is the model-visible read result and
any read documentation text.

### Security and authorization

Path validation, additional read roots, unrestricted-mode behavior, symlink escape
handling, missing-path hints and permission/broker authority are untouched. Sanitization
still runs before any model-visible bytes. No new file content is exposed beyond what the
existing requested read and byte budget already expose.

### Documentation and static guards

- Update `docs/tools.md` to explain that `read` pages by line, that inline truncation
  can omit middle bytes or report that a single over-budget line cannot be advanced by line
  paging, and that byte-oriented tools are required for content line paging cannot reach.
  Add a dated `## Source verification` note after checking the implementation.
- Do not hand-edit `architecture/tool-catalog.md`; since the schema/description are not
  changing, the catalog test should remain green without regeneration. If implementation
  unexpectedly changes a tool declaration, regenerate only with
  `CODEGG_UPDATE_TOOL_CATALOG=1 cargo test --test tool_catalog` and record why.
- Keep comments minimal and follow the repository comment rules; if comment mass changes,
  re-bank only through `python3 scripts/check_comment_budget.py --bank` after trimming,
  never by hand-editing the manifest.

## 7. Ordered work packages

### Work package A — Pin the truthful contract in tests

Intent:

Turn the existing false single-line assertion into a regression suite that describes the
line-only contract and would fail on the current `byte_offset`/`offset_bytes` and
past-EOF behavior.

Required changes:

- Replace the `single_line_over_budget_carries_byte_anchored_hint` expectation with a
  test that rejects undeclared byte fields and asserts the explicit line-paging limitation.
- Add focused tests that parse emitted continuation hints and verify:
  - the declared schema contains only `path`, `offset`, `limit`;
  - a non-byte-cut multi-line response with more lines emits exactly one valid next-line
    hint and following it returns the next line;
  - a multi-line byte-cut response emits at most one hint, its target is within
    `1..=total_lines`, and following hints advances through omitted content without
    looping or skipping an unshown range;
  - a selected window that reaches EOF does not emit a target past EOF;
  - a single-line overflow names no fake byte parameter and reports the limitation;
  - an over-budget line inside a multi-line file cannot produce a loop; if a later-line
    continuation is offered it is valid and its limitation is explicit;
  - output remains char-boundary safe and sanitized, and total-byte metadata is accurate.

Acceptance evidence:

The new tests fail against the baseline behavior and pass after the production change;
every continuation field named in output is declared by the schema.

### Work package B — Make continuation construction single-source and truthful

Intent:

Render the selected range and byte cut first, then derive one continuation notice from the
final visible line boundaries so the hint describes the actual next reachable content.

Required changes:

- Refactor `ReadTool::execute` continuation construction (optionally through a private
  helper that receives rendered line metadata and returns the response suffix) to compute
  the head/tail cut and first omitted/reachable line, then choose zero or one hint.
- Remove the pre-cut `total_lines > end` suffix from being independently embedded before
  the byte cut, or otherwise ensure it cannot survive alongside a second contradictory hint.
- Ensure no branch emits `byte_offset` or `offset_bytes`; single-line/over-budget line
  branches state the limitation in plain text and never name a fake parameter.
- Preserve the existing byte budget, head/tail omission counts, line numbering, sanitization
  and non-UTF-8/empty/EOF messages.

Acceptance evidence:

Work package A tests pass; no continuation target lies outside the file; repeated follow-up
reads terminate without a loop; output length respects the existing inline budget treatment.

### Work package C — Document the limitation and run focused verification

Intent:

Tell users what line paging can and cannot retrieve and verify the change against the
repository's test ownership and guards.

Required changes:

- Update `docs/tools.md` with a concise read truncation/continuation subsection and a
  current `## Source verification` note.
- Run the focused tests, projection check, session replay family, tool catalog family,
  formatting and scoped verification from §11; record actual outputs in the closure record.

Acceptance evidence:

Documentation matches observed output; all §11 commands are recorded honestly (including
any skipped or failed command), with no claim that unrun commands passed.

## 8. Failure, cancellation, restart, and contention semantics

- The read operation remains stateless: no partial output is persisted, no restart recovery
  is required and concurrent reads have no shared mutable state.
- If the read is cancelled or the blocking task fails, existing error behavior is unchanged;
  no continuation text is emitted for a failed read.
- A malformed or oversized input file still produces the existing error or truncation
  behavior. The new boundary arithmetic must not panic on UTF-8 boundaries or integer
  underflow at small budgets/line counts.
- No duplicate hint may be produced under any combination of multi-line/byte-cut/EOF/single-
  line branches; retries or duplicate calls return the same deterministic text.

## 9. Compatibility and migration

- The `read` parameter schema is unchanged, so existing callers and stored tool histories
  remain valid. There is no migration, feature flag or configuration change.
- The user-visible truncation text changes. The old `byte_offset`/`offset_bytes` wording
  was never backed by a schema and is removed; tests asserting it are corrected rather than
  preserved.
- Existing default limit, byte budget, sanitization, projection and file-type behaviors are
  compatibility commitments and must remain byte-compatible where tested.

## 10. Required tests

### Focused unit tests

- `ReadTool::parameters` schema contains exactly the existing three properties and
  `required: ["path"]`.
- Truncation/output tests covering: no-cut with remaining lines; byte-cut multi-line;
  byte-cut ending at EOF; head-and-tail cut where full remaining tail is already visible;
  single-line over-budget; over-budget line within a multi-line file; empty file; offset
  beyond EOF; non-UTF-8 diagnostic; sanitization with ESC/OSC bytes; multibyte UTF-8 at the
  cut boundary.
- A schema/hint agreement assertion that scans every model-visible continuation field and
  rejects any key not declared by `parameters`.
- A follow-up-progress test that repeatedly invokes read using the emitted line offset and
  asserts monotonic progress and termination without loops.

### Integration tests

- `session_replay` family coverage where read behavior is exercised by session replay
  scenarios; run `cargo test -p codegg --test session_replay`.
- `cargo test -p codegg --test tool_catalog` verifies the generated catalog still matches
  (no native tool declaration change expected).
- `cargo test -p codegg --lib context::projection` verifies the success projection
  budget remains unchanged.

### Restart and recovery tests

Not applicable beyond existing stateless read errors; no recovery state is added. Existing
missing-path, non-UTF-8 and read-failure tests must remain unchanged.

### Contention and cancellation tests

No shared state is introduced. Existing cancellation/timeout behavior of the blocking read
path remains; no new contention test is required, but tests must not rely on thread-local
ordering or shared mutable buffers.

### Security and negative tests

- Non-UTF-8, path escape/symlink, missing path and directory-listing behaviors remain
  covered by existing tests; sanitization must still neutralize terminal control sequences
  before the new head/tail formatting sees content.
- A malformed or huge single line must not cause a panic, loop or undeclared hint; extreme
  line counts and byte sizes must remain bounded.

### Migration and compatibility tests

- Schema snapshot remains unchanged; no config or storage fixtures change.
- Existing successful-read output for non-truncated files remains unchanged (line format,
  numbering and content).

## 11. Required verification commands

Run from the repository root after implementation is complete; record every command and
actual result in the closure record. Do not claim any command that was not run.

```bash
cargo test -p codegg --lib tool::read
cargo test -p codegg --lib context::projection
cargo test -p codegg --test session_replay
cargo test -p codegg --test tool_catalog
cargo fmt --all -- --check
scripts/verify.sh scoped
```

If the implementation touches comment mass or repository guards, also run
`scripts/verify.sh quick` and use only the sanctioned re-banking commands named in
`AGENTS.md` when required. Do not run Cargo or formatters before this plan is handed off;
the command list above is for implementation verification.

## 12. Documentation updates

- `docs/tools.md`: add concise read paging/truncation guidance for line offsets,
  head-and-tail byte truncation, single-line limitation and byte-oriented alternatives;
  add a dated `## Source verification` note citing `src/tool/read.rs` symbols.
- `src/tool/read.rs`: update or replace the stale A7/byte-offset comment and test
  documentation so it describes the actual line-only contract; keep comments minimal.
- `architecture/tool.md` need not change unless the implementation discovers a documented
  read contract there that contradicts its schema; if so, update it with source
  verification and explain in closure.
- Do not add new skills or edit generated assets.

## 13. Acceptance criteria

Externally observable or contract-level statements:

1. `read` still accepts only `path`, `offset` and `limit`; no new parameter appears
   in schema or output.
2. No model-visible read output contains `byte_offset`, `offset_bytes` or another
   undeclared field name presented as a resume parameter.
3. Every emitted continuation `offset` is within `1..=total_lines`, and following it
   makes progress to content not fully visible before, or the response explicitly states
   that line paging cannot expose the omitted bytes and emits no loop-forming hint.
4. No continuation is emitted when the selected window reaches EOF with no unshown lines;
   no hint points past EOF.
5. Single-line over-budget responses report the line-paging limitation without naming a
   fake parameter; over-budget lines in multi-line files do not create loops.
6. The 300-line default, 7500-byte inline budget treatment, line numbering, sanitization,
   UTF-8 boundary handling, non-UTF-8 message, image/PDF behavior and
   `max_success_tokens.max(4_000)` projection budget are unchanged.
7. All §11 commands pass (or any failure is reported with the exact result), and real
   closure evidence is recorded without claiming unrun checks.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- a truthful continuation cannot be expressed without adding a read parameter, changing the
  tool schema or weakening the line-only contract;
- preserving truthful hints would require changing the byte budget, projection budget,
  sanitization or tool output cap;
- existing tests or consumers rely on a byte-offset parameter that is absent from the
  declared schema, revealing an unresolved contract conflict;
- implementation may need to expand into projection, tool search, MCP disclosure or
  measurement infrastructure;
- a guard fails and fixing it would require weakening the guard or hand-editing a banked
  manifest.

## 15. Closure evidence required

The closure record must live at
`plans/closure/harness-token-efficiency-and-latency-corrective/001-status.md` and contain:

- a requirement-to-evidence matrix covering §13 and the plan's tests;
- the exact files changed and confirmation that the read schema, default limit, byte budget,
  sanitization and projection budget are unchanged;
- the actual §11 command invocations and results, clearly distinguishing any not-run or
  failed command;
- the progress/no-loop and schema/hint agreement evidence from the new tests;
- the `docs/tools.md` update and its dated source verification;
- unresolved findings stated as findings (if any), including any deliberate limitation for
  over-budget single lines;
- roadmap disposition (EFF001 closed or blocked with reason) and registry update;
- a dated `## Source verification` note naming the checked implementation baseline and
  that no live measurement was claimed for this correctness milestone.

## 16. Handoff notes

- Implement against the current repository baseline and re-check `src/tool/read.rs` before
  editing; there may be unrelated changes. Do not overwrite user changes.
- The failing test to replace is the current byte-anchor test; do not preserve its false
  contract for compatibility. Keep `non_utf8_read_error_names_byte_offset_and_binary_remedy`
  unchanged because its byte offset is a diagnostic, not a resume parameter.
- Keep the code simple and comments minimal; avoid adding a new module unless a helper
  materially improves line-boundary tracking.
- This is correctness-only work: do not claim token or latency savings from it and do not
  add live measurement calls.
- Preserve all user changes and do not touch other planning files except the closure and
  registry rows when closing.

## Source verification

**2026-12-23** — planned read-only against baseline
`923d39792a225466b3bba12f9009cfff4363a374`: checked `src/tool/read.rs`
(`ReadTool::parameters`, `ReadTool::execute`, `INLINE_BYTE_BUDGET`,
`single_line_over_budget_carries_byte_anchored_hint`, non-UTF-8 test),
`src/context/projection.rs` (`max_success_tokens` clamp), `docs/test-ownership.toml`
(`session_replay` mapping), and `docs/tools.md`. No Cargo, build, test, verify, or
formatting command was run for this planning pass.

**2026-12-24** — closure disposition recorded in
`plans/closure/harness-token-efficiency-and-latency-corrective/001-status.md`; checked
`src/tool/read.rs` and `docs/tools.md` after implementation and recorded the §11 command
results. No live measurement was claimed.
