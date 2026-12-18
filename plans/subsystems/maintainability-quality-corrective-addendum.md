# Maintainability and Quality Corrective Roadmap

Status: closed

Long-term references:

- plans/000-long-term-specification.md#4-architectural-principles
- plans/000-long-term-specification.md#25-tui-target-behavior
- plans/000-long-term-specification.md#26-reliability-and-recovery
- plans/001-terminology-and-domain-model.md#16-frontend-input-terms
- plans/001-terminology-and-domain-model.md#17-review-checklist
- plans/002-long-term-roadmap.md#cross-phase-execution-rules

Related ADRs:

- None proposed. The work preserves existing authority, protocol, persistence, and user-visible behavior. Stop for an ADR if implementation evidence requires changing one of those contracts.

## 1. Purpose and ownership boundary

This roadmap schedules a bounded maintainability pass across the core/provider, TUI, and CLI slices. The owning module remains responsible for its behavior: core owns reusable domain primitives; callers retain retry policy and admission budgets; notification services retain their record types and durable stores; the TUI owns presentation and dialog focus; the CLI remains an adapter over existing commands. Consolidation is limited to genuinely shared mechanics and must not merge distinct authorities.

## 2. Work classification

### Invariants

- Existing retry budgets, jitter, Retry-After handling, cancellation, idempotency, and deadline semantics remain caller-owned.
- Existing notification state transitions, persisted text values, bounds, lease behavior, and per-service identity remain stable.
- TUI dialog identity, route payloads, docking, selection, wrapping, focus, and stale-completion behavior remain externally unchanged.
- Deletions require a workspace-wide caller and compatibility check; a pub item with no in-tree caller is not automatically safe to remove.

### Capabilities

- Share policy-neutral algorithms and mapping metadata where exact semantics match.
- Make list-row painting and selected completion handling use narrower, less duplicated TUI interfaces.
- Divide the CLI implementation into discoverable modules without changing its command surface.

### Infrastructure

- Reuse existing core/TUI test families and static guards; add a narrowly scoped regression guard only where an observed omission cannot be caught by existing evidence.

### Polish

- Remove verified dead stubs and planning-history comments, trim duplicated normative comment tables, and classify selected ignored operation results.

## 3. Non-goals

- No new product feature, provider, notification delivery route, TUI command, dialog, protocol variant, or database schema.
- No blanket deletion of public compatibility APIs, LSP timeout constants, allow attributes, best-effort sends, or let _ = sites.
- No unification of distinct retry policies, job and tool-program notification records, notification presentation routing, ListCursor wrap behavior, Dialog payload state, or CLI command ownership.
- No change to active TUI correctness work or other uncommitted worktree changes; implementers must reconcile shared files before taking ownership.
- No mass comment rewrite that removes live invariants or user-facing documentation.

## 4. Current state

The two read-only Goal 4 audits were captured at b2a08b80a. Representative findings were rechecked against the current tracked HEAD cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467 on 2026-12-17. Current evidence includes _ensure_*_used stubs in crates/codegg-core/src/jobs, a PayloadVariant::BashDispatch arm that must be distinguished from ExecutorKind::BashDispatch, parallel canonicalizers with different key rendering in src/context/mod.rs and src/permission/mod.rs, five caller-specific backoff implementations, overlapping lease/state mechanics in job and tool-program notification services, a single production adopter of components/list_paint.rs, hand-written dialog identity conversions, and the large CLI main.rs. The audit reports are evidence pointers, not proof of zero external consumers or compile-time deadness.

The existing TUI painter deliberately composes Lines so Paragraph retains wrapping; theme.rs uses ListCursor with ScrollPolicy::Wrap and is a documented exception. Dialog and DialogType are non-bijective: Help carries a route, and AgentsInfo differs from the Agents management surface. The CI/TUI/vocabulary changes that were uncommitted at audit time landed before review; the plans were reviewed at clean HEAD b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde on 2026-12-18 and must revalidate their inventories at implementation time.

## 5. Target architecture

Keep domain and presentation authorities explicit. A small deterministic capped-exponential helper may be shared, while callers continue to apply their own jitter and limits. A shared canonicalization walker may parameterize the key-encoding rule and must reproduce both existing outputs byte-for-byte. A narrow notification lease/state core may serve the job and tool-program adapters without owning their records or stores. TUI list boxes reuse the painter only when their current rendering contract matches it. Dialog construction, identity conversion, and docking derive from one explicit mapping source with documented partial/lossy cases. CLI modules are organized by command family while main.rs retains argument parsing and dispatch boundaries as appropriate.

## 6. Dependency graph

```text
M001 dead-code and comment audit
  |
  +--> M002 shared primitives
  +--> M003 notification lease/state core
  +--> M004 list painter and completion facade
  +--> M005 CLI decomposition and TUI hygiene
            |
            `--> M006 dialog identity map (after the TUI baseline is reconciled)
```

M001 is an operationally independent cleanup; it is shown first to require a verified deletion inventory. M002, M003, M004, and M005 have no hard code dependency on M001 and may be sequenced independently. M004 to M006 is a soft sequencing preference only. All milestones require an implementation-time baseline check; TUI work has an operational dependency on coordinating current uncommitted changes.

## 7. Milestones

### Milestone 1 — Dead-code stubs and comment hygiene

Class: polish

Objective: remove only verified dead scaffolding and planning-history comment artifacts in the core/provider/root slice.

Dependencies: workspace-wide symbol/caller and compatibility review; no hard code dependency.

Deliverable boundary: implementation plan 001; no runtime or persisted behavior change.

User or operator value: less misleading maintenance surface and fewer false affordances.

Exit conditions: each deletion has caller evidence and compilation/test evidence; all retained compatibility cases are documented; comment budget is re-banked only by its sanctioned command.

Deferred work: public API removal without compatibility evidence and broad permission API redesign.

### Milestone 2 — Shared primitives consolidation

Class: infrastructure

Objective: extract only common mechanics from backoff, JSON canonicalization, and active MCP notification serialization.

Dependencies: existing caller-specific behavior tests; no schema or protocol dependency.

Deliverable boundary: implementation plan 002; no change to retry budgets, bytes hashed, or MCP wire shape.

User or operator value: one implementation for shared mechanics without policy drift.

Exit conditions: caller-specific output fixtures and schedules remain unchanged; active local and remote MCP notifications serialize identically; non-equivalent variants stay separate.

Deferred work: generalized retry policy, RetryContext ownership, and permission query redesign.

### Milestone 3 — Durable notification lease/state core

Class: infrastructure

Objective: share the bounded state/lease mechanics used by job and tool-program notifications while retaining distinct service records and persistence adapters.

Dependencies: existing durable transition and restart evidence; no hard dependency on M002.

Deliverable boundary: implementation plan 003; no table merge or migration unless an independently reviewed decision authorizes it.

User or operator value: fewer opportunities for state/lease behavior to diverge.

Exit conditions: existing states, persisted tokens, caps, lease expiry, idempotency, and restart reconciliation remain equivalent under focused and contention tests.

Deferred work: presentation notifications and cross-session delivery.

### Milestone 4 — TUI list painter and completion facade

Class: polish

Objective: adopt the shared row painter where semantics match and replace selected primitive-heavy apply pass-throughs with typed completion inputs.

Dependencies: current painter and tui_render families; coordinate on the current TUI worktree before implementation.

Deliverable boundary: implementation plan 004; no visual contract, wire, or command catalog changes.

User or operator value: consistent list behavior and a smaller completion boundary.

Exit conditions: selected style, viewport, wrapping, scroll, row budget, and completion ordering remain unchanged; exceptions are named.

Deferred work: broad reduction of every too_many_arguments annotation.

### Milestone 5 — CLI decomposition and TUI hygiene

Class: polish

Objective: split CLI implementation by command group and address bounded TUI comment/dead-shim/ignored-result findings.

Dependencies: stable command surface; toast disposition contract for any justified user-facing failure report.

Deliverable boundary: implementation plan 005; file moves and per-site hygiene only.

User or operator value: easier ownership discovery and fewer silent misleading comments or failure paths.

Exit conditions: CLI help/flags/output/exit behavior and TUI behavior remain stable; every ignored result has an explicit disposition; comment guard and budget pass.

Deferred work: global let _ = cleanup and broad TUI source-file decomposition.

### Milestone 6 — Dialog identity single-source map

Class: infrastructure

Objective: centralize dialog construction and identity correspondence while preserving payload-bearing and intentionally partial mappings.

Dependencies: reconciled TUI baseline; soft sequencing after M004.

Deliverable boundary: implementation plan 006; no new dialog or docking target.

User or operator value: fewer drift points for dialog focus and panel docking.

Exit conditions: exhaustive mapping and docking tests cover every live identity and explicit non-docking case; HelpRoute, AgentsInfo, Control, Team, and Queue semantics remain correct.

Deferred work: replacing distinct semantic types where their responsibilities are not isomorphic.

## 8. Cross-cutting requirements

### Storage and migration

No schema migration is planned. Notification state text and existing database tables are compatibility boundaries. If consolidation requires a different persisted representation, stop and obtain a reviewed migration design.

### Protocol and compatibility

No protocol or CLI surface change is planned. Keep public compatibility shims until workspace and external compatibility policy is established. Preserve exact JSON serialization and command output.

### Security and authorization

Do not bypass ToolBroker, permission evaluation, daemon command ownership, or existing toast/redaction rules while extracting helpers or CLI handlers.

### Concurrency, cancellation, and recovery

Notification lease work must preserve compare-and-set transition behavior, expiry and duplicate-delivery semantics. Retry helper callers retain cancellation, deadlines, retry caps, and side-effect safety.

### Observability and audit

Ignored results must be classified as intentional best effort or surfaced through an existing diagnostic/notification route. Do not invent a toast for a path whose disposition is not accepted.

### Performance and resource use

Helpers must not add clones or allocations on hot paths without evidence. List painter adoption must preserve bounded row work.

### Documentation and operations

Update the architecture or skill only if a contract changes; otherwise keep changes local and cite the authoritative behavior. Re-bank comment budget using scripts/check_comment_budget.py --bank after comment-only trims.

## 9. Verification strategy

Use exact current caller searches before deletion; focused module tests for every shared helper; property/fixture tests for canonical byte output; caller-specific schedule tests; database-backed notification restart, idempotency, lease expiry, and contention tests; existing TUI render, dialog routing, focus, docking, and CLI surface families. Run scoped static guards and a workspace type check after the individual milestones. No broad feature sweep is needed unless a dependency changes. A plan is not closed on compilation alone.

## 10. Risks and decision points

- Removing pub items without external consumer evidence may be a compatibility break; stop rather than infer safety from internal grep.
- Retry and canonicalization implementations look similar but encode different policy and byte-level semantics.
- Notification states are persisted and claim transitions are concurrency-sensitive.
- A ListCursor user may have custom row semantics; retain the custom painter when equivalence is not proven.
- Dialog and DialogType are not bijective. If one mapping source cannot represent payload and identity semantics cleanly, retain both types and centralize only the correspondence.
- Concurrent work must be preserved and reviewed before assigning overlapping files; the review baseline is clean at b8cb8e4d6.

## 11. Completion definition

All six proposed milestones are either implemented with closure evidence or explicitly superseded; every accepted change preserves the scoped contracts; all required tests/guards run and their exact results are recorded; unresolved public compatibility or ownership decisions remain blocked and named rather than silently removed.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| 1 | closed 2026-12-18 | plans/implementation/maintainability-quality-corrective/001-dead-code-stubs-and-comment-hygiene.md | `plans/closure/maintainability-quality-corrective/001-status.md` | Closed at d84e958ff; public APIs retained |
| 2 | closed 2026-12-18 | plans/implementation/maintainability-quality-corrective/002-shared-primitives-consolidation.md | `plans/closure/maintainability-quality-corrective/002-status.md` | Closed at 3c04883ca; egglsp restart helper retained separate (cycle) |
| 3 | closed 2026-12-18 | plans/implementation/maintainability-quality-corrective/003-durable-notification-lease-state-core.md | `plans/closure/maintainability-quality-corrective/003-status.md` | Closed at 6ead16599; shared state/lease core with per-service records/table/SQL retained |
| 4 | closed 2026-12-18 | plans/implementation/maintainability-quality-corrective/004-tui-list-painter-and-facade-consolidation.md | `plans/closure/maintainability-quality-corrective/004-status.md` | Closed at 28a0ec4b8; keybind/tree/theme retained with named reasons |
| 5 | closed 2026-12-18 | plans/implementation/maintainability-quality-corrective/005-cli-decomposition-and-tui-hygiene.md | `plans/closure/maintainability-quality-corrective/005-status.md` | Closed at fe5ed399a; CLI help/parse/exit parity and 61 test identities preserved; 330 editor tests extracted; ignored projection/terminal results dispositioned; guard self-tests and quick pass |
| 6 | closed 2026-12-18 | plans/implementation/maintainability-quality-corrective/006-dialog-type-single-source-map.md | `plans/closure/maintainability-quality-corrective/006-status.md` | Closed at b5f42b060; one 59-row `dialog_map!` table generates both `From` conversions, `DialogType::dock_target`, and `ALL`; HelpRoute, Agent/AgentsInfo, Control/Team, Queue semantics preserved; focused tests, `tui_render` 126, TUI lib 3,952 pass/3 known baseline failures/1 ignored, quick, fmt, boundary and budget guards pass; scoped/full/hosted/push skipped per local rule |

## Source verification

2026-12-17 — checked the Goal 4 audits and audit notes against current source at HEAD cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467; inspected the relevant notification, retry, canonicalization, dead-code, MCP, TUI painter, dialog mapping, CLI, and ignored-result symbols. Audit baselines were b2a08b80a; no Cargo, build, test, verify, or formatting command was run.

2026-12-18 — reviewed M001–M006 and promoted the roadmap to active with every milestone ready for handoff at clean HEAD b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde: rechecked each plan's named symbols and paths, corrected M002's dependency scoping (`codegg-core` depends on `egglsp`, so `egglsp` cannot use the `codegg-core` helper without a cycle), fixed roadmap anchors and stale uncommitted-worktree notes, and confirmed no ADR is required because no authority, protocol, persistence, or user-visible contract changes. No Cargo, build, test, verify, or formatting command was run during review.

2026-12-18 — M001 closed at implementation `d84e958ff` with `plans/closure/maintainability-quality-corrective/001-status.md`: removed verified dead stubs/wrappers and named history comments, retained public compatibility surfaces, passed focused tests and comment bank/guard; M002–M006 remain ready for handoff and no downstream plan was blocked on M001.

2026-12-18 — M002 closed at implementation `3c04883ca` with `plans/closure/maintainability-quality-corrective/002-status.md`: added policy-neutral `codegg_core::backoff::capped_exponential` for the four root callers (provider turn, CI watch, eggwork, ToolBroker) while keeping `egglsp::restart::backoff_delay` separate for the dependency direction; shared the canonical JSON walker with bare/quoted encodings; shared the crate-private active MCP notification DTO; focused unit and integration subsets, `scripts/verify.sh quick`, boundary/format/budget guards passed. M003–M006 remain ready for handoff; no downstream plan depended on M002.

2026-12-18 — M003 closed at implementation `6ead16599` with `plans/closure/maintainability-quality-corrective/003-status.md`: added `codegg_core::notification_state` (six persisted state tokens and serde names, shared queue bounds defaults 16 / 300_000 / 8_192, pure lease-transition arithmetic) and adapted the job and Tool Program notification services while retaining separate records, tables, SQL CAS predicates, delivery content, and lifecycle authorities; public `JobNotificationState` and `NotificationState` remain compatibility aliases. Verification: core `notification_state` 3, scheduler job unit 15, tool unit 14, root lib `notification` filter 58, scheduler_jobs `job_notification` 15, tool_programs SQLite family 15; `scripts/verify.sh quick`, fmt, core boundary, comment/test-portfolio/legibility/planning/doc/skill guards pass; scoped/full/hosted skipped per local iteration rule. `architecture/overview.md` updated to `codegg-core` modules 65 and test functions 19,634; pre-existing `retry_count` restart persistence gap recorded low in closure §10. M004–M006 remain ready for handoff; no downstream plan depended on M003.

2026-12-18 — M004 closed at implementation `28a0ec4b8` with `plans/closure/maintainability-quality-corrective/004-status.md`: migrated queue, research runs list, review file list, and security-review list to the shared `paint_list_rows` painter while retaining `keybind.rs`, `tree.rs`, and `theme.rs` on custom row policies for named behavior reasons; before/after styled frames at narrow and normal widths are byte-identical. Replaced the primitive-heavy `App::apply_presence_snapshot` and `App::apply_observe_subscribed` facades with frontend-local typed `PresenceSnapshotCompletion` and `ObserveSubscribedCompletion` inputs and routed dispatch, no-core paths, and in-tree callers through them without changing `TuiCommand`, wire DTOs, stale-request handling, or reconnect epochs. Verification: list_paint 8, dialogs 571 pass/1 ignored, four focused painter tests 1 each, presence 2, observe 10, `tui_render` 126, affected `core_daemon` link test 1; full TUI lib 3,937 pass/3 pre-existing baseline failures/1 ignored; `scripts/verify.sh quick`, fmt, boundary, comment/test-portfolio/legibility/planning/doc/skill guards pass; scoped widens to the workspace and was skipped per the local quick-iteration rule. `architecture/overview.md` test functions moved to 19,643; pre-existing queue-copy, observe-lifecycle, and TUI-lib baseline failures are recorded low in closure §10. M005–M006 remain ready for handoff; no downstream plan depended on M004.

2026-12-18 — M005 closed at implementation `fe5ed399a` with `plans/closure/maintainability-quality-corrective/005-status.md`: `crates/codegg-cli/src/main.rs` 6,724 → 1,531 lines with twelve command-family modules and seven crate-root test module files while preserving Clap definitions, dispatch, help/completions/parse/exit output and all 61 test identities; extracted 330 editor tests to `commands/editor_tests.rs`; replaced historical comment drift and the duplicated keybinding table with the `architecture/tui.md` pointer; dispositioned projection and terminal ignored results with 8 new TUI tests; removed the stale `GitSidebarState` allowance and retained the documented `PluginUiRenderer` alias. `rust_test_scan.py` now recognizes exact file-level `#![cfg(test)]`; three guards follow moved doctor/daemon/exec modules and the `edit` spawn site is classified in `docs/execution-ownership.toml`. Verification: CLI 44+17, 330 editor, `tui_render` 126, focused projection/terminal tests, guard self-tests, `scripts/verify.sh quick` 149 guards, fmt, boundary, test-ownership and budgets pass; scoped/full/hosted/push skipped per local rule; `architecture/overview.md` test functions moved to 19,651; M006 remains ready for handoff.

2026-12-18 — M006 closed at implementation `b5f42b060` with `plans/closure/maintainability-quality-corrective/006-status.md`: added the single 59-row `dialog_map!` table in `crates/codegg-tui/src/dialog_map.rs` generating both `Dialog`/`DialogType` conversions, `DialogType::dock_target`, and the test `ALL` inventory; removed the hand-written conversions and incomplete 54-case round-trip test; delegated `App::dock_target`; preserved HelpRoute construction and lossy projection, AgentsInfo/Agent identity split, distinct Control/Team panels, and non-docking Queue/None targets; added 6 mapping, 1 focus-stack, and 1 panel-mount tests (retired 1; test functions 19,658); updated `architecture/tui.md` and `.opencode/skills/tui/SKILL.md` together, `architecture/overview.md`, and banked comment/test-portfolio budgets. Verification: focused `dialog_map` 6, focus 10, panels 6, `tui_render` 126, full TUI lib 3,952 pass/3 known baseline failures/1 ignored, `scripts/verify.sh quick`, fmt, boundaries and guards pass; scoped/full/hosted/push skipped per local rule. All six milestones are now closed; no ADR or wire/storage/config change.
