# TUI Keymap and VIM Parity Milestone 001 — Closure Status

Status: **closed** (2026-12-20)

Source implementation plan:

- `plans/implementation/tui-keymap-and-vim-parity/001-unified-keymap-resolver.md`

Source subsystem roadmap:

- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md` (K001)

Applicable ADR:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`

Repository baseline reviewed: `11758c2d9` on `feat/auto-20261217-8ab62ae2`

Implementation commits:

- `fc719ee91` — Unify focus-scoped editor keymap parser, resolver and active help
- `3a4e74736` — Document the focus-scoped keymap and active help

Live receipt: `/Users/davidbowman/projects/screenshots/workorder6/receipts/k001-live/`

## 1. Executive finding

K001 is complete. One Helix-format `editor.toml` scoped by focus and mode now feeds one
shared parser (`codegg-config::editor`) and one TUI resolver/action catalog
(`codegg-tui::editor_keymap::EditorKeymap`). Direct editor Normal-mode chords and
multi-key sequences, the Space menu, global/composer/panel bindings, legacy
`[keys.normal...]` aliases and legacy `codegg.jsonc` `keybinds` overrides all flow
through the same model with deterministic layering and diagnostics. Help appends rows
generated from the active resolved bindings, and startup diagnostics surface as toasts
and in the `/toast` Notifications history. A live tui-test receipt proves a single
custom config changes a default editor binding, a second config changes global and
composer bindings, diagnostics are visible and fall back to the prior binding, legacy
aliases still work, and an unconfigured project retains stock Helix behavior. Focused
unit tests, static guards, and `scripts/verify.sh quick` (151 passed, 0 failed) pass.
No daemon, protocol, storage or authorization code changed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Single focus/mode-scoped Helix-format `editor.toml` across global, editor, composer and panel | `KeymapFocus`, `ScopedKeyBinding`, `flatten_focus`, `parse_editor_config`/`load_editor_config`/`merge_config` in `crates/codegg-config/src/editor.rs`; parser tests (13 passed); `docs/tui.md` + `architecture/tui.md` contract | pass | Focuses global/editor/composer/panel; editor accepts `normal` today, global/composer `normal`/`insert`, panel `normal`. Global layer then project layer; legacy `[keys.<mode>]` maps to editor normal; legacy `keybinds` is the lowest overlay. |
| Shared resolver with stable action names, configurable editor Normal chords/sequences and Space menus, diagnostics with prior fallback | `crates/codegg-tui/src/editor_keymap.rs` (`EditorKeyAction`, `KeymapPath`, `EditorKeymap`, `problems`, `help_rows`); `EditorPrefix::Keymap` in `editor.rs`; `commands/editor.rs` `arm_keymap_prefix`/`resolve_pending_prefix`/`execute_key_action`/`handle_normal_key`; resolver tests (18 passed), keymap tests (30 passed), configured dispatch tests (6 passed) | pass | Configured Normal chords/sequences run before Helix tables; unmatched configured prefix affects are handed back to ordinary resolution; unknown action/mode/multi-key in single-key scope/duplicate/conflicting canonical-vs-legacy entries are rejected with diagnostics while the prior/default binding remains active; `space` is reserved for the editor minor-mode menu. |
| Single custom config changes a default binding, proven with tui-test | Receipt phases A–D at clean `3a4e74736`; driver exit 0; `screens/03-open-below-insert.png`, `05-help-filter-editor.png`, `06-help-filter-global.png`; `text/` captures | pass | Alpha: `w = open_below` opens insert line (`INS README.md`), `z d = delete_selection` deletes a selected line, `C-y = help` and `C-s = help` open Help from global/composer scopes; stock `x` selection still works. Beta: no config keeps stock Helix `x d` and `w` remains a motion. Gamma: legacy `[keys.normal] w` still inserts. |
| Conflicts/unknown actions produce visible diagnostics | Delta fixture; `screens/13-startup-diagnostics.png`, `14-toast-notifications.png`, `16-diagnostics-conflict-fallback.png`; `App::with_config` emits `EditorKeymap::problems` as startup toasts; `/toast` Notifications history lists all four messages | pass | Diagnostics observed for unknown action `not_an_action`, conflicting `q` canonical vs legacy (legacy `select_line` retained, proven by deleting `DELTA_ONE` and leaving `EPSILON_TWO`), multi-key binding in global single-key scope, and unsupported `global.select` mode. |
| Help reflects active resolved bindings | `HelpDialog::with_keymap` + `EditorKeymap::help_rows` appended `Active bindings` section; `commands/editor_tests.rs` configured help tests; `logs/alpha-after-k001.txt`, receipt 05/06; help tests (58 passed, 1 pre-existing ignored) | pass | Filter `delete_selection` shows `z d  delete_selection (editor normal)`; filter `Show help` shows `C-y  Show help (global)` and `C-s  Show help (composer)`. Static help rows are retained and the active section is appended. |
| Legacy overrides and Helix behavior unchanged when unconfigured | Receipt phase B (stock Helix) and C (legacy alias); `crates/codegg-config/src/editor.rs` compatibility tests; existing keymap/input suites (30 + 84 passed) | pass | Config discovery reads global then project `.codegg/editor.toml`; no `.codegg/editor.toml` yields an empty config with no problems. |
| Guards, focused tests and `scripts/verify.sh quick` pass | `logs/focused-tests.txt`: config editor 13, editor_keymap 18, keymap 30, editor_vim 0 (module arrives in K002), configured dispatch 6, help 58/1 ignored, input 84 (two pre-existing `async_cmd_tests` baseline failures skipped); `logs/static-guards.txt`: 11 guards pass; `logs/verify-quick.txt`: 151 passed, 0 failed in 92.7s, "Quick verification passed." | pass | First quick run failed comment budget and test portfolio ceilings (`logs/verify-quick-first-run.txt`); both were fixed only through sanctioned banking. |

Additional plan requirements:

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Deterministic layer precedence and synchronous app-load application | `merge_config` overlays project over global; legacy `keybinds` applied beneath canonical scoped bindings in `App::with_config`; config tests | pass | Config is loaded synchronously at app construction; no daemon round-trip. |
| Invalid key spellings, unknown focuses/modes, duplicate conflicts never panic and never leave unknown/conflicting binding active | `editor.rs` parser/problem paths; resolver tests; delta fixture conflict fallback | pass | Invalid config still boots; prior/default binding remains in force. |
| Insert-mode text integrity and unchanged terminal forwarding | Existing input/editor suites pass; no terminal key rewrite added; guards `check_tui_editor_text_authority.py`, `check_tui_editor_prefix_state.py`, `check_tui_composer_key_authority.py` pass | pass | No second prefix state; one `EditorPrefix` field. |
| App boot with custom `editor.toml` overriding global/composer/editor binding | Receipt alpha covers editor, global and composer surfaces; `a_configured_` dispatch tests | pass | Panel binding override is covered by resolver/unit tests and app binding-map construction; live receipt did not drive a focused panel key. |
| Documentation updates with dated source verification | `docs/tui.md`, `architecture/tui.md`, `.opencode/skills/tui/SKILL.md` commit `3a4e74736` | pass | Grammar, surfaces, diagnostics, action names, help and source verification updated together. |

## 3. Production implementation evidence

- `crates/codegg-config/src/editor.rs` — added focus/mode-scoped keymap model
  (`KeymapFocus`, `ScopedKeyBinding`, `EditorConfigFile`), global/project
  `editor.toml` loading/merging, legacy mode flattening, and parser/layering
  diagnostics.
- `crates/codegg-tui/src/editor_keymap.rs` — added `EditorKeyAction` catalog,
  `KeymapPath`/`MenuAction`, `EditorKeymap` with compiled menus and
  editor/global/composer/panel binding maps, conflict/unknown diagnostics in
  `problems`, prefix lookup, global action lookup and generated `help_rows`.
- `crates/codegg-tui/src/editor.rs` — added `EditorPrefix::Keymap(KeymapPath)`.
- `crates/codegg-tui/src/commands/editor.rs` — wired configured Normal
  chords/sequences and Space menus before Helix dispatch, prefix resolution and
  retry handback, action execution through existing editor/verb/app entry
  points, and global-action routing.
- `crates/codegg-tui/src/app/mod.rs`, `app/state/ui.rs`,
  `app/render.rs`, `panels/mod.rs`, `panels/help.rs`,
  `components/dialogs/help.rs` — app construction loads overlay bindings and
  emits startup diagnostics as toasts; global action runner; panel context
  keymap; help appends `Active bindings` rows.
- `commands/editor_tests.rs` and `editor_keymap.rs` tests — configured direct
  chord/sequence dispatch, fallback and help rows.
- Sanctioned manifest banking only: `docs/comment-budget.toml` (1,692 files,
  145,747 lines, 1,304,232 words, ratio 0.1208) and `docs/test-portfolio.toml`
  (ceiling 20,026, reason recorded). `docs/skill-budget.toml` was banked during
  the documentation commit (28 skills, 361,618 bytes).

No daemon, protocol, storage, migration, provider or authorization code changed.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-config --lib editor
cargo test -p codegg-tui --lib editor_keymap
cargo test -p codegg-tui --lib keymap
cargo test -p codegg-tui --lib editor_vim
cargo test -p codegg-tui --lib a_configured_
cargo test -p codegg-tui --lib help
cargo test -p codegg-tui --lib input -- --skip attach_mode_with_a_remote_channel_still_uses_the_remote_input_path --skip socket_daemon_mode_never_takes_the_remote_input_path
python3 scripts/check_<guard> ... (11 guards recorded in logs/static-guards.txt)
python3 scripts/check_comment_budget.py --bank
python3 scripts/check_test_portfolio.py --bank --reason "..."
scripts/verify.sh quick
```

Results: focused suites all pass (13 / 18 / 30 / 0 / 6 / 58 passed + 1 ignored / 84
passed); 11 static guards pass; `scripts/verify.sh quick` **151 guards passed, 0
failed** in 92.7s, exit 0. The first quick run failed only comment-budget and
test-portfolio ceilings; both were re-banked through the sanctioned writers and
the second run passed.

- Live tui-test receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k001-live/`
  at clean HEAD `3a4e747367917823a896ef00bb0a88cac06a387b` (empty git
  status/diff in `provenance.txt`): driver exit 0, 16 text captures, 13 PNG
  screenshots, fixture repos `alpha`/`beta`/`gamma`/`delta`, isolated
  `HOME`/`CODEGG_DATA_HOME`/`CODEGG_DAEMON_HOME`; no model turn or provider
  secret used.
- Not run: `scripts/verify.sh full` (prohibited by workorder rule); no push.

## 5. Invariant review

- **One pending-prefix state machine**: configured sequences reuse
  `EditorPrefix::Keymap` inside the single `pending_prefix` field; guard
  `check_tui_editor_prefix_state.py` passes.
- **Configured Normal bindings do not leak into Insert text**: configured editor
  bindings are consulted only on the Normal route; Insert printable text remains
  owned by the insert path; guards and input suite pass.
- **Invalid/conflicting config never panics or binds an unknown action**: parser
  and resolver reject with problem strings while preserving prior/default
  bindings; proven by delta receipt and unit tests.
- **Helix defaults unchanged when unconfigured**: empty config yields no
  configured tables; receipt phase B and existing keymap tests pass.
- **Legacy overrides remain below canonical scoped entries**: `merge_config`
  layering and delta conflict test prove canonical-vs-legacy precedence.
- **Help is generated from active bindings**: `HelpDialog::with_keymap` renders
  `EditorKeymap::help_rows`; proven in unit tests and receipt 05/06.

## 6. Failure and recovery review

- **Malformed config / unknown action / conflict**: diagnostics emitted as
  startup toasts, visible in `/toast` history; app continues with prior/default
  binding (receipt phase D; `editor.rs`/`editor_keymap.rs` tests).
- **Unmatched configured prefix**: resolver returns `Retry` so the key sequence
  falls back to ordinary resolution rather than swallowing keys.
- **Invalid mode/focus/space/action names**: problem recorded, binding skipped,
  no panic; invalid TOML returns a parser error reported as a diagnostic.
- **Config change requires restart**: config loads at app construction; no hot
  reload was required by K001 and none is claimed.
- **Contention/cancellation**: synchronous frontend state only; no async handles
  or daemon resources added.

## 7. Migration and compatibility review

- No storage schema, protocol or daemon DTO change.
- Legacy `[keys.<mode>]` tables and `codegg.jsonc` `keybinds` remain
  supported and compose with canonical scoped bindings.
- Existing `editor.toml` Space menu wiring preserved; `space` remains reserved
  for the editor minor-mode menu and cannot be bound as a single action.
- Rollback limitation: none beyond reverting the two implementation commits; no
  data or config was migrated.

## 8. Security review

- No authority, authorization, process-spawn or filesystem-read change; keymap
  loading reads the same project/global config roots through existing config
  paths.
- Diagnostics are bounded strings; no secrets in code, tests or receipt.
- Guards `check_config_write_authority.py`, `check_tui_editor_text_authority.py`,
  `check_tui_editor_apply_path.py`, `check_tui_composer_key_authority.py`,
  `check_tui_composer_keymap_drift.py`, `check_tui_editor_key_authority.py`,
  `check_tui_editor_leaf_authority.py`, `check_tui_editor_doc_drift.py`,
  `check_tui_editor_prefix_state.py`, `check_first_party_skills.py` and
  `check_planning_corpus_authority.py` pass.

## 9. Documentation and operations

Updated with dated `## Source verification` (2026-12-20) in commit
`3a4e74736`:

- `docs/tui.md` — user-facing grammar, focus/mode scope, precedence, action
  names, diagnostics and active help behavior.
- `architecture/tui.md` — contract for parser/resolver, scope resolution,
  diagnostics, prefix retry and help generation.
- `.opencode/skills/tui/SKILL.md` — module guidance with path+symbol
  citations and single-line dated source verification; skill budget banked to
  361,618 bytes.
- Planning: this closure record; plan status updated; roadmap §11 K001 closed
  and K002 active; `plans/registry.md` rows and dated source verification
  appended; workorder 6 append and living-list status updated.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Active help implements an appended `Active bindings` section rather than replacing the static rows, and the editor configures only `normal` today (global/composer accept `normal`/`insert`; panel `normal`; multi-key sequences are rejected in single-key scopes). | Rows remain discoverable and active bindings are appended; static Helix rows are still shown even when overridden. Deliberate K001 scope matching the ADR/plan document; broader per-mode/sequence surfaces are follow-up work. | Recorded as scope; K002 adds the VIM profile layer, and any future expansion of configured editor modes/panel sequences is separate. |
| low | Live receipt did not exercise a configured panel binding or a configured global/composer binding through a captured key press in a focused panel; panel/global/composer mapping is covered by resolver and app unit tests, and global/composer help/scope are shown in receipt. | Panel live wiring was not screenshot-proven in K001. | Covered for K001 by tests; re-check in a later live pass if panel bindings change. |
| low | Pre-existing unrelated failures remain at baseline: `cargo test -p codegg-tui --lib async_cmd_tests::` fails `attach_mode_with_a_remote_channel_still_uses_the_remote_input_path` and `socket_daemon_mode_never_takes_the_remote_input_path`; `cargo check --workspace --tests` has a pre-existing `frontend_parity` compile failure (skipped by quick). | Verification excludes only these known baseline failures. | Existing baseline; not introduced by K001. |
| low | Workorder 6 Goal 4 asks to push to remote, while the standing rule for this worktree says never push; the living list's workorder 6/7 paths point at nonexistent `workorder5/` files. | Remote push was not performed; status updates target the actual `workorder6/` and `workorder7/` documents and only the living-list statuses. | Recorded conflict; local commits only. |

## 11. Roadmap disposition

K001 closed. K002 (`plans/implementation/tui-keymap-and-vim-parity/002-vim-profile-and-global-switch.md`)
is unblocked and active; K003 remains blocked on K002. No other plan depended on
K001. No roadmap revision is required.

## 12. Registry updates

- `plans/registry.md` active roadmap row updated: K001 closed with closure path;
  K002 active; K003 blocked on K002.
- Active implementation-plan rows updated: K001 closed, K002 active, K003
  blocked on K002.
- `## Recently closed or conditionally closed work` gained a K001 row.
- Dated `## Source verification` entry appended with implementation commits,
  verification, banking, live receipt, unblock audit and no-push record.
- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md` §11 rows updated;
  `plans/implementation/tui-keymap-and-vim-parity/001-unified-keymap-resolver.md`
  status set to closed/implemented with closure record and receipt.

## Source verification

2026-12-20: checked against commits `fc719ee91` and `3a4e74736`
(`crates/codegg-config/src/editor.rs`, `crates/codegg-tui/src/editor_keymap.rs`,
`crates/codegg-tui/src/editor.rs`, `crates/codegg-tui/src/commands/editor.rs`,
`crates/codegg-tui/src/app/mod.rs`, `crates/codegg-tui/src/app/state/ui.rs`,
`crates/codegg-tui/src/panels/mod.rs`, `crates/codegg-tui/src/panels/help.rs`,
`crates/codegg-tui/src/components/dialogs/help.rs`,
`crates/codegg-tui/src/commands/editor_tests.rs`), `docs/tui.md`,
`architecture/tui.md`, `.opencode/skills/tui/SKILL.md`, the implementation
plan/roadmap/registry, and the live receipt package at
`/Users/davidbowman/projects/screenshots/workorder6/receipts/k001-live/`
(`provenance.txt`, `logs/focused-tests.txt`, `logs/static-guards.txt`,
`logs/verify-quick.txt`, `logs/verify-quick-first-run.txt`, `text/` and
`screens/` captures). Re-ran focused tests, static guards and
`scripts/verify.sh quick` as recorded in §4. No push.

## Record correction — 2026-12-22

Workorder 9 Goal 1 review correction: K001's delivered `editor.toml` work is
TUI-only. The shared `codegg-config::editor` parser feeds the TUI resolver and
its global, editor, composer and panel focus scopes; the desktop does not consume
`editor.toml` at this baseline. `apps/desktop/src/keymap.ts` holds a
renderer-local `localStorage` keymap and has no `parse_editor_config` or
`editor.toml` reader. Desktop `editor.toml` consumption is deferred (Workorder 6
Goal 1 says the desktop is not a current priority, and the roadmap §3 rejects
desktop widget binding adoption). This note corrects the Workorder 6 Goal 1
cross-surface claim to TUI-only; it does not change the K001 implementation.
