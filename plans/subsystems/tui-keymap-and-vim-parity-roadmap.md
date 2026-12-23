# TUI Keymap and VIM Parity Roadmap

Status: closed (2026-12-20)

Long-term references:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#phase-4--multi-project-and-multi-session-tui`

Related ADRs:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`
- `plans/adrs/ADR-0042-composer-normal-mode-key-ownership.md`
- `plans/adrs/ADR-0100-contextual-space-menu-replaces-composer-hint-row.md`

Originating directive: workorder 6 at
`/Users/davidbowman/projects/screenshots/workorder6/work_order_6.md`.

## 1. Purpose and ownership boundary

This subsystem owns the frontend keymap configuration model and resolver, generated
keybinding help, the editor's configurable Normal-mode action surface, and the separate
VIM motion/profile layer with its global switch.

It consumes the existing command catalog, `ConfigDelta`/config-write authority, editor
document controller/selection/edit primitives, panel/focus routing and the existing
`vim_mode` config key. It does not own daemon storage, LSP, permissions, terminal key
forwarding, or new Git/agent functionality.

## 2. Work classification

### Invariants

- Focused terminal/PTY keystrokes are never rewritten or intercepted.
- Insert-mode printable text integrity is preserved in every profile; Helix mode remains
  the default and its behavior does not regress when VIM mode is off.
- One pending-prefix state machine in the editor; no second prefix field.
- Config diagnostics never panic and never leave an unknown/conflicting binding active.
- Mode switching is immediate, global and persisted; config writes stay inside config-write
  authority.

### Capabilities

- Focus/mode-scoped Helix-format `editor.toml` across global, editor, composer and panel with
  configurable editor Normal-mode chords/sequences and space menus.
- Conflict/unknown diagnostics and help generated from active bindings.
- First-class VIM profile in the editor (Normal/Visual/Insert, motions, operators, text
  objects, counts, registers, undo/redo, search/ex) plus TUI VIM alternatives.
- `/vim`, `:vim`, `/helix`, `/hx`, `:helix`, `:hx` switching with persistence.

### Infrastructure

- `codegg-config` scoped keymap model/parser and flattening for frontends.
- One TUI resolver + action catalog used by dispatch, config validation, help and palette.
- VIM grammar module integrated with the existing editor buffer key outcomes and undo/edit funnels.

### Polish

- Added/updated documentation of config grammar, action names, VIM coverage, diagnostics and
  source verification notes; guard updates where contracts change deliberately.

## 3. Non-goals

- Desktop widget binding adoption (only shared parser/resolver wiring).
- Terminal/PTY/shell key remapping.
- Changing Helix's stock built-in key defaults beyond adding configurability.
- New daemon RPCs or storage migrations.
- Macros or full Vimscript; parity covers practical stock VIM motion/keybinding behavior.

## 4. Current state

- `codegg-config/src/editor.rs` parses only `[keys.<mode>]` menus; `editor.toml` ships one
  `[keys.normal.space.q] a = "llm_insert"` binding.
- `crates/codegg-tui/src/editor_keymap.rs::EditorKeymap` wires only the space menu and rejects
  direct Normal chords and non-space menus with problems.
- `input.rs` has static `DEFAULT_BINDINGS`/`VIM_BINDINGS`, legacy `keybinds` overrides, a static
  help table, and a `vim_mode` toggle that affects TUI bindings/help but not editor motions.
- The editor's Helix dispatch tables and prefix grammar are guarded by
  `check_tui_editor_key_authority.py`, `check_tui_editor_prefix_state.py`,
  `check_tui_editor_leaf_authority.py` and `check_tui_editor_doc_drift.py`.

## 5. Target architecture

`editor.toml` -> `codegg-config::editor` scoped model (legacy + focus/mode layers) ->
`codegg-tui::editor_keymap::KeymapResolver` (action catalog + diagnostics + resolved maps) ->
editor key dispatch (Helix or VIM profile), app/composer/panel binding map, generated help,
and editor palette. The VIM grammar lives in a dedicated module (`editor_vim`), calling the
existing editor helpers/BufferKey funnel so text authority and undo/redo stay single-owner.

## 6. Dependency graph

```text
K001 unified keymap resolver and configurable editor Normal mode
    |
    +--> K002 VIM profile and global mode switch
    |          |
    |          `--> K003 tandem Helix/VIM parity audit (also consumes K001)
```

K002 depends on K001 (hard: config/action catalog); K003 depends on K001 and K002 (hard:
both layers exist; uses local `helix`/`vim` and `tui-test`).

## 7. Milestones

### Milestone 1 — Unified keymap resolver and configurable editor Normal mode

Class: capability + infrastructure

Objective: one focus/mode-scoped Helix-format keymap file and resolver across global, editor,
composer and panel; legacy overrides kept working; direct editor Normal bindings and sequences;
diagnostics; help generated from active bindings.

Dependencies: ADR-0106 accepted; none closed-code dependency.

Deliverable boundary: `plans/implementation/tui-keymap-and-vim-parity/001-unified-keymap-resolver.md`.

User value: a user edits `editor.toml` to rebind app, composer, panel or editor keys and sees
the change take effect and appear in help.

Exit conditions: custom config rebinding verified via tui-test; legacy editor.toml and
keybinds tests pass; help reflects active bindings; guards/focused tests/quick pass.

### Milestone 2 — VIM profile and global switch

Class: capability

Objective: separate VIM motion layer in the editor with broad stock parity and TUI VIM
alternatives, globally switchable via `/vim`, `:vim`, `/helix`, `/hx`, `:helix`, `:hx` and
persisted immediately.

Dependencies: K001 (hard).

Deliverable boundary: `plans/implementation/tui-keymap-and-vim-parity/002-vim-profile-and-global-switch.md`.

User value: VIM users get VIM muscle memory in the editor and TUI, and can switch profiles in
one session without editing files.

Exit conditions: tui-test proof of switching from composer and editor, only-VIM and
only-Helix motion behavior per profile, persistence across restart; focused tests pass.

### Milestone 3 — Tandem Helix and VIM parity audit

Class: capability correctness

Objective: audit both motion layers against stock helix and vim (driving local binaries and
codegg with tui-test where needed), add missing motions and fix defects, record evidence.

Dependencies: K001 and K002 (hard).

Deliverable boundary: `plans/implementation/tui-keymap-and-vim-parity/003-helix-and-vim-parity-audit.md`.

User value: stock Helix/VIM habits work without surprises in either profile.

Exit conditions: recorded audit matrix with local comparisons; discovered gaps fixed and
verified; no known outstanding defects from the audit; quick passes.

## 8. Cross-cutting requirements

### Storage and migration

No storage migration. `vim_mode` persists in the global config file through config-write.

### Protocol and compatibility

No daemon protocol change. Legacy `[keys.normal...]` and `codegg.jsonc` `keybinds` remain
supported.

### Security and authorization

Config writes validate paths/values through existing authority; no secrets; no terminal key
forwarding changes.

### Concurrency, cancellation, and recovery

Keymap/config reload and profile switch are synchronous frontend state transitions; shared
paths update atomically for the next keypress. Config write failure leaves the live switch and
reports the persistence error.

### Observability and audit

Config diagnostics are surfaced in existing problem/notice channels; help shows active profile.

### Documentation and operations

Update `docs/tui.md`, `architecture/tui.md`, affected skills with dated source verification.

### Verification strategy

Focused unit tests for parser/resolver/VIM grammar; guard updates; tui-test live receipts for
config rebind, profile switching and parity checks against local vim/helix.

## 9. Risks and decision points

- Editor key-authority/prefix-state guards model exact tables; new VIM/Keymap paths must be
  kept outside or deliberately added to guard contracts with self-tests.
- VIM parity is broad; the audit checklist bounds what is verified and records any deliberate
  divergence.
- The stale living-list paths for workorder 6/7 are handled without editing paths.

## 10. Completion definition

All three milestones closed with evidence, workorder 6 Goals 1–3 acceptance criteria met,
Goal 4 recorded locally with the standing no-push rule, docs/skills/guards updated, and
`scripts/verify.sh quick` green.

## 11. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| K001 | closed 2026-12-20 | `plans/implementation/tui-keymap-and-vim-parity/001-unified-keymap-resolver.md` | `plans/closure/tui-keymap-and-vim-parity/001-status.md` | — |
| K002 | closed 2026-12-20 | `plans/implementation/tui-keymap-and-vim-parity/002-vim-profile-and-global-switch.md` | `plans/closure/tui-keymap-and-vim-parity/002-status.md` | — |
| K003 | closed 2026-12-20 | `plans/implementation/tui-keymap-and-vim-parity/003-helix-and-vim-parity-audit.md` | `plans/closure/tui-keymap-and-vim-parity/003-status.md` | — |

## Source verification

**2026-12-20** — derived from workorder 6 and read against `crates/codegg-config/src/editor.rs`, `crates/codegg-tui/src/editor_keymap.rs`, `crates/codegg-tui/src/input.rs`, `crates/codegg-tui/src/commands/editor.rs`, the `plans/subsystems/tui-editor-helix-keymap-config-roadmap.md` closed roadmap, and `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`. K001 closed 2026-12-20 at commits `fc719ee91`/`3a4e74736` with `plans/closure/tui-keymap-and-vim-parity/001-status.md`; K002 closed 2026-12-20 at commits `db18a6cf8`, `83c10b062`, `3ad5d69c1`, `be7bfd887` with closure `plans/closure/tui-keymap-and-vim-parity/002-status.md` and live receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k002-live/`; K003 closed 2026-12-20 at commits `2ed8669e4`, `4afa5d68f`, `2b034dcd3` with closure `plans/closure/tui-keymap-and-vim-parity/003-status.md` and live receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`; all milestones closed.
