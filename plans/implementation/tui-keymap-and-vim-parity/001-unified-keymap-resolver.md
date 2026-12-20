# TUI Keymap and VIM Parity Milestone 001 — Unified Keymap Resolver and Configurable Editor Normal Mode

Status: closed (implemented) — closure `plans/closure/tui-keymap-and-vim-parity/001-status.md`; implementation commits `fc719ee91`, `3a4e74736`; live receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k001-live/`

Repository baseline: `11758c2d9` on `feat/auto-20261217-8ab62ae2`

Source roadmap:

- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md#milestone-1--unified-keymap-resolver-and-configurable-editor-normal-mode`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Applicable ADRs:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`

Primary class: capability

## 1. Objective

Unify keymap configuration into one Helix-format `editor.toml` scoped by focus and mode
(global, editor, composer, panel), compile it into one resolver with stable action names,
conflict diagnostics, generated help and legacy compatibility, and make the editor's Normal
mode broadly configurable including direct chords and key sequences.

## 2. Why this milestone is ready

- ADR-0106 fixes the format, ownership and compatibility contract.
- Existing parser (`codegg-config::editor`), `EditorKeymap`, `ActionKey`/`InputAction` maps,
  help dialog and config-write are present and well tested.

## 3. Current implementation evidence

- `EditorConfigFile` has `keys: BTreeMap<String, MenuConfig>` and only `[keys.normal...]`
  menus; `EditorKeymap::apply` reports non-space menus and direct chords as unsupported.
- `input.rs::handle_key_with_bindings` overlays legacy `KeybindConfig` on static maps.
- `HelpDialog` builds rows from static `HelpEntry` tables.
- Editor dispatch runs Helix tables in `commands/editor.rs` with `EditorPrefix`.

## 4. Invariants that must not regress

- Insert-mode printable text is never swallowed by Normal/global bindings.
- Terminal/PTY key forwarding unchanged.
- Existing `[keys.normal.space.q]` and `codegg.jsonc` `keybinds` configs keep working.
- Editor guard invariants (key authority, single prefix state, leaf authority, doc drift) are
  preserved or deliberately extended with self-tests; never weakened.

## 5. Scope

### In scope

- Focus/mode-scoped parser + layered merge in `codegg-config` with legacy mode alias.
- TUI resolver with action catalog, conflict/unknown diagnostics, key sequence parsing.
- Editor Normal configurable direct chords/sequences and extension of space menus/actions.
- Composer/panel/global configurable bindings and focus layering applied to app dispatch.
- Help rows generated from active resolver for configurable actions across scopes.
- `docs/tui.md`, `architecture/tui.md`, skill and guard updates; tui-test receipt.

### Explicitly out of scope

- VIM grammar/profile switching (K002).
- Desktop widget binding adoption.
- Changing Helix stock behavior beyond configurability.

## 6. Required production changes

### Core/domain

- None.

### Storage and migrations

- None.

### Protocol and DTOs

- None.

### Runtime and concurrency

- Resolver compiled synchronously at app startup and after config/mode changes; no async state.

### Frontend or operator surface

- `codegg-config`: add `KeymapFocus`, scoped BTreeMap focus -> mode -> MenuConfig to
  `EditorConfigFile`, parse focus tables, merge layers, flatten bindings.
- `codegg-tui`: unify `EditorKeymap` into `KeymapResolver` (or alias) with scopes, action
  registry, diagnostics, resolved binding views for help; apply legacy `KeybindConfig` overlay;
  build focus-specific maps for editor/global/composer/panel.
- Editor dispatch: consult resolver before Helix built-in tables for configured leaves/prefixes;
  add one `EditorPrefix` variant for configurable sequences if required; extend action handling
  to cover editor commands, motions, selection/edit verbs and delegated global actions.
- Help dialog: construct rows from resolver active bindings + catalog labels (with static rows
  for non-configurable dialog/component keys).

### Security and authorization

- None beyond existing config parsing/write boundaries.

### Documentation and static guards

- Update keymap docs/skills; update guard contract only for the deliberately added pending
  prefix variant; add tests for resolver diagnostics/precedence.

## 7. Ordered work packages

### Work package A — Scoped config parser and merge

Intent: parse `[keys.<focus>.<mode>...]` and legacy `[keys.<mode>...]`, preserve editor settings,
merge global then project.

Required changes: extend `crates/codegg-config/src/editor.rs`, exports in `lib.rs`; unit tests.

Acceptance evidence: parser/merge tests for all focuses, nesting, legacy alias, project override.

### Work package B — TUI resolver, diagnostics and action catalog

Intent: compile config into one resolver with stable action names and conflict diagnostics.

Required changes: `crates/codegg-tui/src/editor_keymap.rs` (+ action catalog helpers), adapt
app startup/reload, bind global/composer/panel maps and editor actions.

Acceptance evidence: unit tests for precedence/conflicts/unknown actions; legacy overlay test.

### Work package C — Configurable editor Normal mode and help generation

Intent: wire resolver into editor Normal dispatch and generate help from active bindings.

Required changes: `commands/editor.rs`, `components/dialogs/help.rs`, `input.rs`; guards updated
only where contract extends.

Acceptance evidence: config rebind test in editor + help test + guard updates/self-tests.

### Work package D — Live verification and docs

Intent: prove custom config changes a default binding via tui-test, document format.

Acceptance evidence: tui-test receipt under `/Users/davidbowman/projects/screenshots/workorder6/receipts/`,
docs/skills updated, quick green.

## 8. Failure, cancellation, restart, and contention semantics

Malformed/invalid config keeps the prior/default binding and records a problem; no panic.
Config reload is applied synchronously at app construction; layer precedence deterministic.

## 9. Compatibility and migration

Legacy `[keys.normal...]` maps into editor normal; project overrides global; legacy `keybinds`
applied below canonical scoped bindings; existing tests preserved.

## 10. Required tests

### Focused unit tests

Parser scoping/layering, resolver conflict/unknown diagnostics, key-sequence matching, legacy
compat, editor dispatch for configured direct key/sequence/command, help rendering, app
binding map overrides.

### Integration tests

App boot with custom `editor.toml` overriding a default global/composer/editor binding.

### Restart and recovery tests

Project config change picked up at next app load without breaking shipped defaults.

### Contention and cancellation tests

None (synchronous frontend state).

### Security and negative tests

Invalid key spellings, unknown actions/focuses/modes, duplicate key conflicts reported and
not bound; Insert-mode text integrity sweep remains green.

### Migration and compatibility tests

Existing `editor.toml` nested space menu and `keybinds` config behavior.

## 11. Required verification commands

```bash
cargo test -p codegg-config --lib editor
cargo test -p codegg-tui --lib editor_keymap
cargo test -p codegg-tui --lib keymap
cargo test -p codegg-tui --lib input
cargo test -p codegg-tui --lib editor_vim
python3 scripts/check_planning_corpus_authority.py
# relevant static guards, then:
scripts/verify.sh quick
```

## 12. Documentation updates

- `docs/tui.md`, `architecture/tui.md`, `.opencode/skills/tui/SKILL.md` (dated source verification).
- `plans/registry.md`, subsystem roadmap status and closure records.

## 13. Acceptance criteria

- single `editor.toml` custom config changes a default binding across a surface and is proven with tui-test;
- conflicts/unknown actions produce visible diagnostics;
- help reflects the active resolved bindings;
- legacy overrides and Helix behavior unchanged when unconfigured.

## 14. Stop conditions

- an unresolved architecture decision materially changes ownership;
- a guard contract change would weaken an invariant rather than deliberately extend it;
- repository evidence contradicts a canonical invariant;
- required live TUI verification cannot be run.

## 15. Closure evidence required

- focused test outputs and tui-test receipt (text + screenshots) under the workorder6 directory;
- guard outputs and `scripts/verify.sh quick` result;
- closure record with unresolved risks;
- workorder6 append and living-list status update.

## 16. Handoff notes

- Never run `scripts/verify.sh full`; never push.
- Use isolated runtime dirs for tui-test (`HOME`, `CODEGG_DATA_HOME`, `CODEGG_DAEMON_HOME`).
- The worktree initially has no `target/` cache; focused crate builds are slow at first.

## Source verification

**2026-12-20** — baseline repository state `11758c2d9` and files cited in §3.
