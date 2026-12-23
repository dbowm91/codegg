# Workorder Review Corrective Milestone R005 — Keymap and Fresh-Profile Config Persistence

Status: ready for handoff

Repository baseline: `bbd7fb55b`

Source roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#milestone-r005--keymap-and-fresh-profile-config-persistence`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#16-frontend-input-terms`
- `plans/002-long-term-roadmap.md#phase-4-multi-project-and-multi-session-tui`

Applicable ADRs:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md` (read the accepted ADR; the correction restores the resolver's configured-binding precedence). No new ADR.

Primary class: capability correctness

## 1. Objective

Honor configured editor bindings in VIM Normal mode before VIM motions, and make a fresh profile select a global config path whose writer accepts `vim_mode` and `panel_layout` deltas.

## 2. Why this milestone is ready

The Workorder 9 Goal 1 audit confirmed both Workorder 6 defects. The configured `EditorKeymap` lookup, pending-prefix machine, VIM handler, global config selection, and JSONC config writer already exist; neither fix needs a new protocol or storage contract.

## 3. Current implementation evidence

- `crates/codegg-tui/src/commands/editor.rs` `editor_buffer_key`: after the mode-independent modal/chord handling and `handle_insert_key`, `if state.vim_mode { return super::editor_vim::vim_buffer_key(state, key, visible_lines); }`; only the non-VIM path reaches `handle_normal_key`.
- `handle_normal_key` resolves `resolve_pending_prefix` (which handles `EditorPrefix::Keymap(path)` through `editor_normal_lookup(Some(path), key)` and returns `Retry` on no match), then `state.keymap.editor_normal_lookup(None, key)` (action or pending prefix), then the built-in Helix arms.
- `crates/codegg-tui/src/commands/editor_vim.rs` `vim_buffer_key` goes straight to `step_key` with its own VIM state; it has no configured keymap lookup. The documented contract in `docs/tui.md` states the VIM mode bypass.
- `crates/codegg-config/src/paths.rs` `global_config_path`: `LAYER_CONFIG_FILE_NAMES` starts with `codegg.jsonc`, and existing files keep that precedence, but the no-candidate fallback returns `config_dir.join("codegg.yaml")`.
- `crates/codegg-config/src/config_write.rs` `splice_yaml_delta` refuses any delta whose segments are not exactly `connections.<id>`; JSONC writes at `.jsonc` paths already support general deltas (the tests use `codegg.jsonc` for theme and other keys). A fresh profile therefore selects a path that refuses `vim_mode` and `panel_layout`.

## 4. Invariants that must not regress

- Existing config candidate precedence stays `codegg.jsonc` > `codegg.json` > `codegg.yaml` > `codegg.yml` > `config.json`; only the no-candidate default changes.
- Existing YAML files stay editable on their existing narrow contract; no broader YAML splice is required.
- VIM Insert mode, the mode-independent chords (`Ctrl+s`, `Ctrl+r`, and the other pre-mode stages), the command line, search, palette, and the VIM operator/count state machine remain unchanged unless a configured binding has no pending VIM gesture.
- A configured binding that matches a key still runs exactly one editor action; an unmatched key reaches the VIM motion behavior with no double consumption.
- The keymap resolver guard remains the single authority for configured bindings; no frontend-local mapping or a second lookup table is introduced.

## 5. Scope

### In scope

- `crates/codegg-tui/src/commands/editor.rs` `editor_buffer_key` and a small configured-keymap bridge for VIM Normal mode.
- `crates/codegg-config/src/paths.rs` `global_config_path` fallback and its tests.
- Focused TUI editor/VIM/keymap tests and config tests.
- The matching docs for the VIM binding precedence and the global config default.

### Explicitly out of scope

- Desktop `editor.toml` consumption; R007 corrects the record to TUI-only delivery and records desktop as deferred.
- Implementing broad YAML splicing for `vim_mode`/`panel_layout`.
- Changing the default config filename list for project or system layers.
- Adding new keymap actions or changing existing VIM motions.

## 6. Required production changes

### Core/domain

- None in `codegg-core`; the keymap resolver remains unchanged.

### Storage and migrations

- None. Existing files keep their paths and formats; only a profile with no global config file selects a different new-file default.

### Protocol and DTOs

- None.

### Runtime and concurrency

- In `editor_buffer_key`, before the `state.vim_mode` branch to `vim_buffer_key`, resolve configured editor bindings in VIM Normal mode:
  - If an `EditorPrefix::Keymap` is armed, resolve its next key through `editor_normal_lookup(Some(path), key)`; on an action, execute it; on a pending path, arm the next path and consume; on `None`, fall through to the VIM handler with the same key.
  - If no keymap prefix is armed and the VIM state has no pending operator/count/gesture that must finish first, resolve the configured root lookup `editor_normal_lookup(None, key)`; execute an action, arm a pending prefix and consume, or fall through to `vim_buffer_key`.
  - Do not intercept a VIM operator/count continuation; the VIM gesture keeps priority until it is complete, then configured bindings resume on the next key.
  - Reuse the existing prefix-resolution and action-execution helpers where they fit; do not duplicate the configured leaf table or add a second keymap representation.
- In `global_config_path`, change only the no-candidate fallback to `codegg.jsonc`, matching the first `LAYER_CONFIG_FILE_NAMES` entry and the writable format. Keep `select_existing_config_candidate` and its warning behavior unchanged.

### Frontend or operator surface

- No new dialog, toast, or command. A configured binding in VIM Normal mode now runs its action; `/vim` and `/helix` profile switches still choose the keymap profile.
- A first-run profile can write `vim_mode` and `panel_layout` through the normal config writer.

### Security and authorization

- No authority or path-validation change. Config writes keep their existing atomicity, conflict detection, and refusal behavior.

### Documentation and static guards

- Update `docs/tui.md` (and any keymap architecture doc plus its matching skill) to state that VIM Normal mode resolves configured editor bindings before VIM motions and falls back on no match.
- Update `docs/configuration.md` and the matching `architecture/config.md` only if they state the fresh-profile global filename; keep the precedence list unchanged.
- Keep the existing keymap authority guard and tests; no new guard is required.

## 7. Ordered work packages

### Work package A — VIM configured-binding precedence

Intent:

Configured editor bindings are reachable in VIM Normal mode, including multi-key prefixes, without changing VIM motions.

Required changes:

- Add the configured root and pending-prefix resolution in the VIM Normal path of `editor_buffer_key`.
- Add the regression test `vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion`, covering: a configured single-key binding executes; a configured multi-key prefix resolves after two keys; an unconfigured key reaches vim_buffer_key and performs its VIM motion; a pending VIM operator/count is not intercepted mid-gesture.
- Add or update a test that the configured action is not also executed by the VIM handler (single consumption).

Acceptance evidence:

- The test passes; existing non-VIM `handle_normal_key` keymap tests and existing VIM motion tests stay green.

### Work package B — Fresh-profile global config default

Intent:

A new profile's global config path is one the writer can edit for `vim_mode` and `panel_layout`.

Required changes:

- Change the `global_config_path` fallback to `codegg.jsonc`.
- Add a test that a fresh profile with no global candidates returns `codegg.jsonc` and that writing `vim_mode` and `panel_layout` deltas succeeds; keep the existing candidate-precedence test.
- Add a regression test that an existing `codegg.yaml` still wins when it is the only existing candidate and its existing narrow write contract is unchanged.

Acceptance evidence:

- Tests pass; no existing-file selection order changes.

## 8. Failure, cancellation, restart, and contention semantics

- A configured prefix that does not match the next key falls through to the VIM handler without swallowing the key or leaving the keymap prefix armed.
- A configured action that refuses or is unavailable returns its existing `BufferKey` result; no protocol request is invented.
- If the config file changes between selection and write, the existing conflict/refusal path wins; no new write path is added.
- A restart reads the same existing file through the unchanged precedence chain; only a first write to an absent global path creates `codegg.jsonc`.

## 9. Compatibility and migration

Existing `codegg.yaml` users keep their file and its current narrow writer; no migration or forced rename occurs. Existing VIM mode behavior is preserved for every key not claimed by a configured binding. No wire or stored schema changes. A desktop `editor.toml` consumer remains out of scope and recorded as deferred in R007.

## 10. Required tests

### Focused unit tests

- `vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion` in the editor commands tests.
- Keymap pending-prefix test in VIM mode; VIM pending gesture priority test.
- `global_config_path` fresh-profile fallback returns `codegg.jsonc`.
- `config_write` fresh-file `vim_mode`/`panel_layout` delta applies; arbitrary non-connections JSONC delta succeeds.

### Integration tests

- Configure an editor binding, set `vim_mode`, send the key through the editor input route, and assert the configured action runs; send an unbound key and assert the VIM motion still runs.

### Restart and recovery tests

- Save `vim_mode`/`panel_layout` on a fresh profile, reload config, and assert both values return through the global layer; a failed write leaves no partial file.

### Contention and cancellation tests

- A key pressed while a configured prefix is armed with a session switch or dialog change does not carry the prefix into the new surface; VIM pending operator state is not corrupted by a configured mismatch.

### Security and negative tests

- A config write to an existing YAML file with `vim_mode` still refuses under the existing YAML contract; no fallback silently rewrites YAML. A malformed or conflicting config still refuses as today.

### Migration and compatibility tests

- Existing candidate-select tests (all five names present, JSON over YAML, YAML-only) pass; existing VIM motion and configured non-VIM editor tests pass.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- commands::editor::tests
cargo test -p codegg-tui --lib -- editor_keymap
cargo test -p codegg-tui --lib -- editor_vim
cargo test -p codegg-config --lib
scripts/verify.sh quick
```

Use the actual module/filter names present at implementation time; do not claim a command that was not run.

## 12. Documentation updates

- Update `docs/tui.md` and `architecture/keymap.md` (if present) plus the matching skill for the VIM configured-binding precedence; keep the update short and factual.
- Update `docs/configuration.md` and `architecture/config.md` if they name the fresh-profile global file; keep the precedence table unchanged.
- Add dated `## Source verification` lines to any doc changed; do not re-stamp untouched docs.

## 13. Acceptance criteria

- VIM Normal mode executes a configured editor binding, including a multi-key prefix, before falling back to VIM motion; a key not claimed by a configured binding behaves as before.
- A fresh profile's no-candidate `global_config_path` is `codegg.jsonc`; `vim_mode` and `panel_layout` persist there; existing-file precedence and the narrow YAML writer contract are unchanged.
- No desktop bridge is introduced; the record correction for that claim belongs to R007.
- Focused tests and `scripts/verify.sh quick` pass; no keymap or config regression.

## 14. Stop conditions

- The configured keymap resolver cannot represent a VIM-mode lookup without changing the resolver's public contract; stop and report the design conflict.
- A configured binding conflicts with a VIM operator/count gesture in a way that cannot be resolved by the pending-gesture rule; stop and report the conflicting binding.
- The JSONC writer cannot persist `vim_mode` or `panel_layout` without a schema write-path change; stop and report instead of widening YAML.
- Existing config candidate precedence or an existing-file format would have to change; stop and report.

## 15. Closure evidence required

Record the changed paths/symbols, the exact VIM precedence test and VIM fallback test, the fresh-profile path test and write test, exact focused test results, `scripts/verify.sh quick`, docs updated, and the remaining desktop consumer deferral.

## 16. Handoff notes

- `handle_normal_key` currently resolves prefixes and the configured root lookup before the built-in arms; reuse its helpers rather than copying the match. `resolve_pending_prefix` returns `Retry` for an unmatched keymap prefix, and `handle_normal_key` then continues to the normal arms.
- Do not intercept Insert mode or the mode-independent chords above the VIM branch. A configured binding must not steal `Ctrl+s`/`Ctrl+r` or a command-line/search key.
- `state.vim` carries VIM operator/count pending state; `state.presentation().pending_prefix` carries `EditorPrefix::Keymap`. Check both before consuming a key so a VIM gesture is not broken.
- `global_config_path` is read by config loading; ensure tests isolate `HOME`/`dirs::config_dir` so a developer's real config cannot influence the result.

## Source verification

2026-12-22 — re-read `editor_buffer_key`, `handle_normal_key`, `resolve_pending_prefix`, `vim_buffer_key`, `editor_normal_lookup`, `global_config_path`, `LAYER_CONFIG_FILE_NAMES`, and `splice_yaml_delta` at `bbd7fb55b`. No Cargo, build, test, or formatting command was run during planning.
