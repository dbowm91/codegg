# Maintainability and Quality Milestone 004 — TUI List Painter and Facade Consolidation

Status: implemented 2026-12-18 — closure `plans/closure/maintainability-quality-corrective/004-status.md`

Repository baseline: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde (review baseline 2026-12-18; original Goal 4 audit baseline cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467); worktree clean at review.

Source roadmap:

- plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-4--tui-list-painter-and-completion-facade

Long-term requirements:

- plans/000-long-term-specification.md#25-tui-target-behavior
- plans/001-terminology-and-domain-model.md#16-frontend-input-terms
- plans/001-terminology-and-domain-model.md#17-review-checklist

Applicable ADRs:

- None proposed; preserve TUI behavior and daemon command ownership.

Primary class: polish

## 1. Objective

Adopt the existing list-row painter in ListCursor dialogs whose row rendering matches its contract, and replace selected App::apply_* primitive-heavy pass-through signatures with typed completion inputs. Preserve rendering, focus, dispatch ordering, and all existing wire/command behavior.

## 2. Why this milestone is ready

components/list_paint.rs already provides row_budget, ListPaint, RowStyles, and paint_list_rows, but the audit found one production adopter in dialogs/template.rs. Candidate ListCursor dialogs are visible in the current tree. App::apply_presence_snapshot and apply_observe_subscribed demonstrate the facade wrapper pattern. Existing tui_render and command-routing test families provide regression evidence. The work is ready for handoff at the clean review baseline `b8cb8e4d6`; each dialog must still be checked for custom row semantics in WP-A.

## 3. Current implementation evidence

components/list_paint.rs composes Lines rather than writing a Buffer so Paragraph remains responsible for wrapping. components/dialogs/template.rs is the current adopter. Other ListCursor users include keybind.rs, queue.rs, research.rs, review.rs, security_review.rs, tree.rs, and theme.rs. theme.rs intentionally uses ScrollPolicy::Wrap and is excluded unless its behavior is separately proven equivalent. App::apply_presence_snapshot and apply_observe_subscribed forward multiple primitive values to commands modules and carry too_many_arguments allowances. TuiCommand already carries completion-like payloads at the dispatcher seam, but its role must be checked before reusing it.

## 4. Invariants that must not regress

- Preserve each dialog’s scroll offset, selected index, selected style, filter, row budget, custom row decoration, empty state, and long-line wrapping.
- Do not change theme.rs wrap-at-boundary behavior or the recorded D2 exception.
- Preserve modal/hosted chrome accounting and avoid painting beyond the available height.
- Completion updates remain on the current app command path with the same request IDs, stale-result handling, event ordering, and daemon authority.
- Do not create another command catalog or alter wire DTOs.

## 5. Scope

### In scope

- Audit candidate ListCursor dialogs one at a time; adopt paint_list_rows where the painter represents their existing row policy.
- Preserve custom styles by passing explicit RowStyles or retaining a custom painter where the shared API cannot express the current result.
- Bundle the fields of the selected App::apply_* pass-through completions into narrow typed input structs or an existing typed result where that is semantically correct.
- Update dispatch and tests to use the typed seam without expanding to every too_many_arguments function.

### Explicitly out of scope

- Rewriting dialogs without ListCursor, changing dialog layout, filtering or wrapping policy, or adopting the painter in theme.rs without proving wrap equivalence.
- Broad app/mod.rs decomposition, broad command API redesign, any protocol change, and unrelated TUI cleanup.

## 6. Required production changes

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

No wire DTO change. Completion structs stay frontend-local and non-serialized unless current architecture already requires a transport representation.

### Runtime and concurrency

Keep request-generation and reconnect epoch checks in the same reducer/command owner. New completion inputs must not bypass stale-completion guards or alter event ordering.

### Frontend or operator surface

Adopt the common row painter only after comparing old and new rendered frames for each candidate. Refactor only the selected facade wrappers and their callers.

### Security and authorization

No change to authorization or command authority. TUI remains a frontend and calls existing command operations.

### Documentation and static guards

Update code docs where function ownership changes. Update architecture/tui.md only if the maintained rendering/facade contract changes; source verification and skill synchronization are required for a true contract change.

## 7. Ordered work packages

### Work package A — Establish painter equivalence per dialog

Intent: identify which ListCursor renderers have the same row semantics.

Required changes: compare row windows, selected styles, filtering, custom columns/icons, wrap behavior, and owned/hosted chrome in keybind, queue, research, review, security_review, and tree. Keep any dialog whose behavior is not expressible by ListPaint custom.

Acceptance evidence: before/after frame assertions or snapshots at narrow and normal widths; style, selected row, offset and budget assertions; theme Wrap exception remains unchanged.

### Work package B — Migrate eligible dialogs incrementally

Intent: use one painter without forcing a common presentation.

Required changes: adopt paint_list_rows and row_budget in equivalent renderers, preserving Paragraph wrapping and custom per-row construction; remove only duplicated scroll/selection loops actually replaced.

Acceptance evidence: existing tui_render family plus focused dialog snapshots pass; every candidate has a documented adopt/retain decision.

### Work package C — Type selected completion inputs

Intent: reduce primitive-heavy facade forwarding.

Required changes: inspect the selected apply_* pairs and TuiCommand dispatch payloads; define typed completion input structs where the fields naturally form one result; route the dispatcher through the existing reducer without changing authority.

Acceptance evidence: same completion events reach same handlers in same order; request and reconnect identifiers are preserved; stale completions remain ignored.

## 8. Failure, cancellation, restart, and contention semantics

Painting remains pure and bounded even if a list shrinks between cursor update and render. The painter must not index beyond rows or paint beyond the viewport. Completion refactoring preserves cancellation, reconnect and stale request outcomes exactly; no late result may overwrite newer state. No new shared mutable state is introduced.

## 9. Compatibility and migration

No persisted or wire compatibility change. Keep private completion structs local. If any apply_* method is public to another crate or test fixture, preserve its callable surface through an adapter until callers migrate. Retain per-dialog presentation differences intentionally.

## 10. Required tests

### Focused unit tests

Add/retain row painter boundary tests for zero budget, short lists, scrolled windows, selected row, custom style, and list shrink. Test typed completion inputs for request ID and epoch retention.

### Integration tests

Run the tui_render integration family and affected command-route family members.

### Restart and recovery tests

No new restart behavior; preserve reconnect epoch and stale completion tests for presence/observation dispatch.

### Contention and cancellation tests

Exercise stale completion after cancellation/reconnect and ensure a later generation is not overwritten. No concurrency policy is added.

### Security and negative tests

No new security boundary; verify malformed/unauthorized completion outcomes continue through current command handlers rather than being treated as success.

### Migration and compatibility tests

None. Confirm wire payload and serialized state are unchanged.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --test tui_render -- tui_render
cargo test -p codegg-tui --lib
cargo check -p codegg-tui
scripts/verify.sh scoped
```

Use the current family/member names in the repository at implementation time. These checks were not run during planning.

## 12. Documentation updates

No user-facing docs should change for a behavior-preserving refactor. Update architecture/tui.md and .opencode/skills/tui/SKILL.md together only if a rendering or command-boundary contract is revised.

## 13. Acceptance criteria

- Eligible list dialogs share the painter; every excluded dialog has a concrete behavior reason.
- Row style, filtering, selection, scrolling, viewport bounds, wrapping and chrome are unchanged.
- Selected apply_* wrappers use typed inputs without changing reducer/command ownership or stale guards.
- Existing render, route, and scoped checks pass.

## 14. Stop conditions

- The common painter changes wrapping, selection style, viewport, scroll policy, or custom row output.
- A completion type requires a protocol change or crosses an authority boundary.
- Current TUI changes conflict with files needed for this plan and cannot be coordinated safely.
- A user-visible behavior difference appears without an explicit approved requirement.

## 15. Closure evidence required

Record each dialog’s adopt/retain rationale, before/after frame evidence and widths, current family/member test results, completion dispatch mapping, stale-generation tests, `cargo check`, scoped guard results, and confirmation of no wire/storage change.

## 16. Handoff notes

The review baseline is clean at `b8cb8e4d6`; the TUI changes that were uncommitted at audit time are committed. Reconcile any concurrent changes at implementation time and keep changes incremental and dialog-local.

## Source verification

2026-12-17 — inspected ListPaint and its tests, template adoption, ListCursor consumers, the theme Wrap policy, selected apply_* wrappers, dispatcher types, and TUI dirty-worktree status. No Cargo, build, test, verify, or formatting command was run.

2026-12-18 — reviewed and promoted to `ready for handoff` at clean HEAD `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`: rechecked `paint_list_rows` still has one production adopter (`dialogs/template.rs`), the remaining ListCursor consumers are `keybind.rs`, `queue.rs`, `research.rs`, `review.rs`, `security_review.rs`, `tree.rs`, and excluded `theme.rs` (`ScrollPolicy::Wrap`), and `App::apply_presence_snapshot`/`apply_observe_subscribed` still forward primitive arguments. No wire or storage change and no ADR required.
