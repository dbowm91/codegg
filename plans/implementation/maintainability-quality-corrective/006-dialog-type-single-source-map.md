# Maintainability and Quality Milestone 006 — Dialog Type Single-Source Map

Status: closed 2026-12-18 — closure plans/closure/maintainability-quality-corrective/006-status.md

Repository baseline: b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde (review baseline 2026-12-18; original Goal 4 audit baseline cd5f4db244147d8c9ba23fd0bbc9ce95c5dee467); worktree clean at review.

Source roadmap:

- plans/subsystems/maintainability-quality-corrective-addendum.md#milestone-6--dialog-identity-single-source-map

Long-term requirements:

- plans/000-long-term-specification.md#25-tui-target-behavior
- plans/001-terminology-and-domain-model.md#16-frontend-input-terms
- plans/001-terminology-and-domain-model.md#17-review-checklist

Applicable ADRs:

- None proposed if this remains a frontend-local mapping refactor.

Primary class: infrastructure

## 1. Objective

Centralize the correspondence between Dialog presentation state, DialogType focus identity, and optional docking behavior so one semantic mapping cannot silently drift across conversion impls and App::dock_target. Keep distinct types where they carry different information or responsibilities.

## 2. Why this milestone is ready

Current source has Dialog in app/types.rs, DialogType in components/component.rs, hand-written From conversions in both directions, Dialog::is_open, and an independent dock_target match. Existing comments and tests already document important distinctions. A declarative mapping or generated conversion is a bounded refactor, but the values are not bijective and cannot safely be collapsed into one enum without preserving payloads and identity semantics.

## 3. Current implementation evidence

components/component.rs defines DialogType and From<DialogType> for Dialog; app/types.rs defines Dialog, its is_open match, and the reverse From<Dialog> for DialogType implementation. App::dock_target separately maps only selected DialogType values to SidePanelId. Dialog::Help carries HelpRoute while DialogType::Help is an identity token; Dialog::AgentsInfo maps to DialogType::Agent while Dialog::Agents maps to DialogType::Agents; Control and Team are separate identities; Queue deliberately has no dock target. These distinctions are documented in comments and have focus/docking tests in components/dialogs and commands/panels.

## 4. Invariants that must not regress

- HelpRoute remains attached when a help dialog is created; converting to an identity must not fabricate or discard request data unexpectedly.
- AgentsInfo remains the text report identity and Agents remains the management surface identity.
- Team and Control remain distinct dock targets; Queue remains modal/non-docking.
- All existing Dialog variants remain accounted for by is_open and conversion logic.
- Docking continues to move the live widget and its state; no duplicate component is created.
- Focus stack identity semantics and active_dialog_type remain stable.

## 5. Scope

### In scope

- Build an explicit mapping inventory for every Dialog and DialogType variant and document intentionally partial or many-to-one mappings.
- Centralize constructors, identity conversion, and optional dock target metadata in one source where practical.
- Keep payload-bearing Dialog variants and specialized types distinct where a single enum would erase information.
- Add exhaustive mapping/focus/docking tests and a guard only if existing exhaustive mechanisms do not cover the mapping.

### Explicitly out of scope

- Adding/removing dialogs, changing their modal behavior, or changing which panel owns a dockable dialog.
- Replacing both enums with one enum if that conflates payload, presentation, and focus identity.
- Refactoring panel ownership, component rendering, commands, or generic TUI state beyond the map.

## 6. Required production changes

### Core/domain

None.

### Storage and migrations

None.

### Protocol and DTOs

None. Dialog identities are frontend-local.

### Runtime and concurrency

No lifecycle change. FocusManager and panel host continue to own the active component and dock operation.

### Frontend or operator surface

Use one declarative mapping descriptor or equivalent single source to derive conversion and optional docking metadata. Preserve explicit constructors for payload-bearing variants and report identities. Do not use a false total/bijective table; include explicit absence for non-docking identities.

### Security and authorization

None; this is not an authorization or command surface.

### Documentation and static guards

Update code comments documenting semantic identity and non-bijective cases. Update architecture/tui.md and .opencode/skills/tui/SKILL.md only if a frontend contract changes; otherwise no contract doc update is needed.

## 7. Ordered work packages

### Work package A — Inventory and characterize mappings

Intent: distinguish actual duplication from intentional separation.

Required changes: enumerate every Dialog and DialogType variant, conversion result, HelpRoute default, info-dialog identity, dock target, non-dockable value, and is_open case. Record any variant with no inverse.

Acceptance evidence: reviewed table includes Help, AgentsInfo/Agents, Control/Team, Queue, and None explicitly.

### Work package B — Introduce the single mapping source

Intent: remove parallel hand-maintained conversion/docking lists where a source can safely drive them.

Required changes: add one mapping definition and derive conversions/dock metadata or generate exhaustive matches from it; keep payload construction and any irreducibly distinct identity rules explicit. Retain the separate enum types if needed.

Acceptance evidence: no duplicate mapping list remains without a documented reason; compiler exhaustiveness or a map test detects a newly added variant.

### Work package C — Prove focus, route, and docking behavior

Intent: verify user-visible surfaces and identity routing.

Required changes: add conversion round-trip/partial-map tests, help route preservation tests, agent report vs manager tests, control/team dock tests, Queue non-docking tests, and representative focus stack tests.

Acceptance evidence: all existing component, command route, and panel docking tests pass without changed snapshots or behavior.

## 8. Failure, cancellation, restart, and contention semantics

There is no persistence or concurrency change. A mapping lookup for an unknown/unsupported identity must fail closed or remain explicitly non-dockable; do not silently default to an unrelated panel. Closing or docking continues to operate on the same FocusManager-owned widget and preserve its view state.

## 9. Compatibility and migration

No durable or wire compatibility. Keep public frontend enum variants and methods callable unless all workspace users are migrated. Preserve intentionally lossy identity projection as an explicit API rather than silently consuming a payload-bearing Dialog value.

## 10. Required tests

### Focused unit tests

Test every conversion source, explicitly partial mappings, is_open exhaustiveness, HelpRoute retention, and dialog identity distinctions.

### Integration tests

Run dialog focus and command-route integration members plus panel docking tests in the TUI test family.

### Restart and recovery tests

None; retain any existing app reconstruction behavior for modal route state.

### Contention and cancellation tests

No concurrent state change; preserve existing close/dock races and stale widget handling if covered.

### Security and negative tests

Test unknown/non-dockable identities do not resolve to a panel by default.

### Migration and compatibility tests

No migration. Compile all workspace users of Dialog and DialogType; no protocol or persisted representation changes.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib
cargo test -p codegg-tui --test tui_render -- tui_render
cargo check -p codegg-tui
scripts/verify.sh scoped
```

Reconfirm current test family/member names when implementing. These commands were not run during plan authoring.

## 12. Documentation updates

Keep concise comments for intentional non-bijective mappings. No user-facing docs change is needed unless the actual focus/docking contract changes; if changed, update architecture/tui.md and the matching TUI skill together.

## 13. Acceptance criteria

- Dialog construction, focus identity, and docking metadata share one authoritative mapping source where semantics permit.
- All current dialog variants remain supported and intentionally partial conversions are explicit.
- HelpRoute, AgentsInfo/Agents, Control/Team, Queue, and widget identity behavior remain unchanged.
- Tests fail when an unmapped Dialog or DialogType variant is introduced.

## 14. Stop conditions

- One mapping source cannot represent route payloads without information loss.
- A new mapping would change docking, focus, modal state, or dialog identity.
- Any consumer relies on a public conversion behavior that would become source-incompatible.
- Required architectural ownership changes appear; stop and request ADR/contract review instead of proceeding.

## 15. Closure evidence required

Record the complete variant-to-construction-to-identity-to-dock matrix; explicit lossy/partial cases; focus/docking test results; current callsite compile check; guard behavior if changed; and confirmation of unchanged TUI behavior and no wire/storage change.

## 16. Handoff notes

The review baseline is clean at `b8cb8e4d6`; revalidate the TUI baseline at implementation time. Do not merge Dialog and DialogType by name alone. Prefer one source of mapping metadata with distinct payload types over a superficially smaller but lossy enum.

## Source verification

2026-12-17 — inspected Dialog and DialogType definitions/conversions, App::dock_target, info-dialog identity, focus and panel test locations, and the current TUI worktree status. No Cargo, build, test, verify, or formatting command was run.

2026-12-18 — reviewed and promoted to `ready for handoff` at clean HEAD `b8cb8e4d6eb6e1e054923e6cc5ea74107f5d6fde`: rechecked `Dialog` (`app/types.rs`), `DialogType` and both `From` impls (`components/component.rs`), and `App::dock_target` (`app/mod.rs`), confirming the non-bijective `Agent`/`Agents`, payload-bearing `Help` (`HelpRoute`), `Control`/`Team`, and non-docking `Queue` distinctions. Frontend-local refactor only; no ADR required.

2026-12-18 — closed at implementation `b5f42b060` with `plans/closure/maintainability-quality-corrective/006-status.md`: added `crates/codegg-tui/src/dialog_map.rs` (59-row `dialog_map!` generating both `From` conversions, `DialogType::dock_target`, and test `ALL`), removed the hand-written conversions and incomplete 54-case test from `components/component.rs`, and delegated `App::dock_target`; preserved HelpRoute construction/lossy projection, AgentsInfo/Agent identity split, distinct Control/Team panels, and non-docking Queue; added 6 mapping, 1 focus-stack, and 1 panel-mount test (retired 1; 19,658 total); updated `architecture/tui.md`, `.opencode/skills/tui/SKILL.md`, `architecture/overview.md`, and banked comment/test-portfolio budgets; `tui_render` 126, focused tests, TUI lib 3,952 pass/3 known baseline failures/1 ignored, `scripts/verify.sh quick`, fmt, boundaries and guards pass; scoped/full/hosted/push skipped per local rule; no ADR or wire/storage/config change.
