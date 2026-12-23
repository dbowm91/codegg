# Maintainability and Quality Milestone 005 — CLI Decomposition and TUI Hygiene

Status: closed 2026-12-18 — closure `plans/closure/maintainability-quality-corrective/005-status.md`

Repository baseline: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde (review baseline 2026-12-18; original Goal 4 audit baseline cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467); worktree clean at review.

Source roadmap:

- plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-5--cli-decomposition-and-tui-hygiene

Long-term requirements:

- plans/000-long-term-specification.md#4-architectural-principles
- plans/000-long-term-specification.md#25-tui-target-behavior
- plans/001-terminology-and-domain-model.md#16-frontend-input-terms

Applicable ADRs:

- None proposed; preserve CLI and TUI behavior.

Primary class: polish

## 1. Objective

Decompose the CLI monolith into command-family modules and perform a bounded TUI hygiene pass: remove historical planning commentary and duplicated normative comment tables, resolve selected dead shim/allow candidates, extract a large editor test module where mechanically safe, and classify a short list of ignored consequential results.

## 2. Why this milestone is ready

crates/codegg-cli/src/main.rs is a single large file with command definitions, handlers, dispatch and tests; the existing client/ module proves the binary can own private module seams. The TUI already has extracted test module precedents. The audit names specific comment and ignored-result candidates. This is appropriate for a bounded plan, but must remain behavior-preserving and avoid broad file decomposition.

## 3. Current implementation evidence

crates/codegg-cli/src/main.rs is approximately 6,725 lines and contains the Commands enum, main, command handlers such as launch_tui, run_daemon and cmd_tool_advisor, and inline test modules. Current TUI examples include extracted command_route_tests.rs and app/slash_completion_tests.rs. Comment hotspots include app/input.rs duplicating keybinding guidance, components/dialogs/panel_manager.rs, chat.rs, composer_claims.rs, commands/transcript_follow.rs, and historical clauses in editor.rs. components/plugin_renderer.rs is a compatibility re-export shim; app/state/session.rs has an allow(dead_code) impl candidate. App projection envelope application and interactive terminal queue_input, queue_resize, and focus results are ignored at specific sites. Their intent is not established by grep alone.

## 4. Invariants that must not regress

- CLI flags, aliases, Clap help, defaults, exit codes, output, config resolution, authentication, and daemon ownership remain unchanged.
- File moves preserve function visibility, initialization order, tracing, feature gates, and test identity.
- Comment cleanup retains current behavioral/security rationale and removes only historical or duplicated normative material.
- Best-effort terminal sends remain best effort where intended; consequential failure is surfaced only through an existing accepted diagnostic route.
- No new toast surface without its existing disposition and manifest updates.

## 5. Scope

### In scope

- Extract CLI handlers into focused private modules organized by subcommand family after mapping the current dependency graph.
- Extract the editor inline tests into a nearby test module following existing patterns if this does not change test registration or fixtures.
- Trim planning/workorder references and replace the duplicated app/input.rs keybinding table with a pointer to architecture/tui.md.
- Audit and disposition the named ignored projection and terminal operation results.
- Remove PluginUiRenderer shim or dead-code allow only after workspace-wide reference checks and compatibility review.

### Explicitly out of scope

- Rewriting Clap command structure, changing defaults/flags, changing server/client behavior, or broad extraction of all TUI app/command code.
- Deleting all let _ = sites, changing accepted toast dispositions, or altering the authoritative keybinding documentation.
- Source changes to the other worker’s uncommitted files.

## 6. Required production changes

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None. Preserve the existing command and daemon request shapes.

### Runtime and concurrency

Move handlers without changing spawn, cancellation, logging, or daemon lifecycle behavior. For ignored results, classify exact error types and timing; retain best-effort behavior for expected closed/stale channels, and route genuine user-impacting failures through an existing diagnostic path.

### Frontend or operator surface

Keep command output, CLI help, status codes, and TUI interaction stable. No new user-visible message unless already permitted by the toast policy.

### Security and authorization

Keep authentication, command authorization, and daemon-owned execution at existing seams. The refactor cannot introduce direct process execution or bypass ToolBroker.

### Documentation and static guards

Remove only duplicated or historical comments; maintain architecture/tui.md as the keybinding contract. Re-bank comment budget using its sanctioned writer. Update writer/toast disposition manifests only if a production site is truly added or removed and the owning procedure requires it.

## 7. Ordered work packages

### Work package A — Map and split CLI ownership

Intent: shrink main.rs while keeping argument parsing and command dispatch legible.

Required changes: inventory private types shared by handlers; create command-family modules with narrow visibility; move handlers and associated unit tests; preserve command enum and dispatch logic unless a pure move requires small wiring changes.

Acceptance evidence: Clap snapshots/help, command parse tests, output and exit behavior tests, and exact test identities remain stable.

### Work package B — Extract selected TUI tests and trim comment artifacts

Intent: separate long test blocks and remove comment drift.

Required changes: extract commands/editor.rs tests following the existing test module pattern; remove milestone/history clauses; replace the duplicated keybinding table with the canonical architecture pointer; preserve live invariants and source citations.

Acceptance evidence: family test membership is unchanged; docs/test-ownership.toml retains the current crates/codegg-tui/src/** ownership in tui_render unless a verified move requires a deliberate manifest change; comment guard and sanctioned budget check pass; keybinding documentation remains authoritative.

### Work package C — Audit ignored operation results

Intent: make deliberate failure disposition explicit at only the named sites.

Required changes: inspect projection envelope application and interactive terminal input, resize, and focus operations; determine which outcomes are expected best effort, stale state, or actionable failure; add no new notice without toast policy/manifest authorization.

Acceptance evidence: tests assert the selected failure outcome and no failure is silently converted to success; expected best-effort cases are documented at the callsite.

### Work package D — Recheck compatibility shim candidates

Intent: avoid retaining false compatibility scaffolding or deleting a real public alias.

Required changes: search PluginUiRenderer and GitSidebarState references across code, tests, docs, and features; remove only if internal/external compatibility policy permits.

Acceptance evidence: no unresolved consumer; compile/type-check confirms no replacement import is needed.

## 8. Failure, cancellation, restart, and contention semantics

File extraction must not alter daemon startup/shutdown, task spawning, cancellation, or command failure propagation. For terminal operations, preserve queued bytes on transient no-client conditions where current code re-queues them; distinguish a dead terminal from a race. Projection failures must preserve current resync/replay semantics. Do not change error recovery as a side effect of moving modules.

## 9. Compatibility and migration

No schema or wire migration. CLI surface is user-facing and must remain byte/behavior compatible unless an independently approved change says otherwise. Public re-export shims are retained until the API compatibility policy and all consumers are known. Test extraction preserves the same integration family and filtering identity.

## 10. Required tests

### Focused unit tests

Run CLI parse/help/output tests; terminal state tests for queueing, resize, and focus outcomes; projection controller error/resync tests; extracted editor tests.

### Integration tests

Run the current CLI integration families and TUI route/render families affected by the moved modules.

### Restart and recovery tests

Keep daemon reconnect and projection replay/resync coverage; file moves must not alter startup reattachment.

### Contention and cancellation tests

Keep terminal process close/reconnect races and command cancellation behavior; test stale completion conditions where an operation is user-visible.

### Security and negative tests

Run CLI auth/config refusal and command ownership guards; ensure no subprocess or daemon mutation path changes owner.

### Migration and compatibility tests

No migration. Compare CLI help/parse fixtures and public shim references before/after.

## 11. Required verification commands

```bash
cargo test -p codegg-cli
cargo test -p codegg-tui --test tui_render -- tui_render
cargo test -p codegg-tui --test command_route -- command_route
python3 scripts/check_comment_budget.py --bank
scripts/verify.sh scoped
```

Reconfirm integration family/member names before execution. These are future verification requirements; no tests, formatters, builds, or verify scripts ran during planning.

## 12. Documentation updates

Use architecture/tui.md as the only normative keybinding table. Update command docs only if the command surface changes; a mechanical split must not require a user-facing doc change. Update affected doc facts with source verification if changed.

## 13. Acceptance criteria

- CLI main.rs delegates to focused modules with unchanged flag/help/output/error semantics.
- Extracted tests remain in the same expected family and verify the same behavior.
- TUI comment artifacts and duplicated keybinding table are removed without dropping live invariants.
- The four named ignored-result families have an explicit best-effort/error disposition and appropriate evidence.
- Shim/allow cleanup is evidence-backed; no unrelated working-tree files change.

## 14. Stop conditions

- A moved function requires widening visibility across an architectural boundary or changes initialization order.
- Clap output, command dispatch, daemon lifecycle, or test ownership changes unexpectedly.
- A discarded result lacks enough evidence to distinguish stale/best-effort from user-impacting failure.
- A new toast is proposed without disposition authority, or deleting a shim may break external consumers.
- Work conflicts with current uncommitted TUI/CI changes.

## 15. Closure evidence required

Record before/after CLI help/parse/output evidence, module move inventory, affected test family/member commands, behavior of each ignored result including error branches, shim caller search, comment guard and budget, scoped verification, and confirmation that unrelated worktree changes were preserved.

## 16. Handoff notes

The review baseline is clean at `b8cb8e4d6`; the CI/TUI/vocabulary changes that were uncommitted at audit time are committed. Revalidate the CLI and TUI baseline at implementation time. Do not treat grep counts as proof that an ignored result or public alias is dead. Keep module moves mechanical and small.

## Source verification

2026-12-17 — checked CLI module/file structure and test modules, TUI comment/painter ownership, plugin alias and allow references, projection result discards, and interactive terminal queue/resize/focus sites. No Cargo, build, test, verify, or formatting command was run.

2026-12-18 — reviewed and promoted to `ready for handoff` at clean HEAD `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`: rechecked `crates/codegg-cli/src/main.rs` (6,724 lines) with only the `client/` module seam, the extracted `command_route_tests.rs` and `app/slash_completion_tests.rs` precedents, `commands/editor.rs` inline tests, `PluginUiRenderer` re-export in `components/plugin_renderer.rs`, `GitSidebarState`'s `allow(dead_code)` impl, and the named interactive-terminal/projection ignored-result sites. No CLI surface change and no ADR required.

2026-12-18 — closed at implementation `fe5ed399a` with `plans/closure/maintainability-quality-corrective/005-status.md`: `crates/codegg-cli/src/main.rs` 6,724 → 1,531 lines with twelve command-family modules and seven crate-root test module files; CLI help/completions/parse/exit captures and all 61 test identities unchanged, CLI 44+17 pass. Extracted 330 editor tests to `commands/editor_tests.rs`, removed historical/planning comment drift, replaced the duplicated keybinding table with the `architecture/tui.md` pointer, dispositioned projection and terminal ignored results with 8 new TUI tests, removed the stale `GitSidebarState` allow, and retained `PluginUiRenderer` with compatibility rationale. Updated `rust_test_scan.py` for exact file-level `#![cfg(test)]`, followed moved doctor/daemon/exec paths in three guards, added the `edit` spawn site to `docs/execution-ownership.toml`, banked comment/test budgets, and passed `scripts/verify.sh quick` (149 guards), fmt, boundary, guard self-tests, `tui_render` 126, and focused TUI runs. `command_route` has no family in this tree; scoped/full/hosted/push skipped per local rule. No ADR or wire/storage/config change.
