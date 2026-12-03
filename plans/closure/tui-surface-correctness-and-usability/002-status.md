# TUI Surface Correctness and Usability M002 — Partial Closure

Status: **conditionally closed — implementation landed and automated transcript evidence is present; no live receipt was captured, which `receipts/integration-pass.md` §5 records**
Date: 2026-12-03
Implementation plan: `plans/implementation/tui-surface-correctness-and-usability/002-transcript-click-and-search-correctness.md`
Inherited work: M004-W6 transcript-search cost reduction (transcript portion only)

## Result

The transcript row lookup now refuses gaps, search navigation targets the rendered row containing the selected occurrence, and click resolution subtracts the same search chrome height the renderer reserves. The public `SearchMatch` shape remains unchanged: the selected occurrence within its part is derived from the ordered match slice. The transcript-side M004-W6 work borrows prose text and caches bounded lowercase search text with suffix invalidation.

This is a partial closure, not a declaration that M002 is closed. The new ownership guard passes standalone but is not wired into `scripts/verify.sh` or CI; the required live receipt was not captured; shared documentation, registry and guard wiring remain with their owners. The complete library suite and `tui_render` also have unrelated failures recorded below.

## Requirement-to-evidence matrix (§13)

| Acceptance criterion | Evidence | Disposition |
|---|---|---|
| Clicking a prose row between disclosures toggles nothing | `MessageLayoutCache::find_part_at_line` returns `None` for the gap in `part_lookup_leaves_a_gap_row_unowned`. `App::on_click` acts only on the resolved owner. | **Unit mapping passes; live click receipt pending.** |
| Clicking a tool-call row toggles that tool call | The same lookup test resolves the tool header to `RowPart::ToolCall`; click dispatch uses that owner. | **Unit mapping passes; live click receipt pending.** |
| A later-line match scrolls to the row that paints it | `search_scrolls_to_and_highlights_the_rendered_row_containing_a_later_line_match` passes; the selected match is mapped through `MessageLayoutCache::find_search_row`. | **Automated pass; live search receipt pending.** |
| The matched word is highlighted on that row | `search_highlights_a_match_on_a_later_logical_line`, `search_highlights_multibyte_text_using_byte_positions`, and `search_highlights_the_selected_case_insensitive_occurrence` pass. | **Automated pass; live receipt pending.** |
| Search-open click resolves the painted row | `viewport_resolution_excludes_search_chrome_and_targets_the_painted_row` passes using the shared `search_chrome_rows` accessor. | **Automated pass; live click receipt pending.** |
| Guard is wired, self-testing, and rejects injected violations | Standalone guard and its two self-test injections pass. The guard is not in `verify.sh`/CI; `audit_legibility.py --check` reports it as unwired. | **Partial; wiring is an integration blocker.** |

## Fixes and symbols

- `crates/codegg-tui/src/components/messages/layout.rs` — `MessageLayoutCache::find_part_at_line` checks that the target is within the candidate part's recorded range, so a prose gap remains unowned.
- `crates/codegg-tui/src/components/messages.rs` — `MessagesWidget::search` and `scroll_to_current_search_match` use the layout cache to find the rendered row for the selected match. `search_occurrence_in_part` derives the occurrence without changing public `SearchMatch`.
- `crates/codegg-tui/src/components/messages.rs` — `search_chrome_rows` and `content_line_at_viewport_line` share the chrome offset used by rendering and row resolution.
- Inherited M004-W6 transcript work in `messages.rs`: `searchable_part_text` borrows prose where possible; `with_lowercase_search_text` reuses bounded lowercase payload; `invalidate_lowercase_search_cache_from` evicts the changed suffix. `transcript_search_cache_invalidates_only_the_changed_tail` verifies the earlier cache entry survives while appended tail text becomes searchable.
- `crates/codegg-tui/src/components/messages/layout.rs` — `MessageLayoutCache::find_search_row` iterates its bounded row slice with `iter().enumerate()`, resolving the library clippy finding without changing row selection.
- `scripts/check_tui_transcript_row_ownership.py` — standalone source guard for range ownership and shared search-chrome accounting; not yet wired.

## Test-first evidence

Observed before production fixes:

| Command | Pre-fix result |
|---|---|
| `cargo test -p codegg-tui --lib --locked part_lookup_leaves_a_gap_row_unowned` | Exit 101: gap row incorrectly resolved to `Some((0, Reasoning { part_idx: 1 }))`. |
| `cargo test -p codegg-tui --lib --locked search_highlights_` | Exit 101: later-line and multibyte highlight regressions failed. |
| `cargo test -p codegg-tui --lib --locked search_scrolls_to_and_highlights_the_rendered_row_containing_a_later_line_match` | Exit 101: viewport omitted rendered match row 4. |
| `cargo test -p codegg-tui --lib --locked viewport_resolution_excludes_search_chrome_and_targets_the_painted_row` | Exit 101: a search-chrome row resolved to a tool call instead of `None`. |
| `cargo test -p codegg-tui --lib --locked a_search_with_no_matches_preserves_the_scroll_position` | Exit 0 before the fix; retained behavior. |

After the fixes, the focused search/highlight, rendered-row scroll, search-chrome viewport, no-match-position and tail-cache invalidation tests passed. The latest full library run below also passed all these tests; its sole failure is the unrelated input-label mismatch.

## Invariant review

- `MessagesWidget::build_message_rows` remains the one transcript row producer; offsets and search navigation continue to use `MessageLayoutCache`.
- Prose and other non-disclosure rows remain unowned; no synthetic owner was introduced.
- Collapsed disclosures remain a single row; the row producer and disclosure model were not reshaped.
- Cache invalidation follows existing message suffix invalidation; the new lowercase cache evicts only the changed suffix and is bounded.
- Match contents/order remain covered by `transcript_search_preserves_case_insensitive_match_order_and_legacy_tool_text`. No public match DTO or wire shape changed.
- M004-W6's editor search is not modified or claimed complete here.

## Verification

| Command | Result |
|---|---|
| `rustfmt --edition 2021 --check crates/codegg-tui/src/components/messages.rs crates/codegg-tui/src/components/messages/layout.rs` | Pass, exit 0. |
| `cargo test -q -p codegg-tui --lib --locked` | Exit 101: 3,519 passed, 1 failed, 1 ignored. The one failure is `input::tests::documented_keys_resolve_in_the_active_map`: Normal `Ctrl+Alt+D` advertises “Open diff” but performs `OpenDiff` in both vim modes. No transcript test failed. |
| `cargo test -q -p codegg-tui --test tui_render --locked` | Exit 101 before tests: `tests/tui_render/narrow_terminal_surfaces.inc:6` imports private `commands::agent_editor::AgentRow` (E0603). Outside transcript ownership. |
| `cargo clippy -q -p codegg-tui --lib --locked -- -D warnings` | Pass, exit 0 after the `find_search_row` iterator fix. |
| `python3 scripts/check_tui_transcript_row_ownership.py` | Pass, exit 0. |
| `python3 scripts/check_tui_transcript_row_ownership.py --self-test` | Pass, exit 0: both injected violations rejected. |
| `python3 scripts/audit_legibility.py --check` | Exit 1: `comment_artifact_lines` 198 vs ceiling 197 and `unwired_guards` 1 vs ceiling 0. No matching artifact reference was found in the owned transcript files; the overage source is not attributed or edited here. |

## Live receipt — pending

No live receipt was captured. The required 150x45 evidence must show: (1) clicking the prose gap does not toggle a disclosure; (2) a later-line search lands on and highlights its painted row; and (3) with the search bar open, clicking acts on the painted row. No screenshot or terminal behavior is claimed from unit buffers.

## Integration items and dispositions

- **Guard wiring:** owned by the `scripts/verify.sh` integrator. Add the normal guard invocation to `run_guards()` and its anti-vacuity self-test to CI in the same integration change. Do not bank or weaken the legibility baseline to accommodate it.
- **Comment artifact overage:** the audit reports one line over the recorded ceiling. The owned transcript files have no milestone/closure/section comment candidate. The exact over-budget source is not attributed; leave the baseline untouched and have the owning integration pass identify it.
- **Shared documentation (not edited under this ownership):** `docs/tui.md` should say that search highlights/lands on the matching rendered row and clicking prose has no disclosure action. `architecture/tui.md` should state that the rendered row is the row resolved for clicks/search and prose has no part owner; pair it with the operational transcript rules in `.opencode/skills/tui/SKILL.md`.
- **Planning:** roadmap currently lists M002 and M004 as `ready`; `plans/registry.md` still lists the TUI line as `proposed`. Neither shared planning file was edited. Registry owner should record the implementation/partial-closure state and outstanding live/integration evidence.
- **Full closure remains blocked** on the live receipt, guard wiring/CI, shared doc and registry integration, and resolution/attribution of the external test/legibility findings above.

## Source verification

Verified 2026-12-03 against the M002 and M004 implementation plans, `MessagesWidget` search/cache and viewport helpers, `MessageLayoutCache`, the `App::on_click` dispatch, the ownership guard, the roadmap, registry, and the validation commands recorded here. No Git command, `scripts/verify.sh quick`, shared-doc edit, or live receipt capture was performed.
