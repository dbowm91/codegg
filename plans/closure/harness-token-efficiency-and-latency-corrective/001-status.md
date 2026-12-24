# Harness Token Efficiency and Latency Corrective EFF001 — Closure Status

Status: closed

Source implementation plan:

- `plans/implementation/harness-token-efficiency-and-latency-corrective/001-read-pager-truthful-continuation.md`

Source subsystem roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` (§7 EFF001, §12)

Repository baseline reviewed: `923d39792a225466b3bba12f9009cfff4363a374`

Implementation commits: none; EFF001 is a working-tree change on top of the baseline, with no commit made.

## 1. Executive finding

EFF001 is complete. `read` keeps its line-only schema (`path`, `offset`, `limit`) and emits only reachable line offsets or an explicit limitation notice: no output names `byte_offset` or `offset_bytes` as a resume parameter, no hint points past EOF, and over-budget single lines explain that line paging cannot expose their omitted bytes. The default 300-line window, 7500-byte `INLINE_BYTE_BUDGET` treatment, sanitization, UTF-8 boundary handling, non-UTF-8 diagnostic, media behavior and projection budget are unchanged.

The focused commands pass. Two repository-level baseline failures remain unresolved and outside EFF001: `cargo test -p codegg --test tool_catalog` fails a stale generated-catalog comparison, and `scripts/verify.sh scoped` aborts on two `agent::registry` tests that expect 10 built-ins while the baseline tree defines 11. Neither file was changed by EFF001.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| §13.1 `read` accepts only `path`, `offset`, `limit` | `ReadTool::parameters` in `src/tool/read.rs` unchanged; `read_schema_default_limit_and_non_cut_continuation_are_unchanged` | Pass | No schema or new parameter added |
| §13.2 No undeclared resume parameter in model-visible output | `RenderedLine`, `read_more_lines_hint`, `line_page_is_reachable`, `continuation_after_byte_cut`; `single_line_over_budget_reports_line_paging_limit_without_hint`; `over_budget_line_in_multi_line_file_continues_at_next_reachable_line` | Pass | Remaining "byte offset" text is the pre-existing non-UTF-8 diagnostic, not a resume field |
| §13.3 Offsets live in `1..=total_lines`, make progress, or the response states the limitation and does not loop | `byte_cut_continuation_walks_unshown_lines_without_looping`, `over_budget_line_in_multi_line_file_continues_at_next_reachable_line`, `read_schema_default_limit_and_non_cut_continuation_are_unchanged` | Pass | Byte-cut continuation prefers the first reachable omitted line and reports unreachable interior bytes |
| §13.4 No continuation at EOF or when no unshown lines remain | `eof_and_visible_tail_do_not_emit_noop_hints`; `read_more_lines_hint` returns empty when `total_lines <= end`; `continuation_after_byte_cut` returns `None` at EOF | Pass | No past-EOF hint |
| §13.5 Single-line limitation without a fake parameter; over-budget multi-line files do not loop | `single_line_over_budget_reports_line_paging_limit_without_hint`; `over_budget_line_in_multi_line_file_continues_at_next_reachable_line`; bounded notice reserve in `ReadTool::execute` | Pass | Output stays within `INLINE_BYTE_BUDGET`; docs describe the limitation |
| §13.6 Defaults, budget, numbering, sanitization, UTF-8, media and projection unchanged | `read_schema_default_limit_and_non_cut_continuation_are_unchanged`; `read_output_keeps_line_numbers_and_sanitizes_file_text`; existing non-UTF-8, PNG/PDF and attachment tests; `src/context/projection.rs` untouched | Pass | `INLINE_BYTE_BUDGET = 7500`, default limit 300, `max_success_tokens.max(4_000)` unchanged |
| §13.7 §11 commands run and failures reported; no unrun claim | Verification table below | Pass with baseline failures reported | Focused tests pass; two unrelated baseline failures named |
| Plan §10 tests: schema/hint agreement, no-loop progression, single-line emoji boundary, over-budget multi-line, EOF, empty/beyond-EOF, sanitization | Tests in `src/tool/read.rs::tests` include `read_schema_default_limit_and_non_cut_continuation_are_unchanged`, `byte_cut_continuation_walks_unshown_lines_without_looping`, `single_line_over_budget_reports_line_paging_limit_without_hint`, `over_budget_line_in_multi_line_file_continues_at_next_reachable_line`, `eof_and_visible_tail_do_not_emit_noop_hints`, `read_output_keeps_line_numbers_and_sanitizes_file_text` | Pass | Public surface remains the `read` tool only |

## 3. Production implementation evidence

- `src/tool/read.rs`: `RenderedLine` records each rendered line's span; `read_more_lines_hint` builds one footer; `line_page_is_reachable` checks a line plus its continuation hint fits the inline budget; `continuation_after_byte_cut` selects the first omitted line not fully visible after the cut, preferring a reachable page, and returns an explicit `None` at EOF. `ReadTool::execute` cuts rendered lines without the pre-cut footer, reserves room for the bounded notice, and states when line paging cannot expose bytes inside an over-budget line.
- No other production behavior changed. The replacement tests live in `src/tool/read.rs::tests`.

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg --lib tool::read` | 13 passed, 0 failed |
| `cargo test -p codegg --lib context::projection` | 46 passed, 0 failed |
| `cargo test -p codegg --test session_replay` | 20 passed, 0 failed |
| `cargo test -p codegg --test tool_catalog` | 9 passed, 1 failed: pre-existing stale generated-catalog comparison (`tests/tool_catalog.rs` comparison fixture reports committed `glob` vs rendered `git_query`); `architecture/tool-catalog.md` is unchanged |
| `cargo fmt --all -- --check` | exit 0 |
| `scripts/verify.sh scoped` | exit 100: 151 guards passed; nextest aborted at 427/19,799 with 425 passed, 2 failed (`agent::registry::tests::test_registry_loads_builtins`, `test_registry_into_agents_equivalent`: expected 10 built-ins, tree has 11), 12 skipped; no EFF-related failure |
| `scripts/verify.sh quick` | exit 0 |
| `git diff --check` | exit 0 |

No live measurement or provider command was run for EFF001.

## 5. Invariant review

- Correctness before efficiency: the change only corrects emitted continuation text and boundedness; it does not reduce visible content or alter tool authority.
- Truthful read contract: line paging remains the sole continuation contract; no new parameter was added; no hint names an undeclared field.
- Content preservation: rendered lines and sanitization are unchanged; only footer/notice placement and reachability selection changed.
- Budgets: `INLINE_BYTE_BUDGET`, the 300-line default, `max_success_tokens.max(4_000)` and media behavior are unchanged.

## 6. Failure and recovery review

The read path is stateless per response. A single-line over-budget response emits a notice and no loop-forming hint; a byte-cut response emits one offset to a reachable omitted line or states the limitation. Empty files, beyond-EOF offsets, non-UTF-8 content and path/symlink checks retain their existing behavior. No persistence, cancellation or restart path changed.

## 7. Migration and compatibility review

No schema, migration, persisted state or configuration change. Output continues to be plain text with the existing line prefixes and truncation markers; `execute_structured` still derives `truncated: true` from those markers.

## 8. Security review

File content is still sanitized before output (`sanitize_tool_output`), and path/symlink validation is unchanged. The change does not widen read scope or expose additional file bytes; the notice is bounded and generated from counts only.

## 9. Documentation and operations

- `docs/tools.md` § "Read paging and truncation" documents line offsets, head-and-tail byte truncation, `limit=1` continuation, the single-line limitation and the byte-oriented alternative, with a 2026-12-24 `## Source verification`.
- No new skill, command, config key or generated asset was added.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| Low | `cargo test -p codegg --test tool_catalog` fails a pre-existing stale comparison (committed `glob` vs rendered `git_query`) | The generated-catalog test is not green at the baseline | Baseline hygiene item outside EFF001; do not hand-edit generated `architecture/tool-catalog.md` |
| Low | `scripts/verify.sh scoped` nextest aborts on two pre-existing `agent::registry` built-in-count tests (10 expected, 11 in `assets/agents/`) | Scoped nextest cannot finish green | Baseline hygiene item outside EFF001; no registry or asset changes were made here |
| Deliberate limitation | A single line larger than `INLINE_BYTE_BUDGET` cannot be fully exposed by line paging; the response states this and points to a byte-oriented reader | The tool remains truthful rather than adding an undeclared byte parameter | Accepted limitation; documented in `docs/tools.md` |

No EFF001 functional finding remains.

## 11. Roadmap disposition

**EFF001 is closed.** The next milestones are not unblocked for live closure: EFF002 remains blocked on fresh explicit live authorization, an admitted budget and live identity evidence; EFF003 and EFF004 remain blocked on EFF002 and their own live-qualification evidence.

## 12. Registry updates

`plans/registry.md` (workstream row and EFF001 row), roadmap §12, and the EFF001 plan header are updated to closed with this record cited.

## Source verification

**2026-12-24** — checked the working tree at repository baseline `923d39792a225466b3bba12f9009cfff4363a374` against `src/tool/read.rs` (`ReadTool::parameters`, `ReadTool::execute`, `RenderedLine`, `read_more_lines_hint`, `line_page_is_reachable`, `continuation_after_byte_cut`), `docs/tools.md`, and the unchanged `src/context/projection.rs`; ran `cargo test -p codegg --lib tool::read`, `cargo test -p codegg --lib context::projection`, `cargo test -p codegg --test session_replay`, `cargo test -p codegg --test tool_catalog`, `cargo fmt --all -- --check`, `scripts/verify.sh scoped`, `scripts/verify.sh quick` and `git diff --check` with the results above. No live measurement or provider call was made.
