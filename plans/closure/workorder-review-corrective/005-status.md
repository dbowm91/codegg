# Workorder Review Corrective Milestone 005 — Closure Status

Status: **closed** (2026-12-22)

Source implementation plan:

- `plans/implementation/workorder-review-corrective/005-keymap-and-config-persistence.md`

Source subsystem roadmap:

- `plans/subsystems/workorder-review-corrective-addendum.md#12-milestone-status`

Repository baseline reviewed: `f0e063c8a` (HEAD; worktree carries the Workorder 9 Goal 2 changes).

Implementation commits or pull requests:

- Local Workorder 9 Goal 2 commit on `feat/auto-20261217-8ab62ae2` (no push); this record lands with it.

## 1. Executive finding

R005 is complete. VIM Normal mode now resolves configured `editor.toml` bindings, including a multi-key prefix, before VIM motions unless a visual selection, pending VIM gesture, operator, count or register is armed; an unclaimed key falls through to `vim_buffer_key` with no double consumption. A fresh profile with no global config candidate now selects `codegg.jsonc`, so JSONC writes persist `vim_mode` and `panel_layout`; existing candidate precedence and the narrow YAML refusal are unchanged. Focused tests (config 193, editor 381, editor_keymap 18, editor_vim 31, new regression 1) and `scripts/verify.sh quick` (151 guards, 0 failed) pass. The work is TUI-only; no desktop `editor.toml` consumer was added.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| VIM Normal mode executes a configured editor binding, including a multi-key prefix, before VIM motions; an unclaimed key behaves as before | `vim_normal_keymap_key` in `crates/codegg-tui/src/commands/editor.rs`; `vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion` in `editor_tests.rs` | pass | Configured action and sequence win once; VIM fallback runs; prefix mismatch falls through; count and pending operator keep priority |
| A fresh profile with no candidate selects `codegg.jsonc`; existing candidate precedence is unchanged | `global_config_path` and `LAYER_CONFIG_FILE_NAMES` in `crates/codegg-config/src/paths.rs`; `global_config_path_defaults_to_jsonc_and_preserves_existing_yaml` | pass | Existing `codegg.jsonc` > `codegg.json` > `codegg.yaml` > `codegg.yml` > `config.json` selection is unchanged |
| JSONC persists `vim_mode` and `panel_layout`; existing YAML refuses those preferences without modification | `apply_deltas` and `apply_to_path` in `crates/codegg-config/src/config_write.rs`; `fresh_global_profile_writes_preferences_to_jsonc_and_existing_yaml_stays_narrow` | pass | Fresh-profile write creates `codegg.jsonc`; a YAML refusal leaves the file unchanged and creates no JSONC fallback |
| Focused tests and quick pass; no desktop bridge is introduced | commands in §4; §3; §9 | pass | TUI-only delivery; desktop `editor.toml` consumption remains deferred and is recorded by R007 |

## 3. Production implementation evidence

- `crates/codegg-tui/src/commands/editor.rs`: adds `vim_normal_keymap_key` before the VIM path in `editor_buffer_key`; it resolves configured `EditorPrefix::Keymap` sequences, checks VIM visual, pending gesture, operator, count and register state, and only then dispatches a configured normal action. Unclaimed keys continue to `vim_buffer_key`. Existing Insert mode and pre-mode chords remain above this branch.
- `crates/codegg-tui/src/commands/editor_tests.rs`: `vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion` exercises a configured action, a configured two-key sequence, a prefix mismatch, an unconfigured motion, a count, and a pending operator.
- `crates/codegg-config/src/paths.rs`: `global_config_path` fresh-profile fallback now selects the first `LAYER_CONFIG_FILE_NAMES` entry, `codegg.jsonc`, only when no candidate exists; existing candidate precedence is untouched.
- `crates/codegg-config/src/config_write.rs`: the JSONC path persists `vim_mode` and `panel_layout`; the regression asserts the written file parses back with both values, an existing YAML file refuses the same delta with `ConfigWriteError::YamlRefused`, and no JSONC fallback is created. No YAML splice was widened.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-config --lib
cargo test -p codegg-tui --lib -- commands::editor::tests
cargo test -p codegg-tui --lib -- editor_keymap
cargo test -p codegg-tui --lib -- editor_vim
scripts/verify.sh quick
```

### Results

- `cargo test -p codegg-config --lib`: 193 passed.
- `cargo test -p codegg-tui --lib -- commands::editor::tests`: 381 passed.
- `cargo test -p codegg-tui --lib -- editor_keymap`: 18 passed.
- `cargo test -p codegg-tui --lib -- editor_vim`: 31 passed.
- `vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion`: 1 passed.
- The config-write-authority, config-provenance (7 tests) and TUI key-authority guards passed.
- `scripts/verify.sh quick`: 151 guards passed, 0 failed.

## 5. Invariant review

- Existing global config candidate precedence is unchanged; only the no-candidate fallback changes.
- Existing YAML files remain on the narrow writer contract; no broad YAML splice is required or introduced.
- VIM Insert mode, mode-independent chords (`Ctrl+s`, `Ctrl+r` and the other pre-mode stages), command line, search, palette and the VIM operator/count state machine are unchanged.
- A configured binding that matches runs exactly one editor action; an unmatched key reaches the VIM path with no double consumption.
- `EditorKeymap` remains the single authority for configured bindings; no frontend-local mapping or second lookup table was added.

## 6. Failure and recovery review

- A configured prefix mismatch clears the pending keymap prefix and falls through to the VIM motion without corrupting VIM state.
- An armed VIM visual selection, pending gesture, operator, count or register keeps priority over the configured lookup; the regression covers count and operator priority.
- Existing YAML refuses `vim_mode` and `panel_layout` and leaves the file unchanged; it does not create a JSONC file or silently rewrite the format.
- The config write path itself is unchanged; a parse refusal still returns an error instead of overwriting the file (existing writer test `refuses_a_file_it_cannot_parse_instead_of_writing_over_it`).

## 7. Migration and compatibility review

No storage layout, migration, protocol DTO, keymap action, VIM motion or config schema key changed. Existing config files keep their paths and formats. A fresh profile without a global config file now writes `codegg.jsonc`; an existing YAML file stays narrow and refuses the preference delta. No downstream config consumer beyond the existing JSONC/YAML writer paths was changed.

## 8. Security review

No new authority, filesystem read, network path or keymap action was added. Config writes remain scoped to the selected global layer and use the existing validated writer; no new config key or secret logging was introduced. The VIM resolver change only dispatches existing editor actions.

## 9. Documentation and operations

Updated `architecture/tui.md` and `docs/tui.md` for the VIM Normal configured-binding precedence, and `architecture/config.md`, `docs/configuration.md`, `.opencode/skills/config/SKILL.md` and `.opencode/skills/tui/SKILL.md` for the fresh-profile `codegg.jsonc` default and VIM precedence, each with a dated source verification line. No desktop bridge was added; the Workorder 6 record correction is R007.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | No live `tui-test` receipt was captured for the configured-binding precedence or fresh-profile write; the evidence is focused unit tests plus quick. | The unit tests cover the resolver and writer paths but not an interactive terminal session. | None required by R005; add a live tui-test receipt if the behavior is later driven interactively. |
| low | The fresh-profile regression parses the written JSONC back into `Config` but does not perform a separate full config reload or inject a failed write. | Persistence is proven by parsing the written values; failure semantics rely on the existing writer tests and unchanged write path. | None required by R005; the existing parse-refusal test covers the error path. |

## 11. Roadmap disposition

Milestone R005 closed. R001–R004 and R006–R007 are independent and closed in the same local Workorder 9 Goal 2 pass.

## 12. Registry updates

Updated the roadmap status table and `plans/registry.md` row to closed with this record; Workorder 9 progress recorded locally. No push was performed.

## Source verification

**2026-12-22** — re-read `editor_buffer_key`, `vim_normal_keymap_key`, `vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion`, `global_config_path`, `LAYER_CONFIG_FILE_NAMES`, `fresh_global_profile_writes_preferences_to_jsonc_and_existing_yaml_stays_narrow`, and `global_config_path_defaults_to_jsonc_and_preserves_existing_yaml`; ran the focused commands above and `scripts/verify.sh quick` on the worktree at baseline `f0e063c8a` with the Goal 2 changes uncommitted.
