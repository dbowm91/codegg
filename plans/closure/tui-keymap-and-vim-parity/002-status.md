# TUI Keymap and VIM Parity Milestone 002 — Closure Status

Status: **closed** (2026-12-20)

Source implementation plan:

- `plans/implementation/tui-keymap-and-vim-parity/002-vim-profile-and-global-switch.md`

Source subsystem roadmap:

- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md` (K002)

Applicable ADR:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`

Repository baseline reviewed: `11758c2d9` on `feat/auto-20261217-8ab62ae2`

Implementation commits:

- `db18a6cf8` — Implement VIM editor profile and global switch
- `83c10b062` — Document the VIM profile and global switch
- `3ad5d69c1` — Bank comment budget for the VIM profile help row
- `be7bfd887` — Clarify the editor profile label under transient notices

Live receipt: `/Users/davidbowman/projects/screenshots/workorder6/receipts/k002-live/`

## 1. Executive finding

K002 is complete. The editor now has a separate VIM profile selected by the
global `vim_mode` setting: a dedicated `commands/editor_vim.rs` grammar owns
Normal and Visual keys (motions, counts, operators, text objects, registers,
undo/redo, search, ex command line and insert entries) while the default
Helix dispatch and its configurable keymap remain unchanged when VIM is off.
`/vim` and `/helix` (alias `/hx`) from the composer, and `:vim`, `:helix`
and `:hx` from the editor command line, switch immediately and globally,
rebuild editor/TUI bindings and help, update the chrome/profile indicator,
and persist `vim_mode` to the global config through config-write authority.
A failed config write keeps the live switch and reports the failure as a
toast and editor notice. A live tui-test receipt at clean `3ad5d69c1` proves
switching from both surfaces, profile-only motion behavior (VIM `dd` versus
Helix `x d`; Helix `dd` leaves lines intact), and restart persistence.
Focused suites, 19 static guards, and `scripts/verify.sh quick` (151 passed,
0 failed) pass. No daemon, protocol, storage or migration code changed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Broad stock VIM motions/operators/text objects/counts/visual/registers/undo/redo/search/ex/insert entries | `crates/codegg-tui/src/commands/editor_vim.rs` (`VimState`, `VimPending`, `VimOperator`, `VimVisual`, `VimFind`, `vim_buffer_key`, `step_key`, `step_normal`, `step_operator_pending`, `step_visual`, `finish_insert`); `crates/codegg-tui/src/commands/editor_tests.rs` VIM module (22 tests) and editor suite (356 passed) | pass | Motions include `h/j/k/l`, arrows, word motions, `0/^/$`, `gg/G`, `f/F/t/T/;,`, `%/` bracket jump, `{/}`, `H/M/L`, page/half-page; operators `d/c/y` with counts, doubled lines and text objects; direct edits `x/X/D/C/Y/S/s/r/J/~/p/P`; visual char/line/block; registers with search-register refusal; `/ ? n N * #`, `:`, `u`/`Ctrl+r`, `.` and insert entries `i/I/a/A/o/O`. Live receipt 02/04/11/12 shows `dd` and `x d` behavior. |
| VIM dispatch selected by `vim_mode` without altering the Helix path when off | `commands/editor.rs::editor_buffer_key` routes to `editor_vim::vim_buffer_key` only when `EditorState.vim_mode` and mode is not Insert; `dispatch_editor_key` syncs the global flag; `app/mod.rs::on_key_inner` gives VIM Normal/Visual ownership ahead of center-tab chords; `editor_keymap` 18, `keymap` 30, `input` 84 (two pre-existing `async_cmd_tests` failures skipped), editor tests 356 | pass | Helix dispatch, configured Normal bindings, space menus, and the Helix keymap resolver remain in place when `vim_mode` is false. Receipt 11 shows Helix `dd` leaves both lines; 12 shows Helix `x d` deletes a line; 02 shows VIM `dd` deletes a line. |
| TUI VIM alternatives, profile chrome and help | `commands/editor_vim.rs::refresh_profile_bindings` rebuilds `ui_state.bindings`, `panel_bindings` and `help_lines` through `build_bindings` and `build_help_lines`; `components/editor.rs::{EditorWidget::profile,ClusterWeight::Profile}`; `components/dialogs/help.rs::searchable_help_rows`; `input.rs::build_help_lines` profile line; profile-switch unit tests assert changed bindings/help | pass | Screens 01/04/08/10/13 show the `VIM`/`HELIX` profile label; switch unit test asserts `Editor profile: VIM` / `Helix` in help lines. A transient notice can occupy the row until the next edit clears it (be7bfd887). |
| Switch from composer and editor; immediate, global and persisted; alias coverage | Catalog version **28** adds `/vim` (`vim` → `EnableVimMode`) and `/helix` (`helix`, alias `/hx` → `DisableVimMode`); `BuiltinSlashAction::{Vim,Helix}`; `EditorCommandName::{VimMode,HelixMode}` parses `vim` and `helix`/`hx`; `switch_vim_profile` → `apply_vim_profile_with` updates both flags, resets `VimState`, leaves Insert/Select, rebuilds bindings/help, writes `vim_mode` through `config_write::apply_delta(ConfigLayerKind::Global, ConfigDelta::new("vim_mode", ...))` | pass | Live receipt phases A–D: composer `/vim` sets true; `:hx`, `:vim`, `:helix` each switch and write the expected config; composer `/hx` and `/helix` set false; restart restores VIM then `:helix` switches to HELIX. Config snapshots under `logs/config-*.txt`. |
| Mid-insert switch returns to Normal; failed persistence keeps the live switch and reports it | `apply_vim_profile_with` calls `enter_editor_normal` + `finish_insert` when enabling while Insert, clears Select presentation; unit test `vim_profile_switch_mid_insert_returns_to_normal_and_owns_paste`; unit test `vim_profile_switch_updates_bindings_help_notice_and_persists_through_the_writer` covers successful persistence, refusal with `disk full`, live switch retention, notice and toast; `docs/toast-disposition.toml` records the error toast | pass | Failure path is unit-tested, not driven live (no read-only config fixture in the receipt). |
| Profile-only motion proof and restart persistence via tui-test | Receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k002-live/` at clean HEAD `3ad5d69c1d2fc46764ba09e2a13d0ef40a1df3e5` (empty git status/diff hashes): driver exit 0; 13 text captures and 12 PNG screenshots; phases A–D cover composer `/vim`, `/hx`, `/helix`, editor `:hx`, `:vim`, `:helix`, VIM `dd`, Helix `dd` no-op and `x d`, restart persistence, and unchanged fixture files on disk | pass | Restart restored the unsaved editor draft in `VIM` (screen 08), proving profile persistence; final config is `{"vim_mode": false}` and all three fixture worktrees are clean. No model turn or provider secret used. |
| Documentation updates with dated source verification | `docs/tui.md` Editor profiles section and command rows; `architecture/tui.md` VIM profile/global switch contract; `architecture/command.md` counts and catalog version 28; `architecture/overview.md` reconciled counts and source verification; `.opencode/skills/tui/SKILL.md` VIM guidance and single-line source verification | pass | Commits `83c10b062` and `be7bfd887`; skill budget banked to 28 skills / 365,730 bytes; every row re-measured per overview reconciliation. |
| Guards, focused tests and `scripts/verify.sh quick` pass | `logs/focused-tests.txt`: config editor 13, editor_keymap 18, keymap 30, input 84 (two pre-existing baseline failures skipped), editor_vim 22, editor suite 356, command docs 2, command catalog 15, frontend action 4; `logs/static-guards.txt`: 19 guards pass; `logs/verify-quick.txt`: **151 guards passed, 0 failed** in 91.6s, exit 0 | pass | First quick run failed only `check_comment_budget.py` per-file ratio in `help.rs` (0.1893 over 0.1888), recorded in `logs/verify-quick-first-run.txt`; fixed only through sanctioned `--bank`, then quick passed. |

Additional plan requirements:

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| All edits go through the existing edit funnel and undo/register store; no retained text copies in state | `commands/editor_vim.rs` uses `editor::submit_edit` / `editable`, `DocumentSnapshot` reads, `RegisterName`/`write_register_text`, and `EditorEdit`; guards `check_tui_editor_text_authority.py`, `check_tui_editor_apply_path.py`, `check_tui_editor_leaf_authority.py`, `check_tui_editor_key_authority.py` pass | pass | `VimState` holds only gesture state; no buffer copy. |
| Insert-mode text integrity; one pending-prefix state machine | Existing insert path untouched; `finish_insert` only clears gesture and settles cursor; `VimState` lives beside `EditorPrefix` (no second prefix field); `check_tui_editor_prefix_state.py` and `check_tui_editor_text_authority.py` pass; insert-entry and mid-insert tests pass | pass | `vim_profile_only_dispatch_differs_from_helix_and_owns_space` covers profile ownership. |
| Line clamping and counts on trailing-newline documents | `editor_vim::last_reachable_line` clamps line motions to the last cursor-addressable line; `motion_result` uses it; VIM motions test covers G/count/% and paragraph/page motions | pass | Recorded in architecture contract; not a separate guard. |
| Docs and skill cite contracts with dated source verification | `architecture/tui.md`, `docs/tui.md`, `.opencode/skills/tui/SKILL.md` updated with 2026-12-20 verification notes; `check_tui_editor_doc_drift.py`, `check_first_party_skills.py`, `check_doc_budget.py` pass | pass | Skill budget banked; skill guard passes. |

## 3. Production implementation evidence

- `crates/codegg-tui/src/commands/editor_vim.rs` — new VIM grammar module:
  `VimState` gesture state, key classification, Normal/Visual/operator-pending
  steps, motions and find repeats, linewise/charwise operators, text objects,
  registers, search, ex command line, insert entries, undo/redo, repeat insert,
  read-only refusals, `finish_insert`, `escape_normal`, profile switch
  (`switch_vim_profile`, `apply_vim_profile_with`, `refresh_profile_bindings`).
- `crates/codegg-tui/src/app/state/editor.rs` — `EditorState.vim_mode` and
  `EditorState.vim: VimState`; blur clears pending gesture, document attach
  resets VIM state.
- `crates/codegg-tui/src/commands/editor.rs` — sync from the global flag in
  `dispatch_editor_key`; VIM dispatch routing in `editor_buffer_key`; Esc and
  replay insert settlement; ex command arms `:vim` / `:helix` and `:hx`.
- `crates/codegg-tui/src/commands/editor_tests.rs` — 22 VIM tests covering
  motions, find, line/word operators, x/r, text objects, visual modes, text
  objects in visual, registers, search, undo/redo/dot, insert entries,
  read-only refusal, profile switch persistence/failure/aliases/mid-insert,
  profile-only dispatch, bracket/page/screen motions, paste edge cases, colon
  line, tilde/join and line change/yank shortcuts.
- `crates/codegg-tui/src/app/mod.rs` — profile switch dispatch for
  `EnableVimMode`/`DisableVimMode`; VIM Normal/Visual key ownership in
  `App::on_key_inner`; `persist_vim_mode_to_config` test guard.
- `crates/codegg-tui/src/input.rs`, `components/editor.rs`, `app/render.rs`,
  `components/dialogs/help.rs` — profile help line/row, `EditorWidget.profile`
  (`ClusterWeight::Profile`) and `VIM`/`HELIX` chrome.
- `crates/codegg-core/src/command_catalog.rs`, `frontend_action.rs`,
  `crates/codegg-tui/src/command.rs`, `command.rs`/`editor.rs` enum wiring —
  `/vim`, `/helix` (`/hx`) at catalog version 28; `EnableVimMode`/
  `DisableVimMode`; `BuiltinSlashAction::{Vim,Helix}`; `EditorCommandName::{VimMode,HelixMode}`.
- Manifests banked only through sanctioned writers: `docs/toast-disposition.toml`
  (profile-save error toast), `docs/comment-budget.toml` (1,693 files,
  145,803 comment lines, 1,304,822 words, ratio 0.1204),
  `docs/test-portfolio.toml` (ceiling 20,048; reason recorded, baseline
  `8b27edeadcec9d9ce26e9727f687d04bcf5e162d`), `docs/skill-budget.toml`
  (28 skills / 365,730 bytes).

No daemon, protocol, storage, migration, provider or authorization code changed.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-config --lib editor
cargo test -p codegg-tui --lib editor_keymap
cargo test -p codegg-tui --lib keymap
cargo test -p codegg-tui --lib input -- --skip attach_mode_with_a_remote_channel_still_uses_the_remote_input_path --skip socket_daemon_mode_never_takes_the_remote_input_path
cargo test -p codegg-tui --lib editor_vim
cargo test -p codegg-tui --lib commands::editor::tests
cargo test -p codegg-tui --lib command_docs_
cargo test -p codegg-core --lib command_catalog
cargo test -p codegg-core --lib frontend_action
python3 scripts/check_<guard> ... (19 guards recorded in logs/static-guards.txt)
python3 scripts/check_comment_budget.py --bank
python3 scripts/check_test_portfolio.py --bank --reason "..."
python3 scripts/check_toast_disposition.py --write --decisions FILE
python3 scripts/check_first_party_skills.py --bank
cargo fmt --all
scripts/verify.sh quick
```

Results: focused suites all pass (13 / 18 / 30 / 84 / 22 / 356 / 2 / 15 / 4);
19 relevant static guards pass; `scripts/verify.sh quick` **151 guards passed,
0 failed** in 91.6s, exit 0. The first quick run failed only the per-file
comment ratio in `components/dialogs/help.rs`; sanctioned banking fixed it and
the second run passed. `cargo fmt --all` changed only K002-owned files.

- Live tui-test receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k002-live/`
  at clean HEAD `3ad5d69c1d2fc46764ba09e2a13d0ef40a1df3e5` (empty
  `git-status-at-run.txt`/`git-diff-stat-at-run.txt`; provenance records
  binary sha256, tui-test 0.1.1, fixture heads, isolated
  `HOME`/`CODEGG_DATA_HOME`/`CODEGG_DAEMON_HOME`, `provider_fixture=none`):
  driver exit 0, 13 text captures, 12 PNG screenshots, config snapshots
  `logs/config-*.txt`, fixtures unchanged on disk. Phases A–D: composer `/vim`
  → VIM open and `dd`; editor `:hx` → notice/config false → Helix `x d`;
  `:vim`, `:helix`, `:vim` notices/config values; restart same runtime → VIM
  restored draft; `:helix`; beta `/vim` then `/hx` → HELIX, `dd` no-op,
  `x d` deletes; gamma `/vim` then `/helix` → HELIX.
- Not run: `scripts/verify.sh full` (prohibited by workorder rule); no push.

## 5. Invariant review

- **Helix default unchanged when VIM is off**: VIM dispatch is gated on
  `EditorState.vim_mode`; `handle_normal_key`, configured Normal bindings and
  space menus are untouched when off. Keymap/input/editor suites and receipt
  phases B–D confirm the Helix path.
- **All edits flow through the existing funnel**: VIM uses `submit_edit`/
  `editable`, `EditorEdit` transactions and the shared undo tree/register
  store; no second buffer copy; text authority and apply-path guards pass.
- **Insert-mode text integrity**: the Insert path is unchanged; VIM's
  `finish_insert` only settles the cursor and gesture; insert-entry and
  mid-insert switch tests pass.
- **One pending-prefix state machine**: VIM gesture state lives in
  `EditorState.vim`, beside the existing `EditorPrefix` field; no second
  prefix field was added; `check_tui_editor_prefix_state.py` passes.
- **Immediate, global, persisted switch**: `apply_vim_profile_with` updates
  both mode flags, bindings, panel bindings, help and chrome synchronously;
  persistence goes through `config_write::apply_delta(ConfigLayerKind::Global, ...)`;
  a failed write keeps the live switch with a notice/toast.
- **Read-only safety**: mutating VIM entries check `editable` and show the
  existing read-only notice; search register writes are refused; yanks on
  read-only buffers copy without editing.

## 6. Failure and recovery review

- **Config write failure**: unit test drives a refused save (`disk full`);
  the live switch remains, editor notice and error toast report it. Restart
  reloads the last persisted value.
- **Mid-insert switch**: enabling VIM during Insert returns to Normal via
  `enter_editor_normal` + `finish_insert`; covered by unit test.
- **Pending gesture/visual cancel**: `Esc` cancels pending operators/find/
  register/text-object and exits Visual; covered by VIM tests.
- **Document boundaries**: line motions clamp to `last_reachable_line`;
  trailing-newline phantom line is not addressable; covered by motions test.
- **Read-only document/register**: refusals keep the buffer unchanged and
  surface notices; covered by `vim_read_only_attachment_refuses_edits_visibly`
  and `vim_registers_named_blackhole_and_search_refusal`.
- **Restart**: profile flag is read from `vim_mode` at construction; receipt
  phase B confirms a relaunch (including existing daemon draft restoration)
  follows the persisted profile. No async handle or daemon resource added.

## 7. Migration and compatibility review

- No storage schema, protocol, or daemon DTO change.
- Existing `vim_mode: true` config users now get the full VIM editor layer;
  the default (`false`/unset) remains Helix; no config schema rename.
- `/vim`, `/helix`, `/hx`, `:vim`, `:helix`, `:hx` are additive command/catalog
  entries at catalog version 28; built-in command count is 88 with 81
  `BuiltinSlashAction` variants.
- Rollback is reverting the K002 commits; only a pre-existing boolean config
  key is written, and persisted value is limited to the user's chosen profile.

## 8. Security review

- Config writes use `codegg::config::config_write::{ConfigDelta, apply_delta}`
  with `ConfigLayerKind::Global`; no arbitrary path write or secret value is
  introduced; the profile flag is a boolean.
- `check_config_write_authority.py`, authorization, writer-disposition, toast
  disposition, frontend-action and command-catalog guards pass.
- No process spawn, tool surface, network access, or terminal key forwarding
  changed; no secrets in code, fixtures, config snapshots or receipt.
- `docs/toast-disposition.toml` records the one new toast site
  (`apply_vim_profile_with` error) as `alert`.

## 9. Documentation and operations

Updated with dated `## Source verification` (2026-12-20):

- `docs/tui.md` — command rows for `/vim`, `/helix`/`/hx`; `Editor profiles:
  Helix and VIM` covering switching, persistence, chrome/notice behavior,
  grammar coverage, registers and read-only behavior.
- `architecture/tui.md` — contract for profile ownership, dispatch,
  `VimState`, grammar coverage, switch/persistence, chrome/help wiring and
  source verification.
- `architecture/command.md` — command-surface counts updated to 88 commands,
  164 forms, 81 variants, catalog version 28 and VIM entries.
- `architecture/overview.md` — 13 stale count rows reconciled to
  `scripts/measure_overview_counts.py` / `measure_test_portfolio.py` /
  `command_surface_census.py`, tool-method prose refreshed, K002 count
  reconciliation and dated source verification appended.
- `.opencode/skills/tui/SKILL.md` — VIM profile/global-switch guidance with
  path+symbol citations and single-line source verification; skill budget
  banked to 28 skills / 365,730 bytes.
- Planning: this closure record; plan 002 status updated; plan 003 active;
  roadmap §11 K002 closed and K003 active; `plans/registry.md` rows and dated
  source verification appended; workorder 6 progress appended and living-list
  status updated.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Live receipt does not exercise the config-write failure path or read-only document/register refusals; both are unit-tested (`vim_profile_switch_updates_bindings_help_notice_and_persists_through_the_writer`, `vim_read_only_attachment_refuses_edits_visibly`, `vim_registers_named_blackhole_and_search_refusal`). | Runtime failure behavior is covered by tests, not screenshots. | Carry forward to later live passes if GUI/config-failure coverage becomes a requirement. |
| low | A transient editor notice (for example the profile-switch confirmation) can occupy the bottom row and hide the `VIM`/`HELIX` profile label until the next edit clears it; documented in `docs/tui.md` and `architecture/tui.md` (commit `be7bfd887`). | Profile label returns automatically; no functional loss. | None; recorded behavior. |
| low | Pre-existing unrelated baseline failures remain: `cargo test -p codegg-tui --lib async_cmd_tests::` fails `attach_mode_with_a_remote_channel_still_uses_the_remote_input_path` and `socket_daemon_mode_never_takes_the_remote_input_path`; `cargo check --workspace --tests` has the pre-existing `frontend_parity` compile failure. | Verification excludes only these known baseline failures. | Existing baseline; not introduced by K002. |
| low | Workorder 6 Goal 4 asks to push to remote, while the standing rule for this worktree forbids pushing; the living list's workorder 6/7 paths point at nonexistent `workorder5/` files. | No remote push performed; status updates target actual `workorder6/` document and only the living-list status. | Recorded conflict; local commits only. |

## 11. Roadmap disposition

K002 closed. K003 (`plans/implementation/tui-keymap-and-vim-parity/003-helix-and-vim-parity-audit.md`)
is unblocked and active; no other plan depended on K002. No roadmap revision is required.

## 12. Registry updates

- `plans/registry.md` active roadmap row updated: K001/K002 closed, K003
  active; K002 closure path and commits recorded.
- Active implementation-plan row for K002 marked closed; K003 row active and
  unblocked by K002 closure; K002 added to `## Recently closed or conditionally
  closed work`.
- Dated `## Source verification` entry appended with implementation commits,
  verification, banking, live receipt and no-push record.
- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md` §11 K002 closed,
  K003 active; `plans/implementation/tui-keymap-and-vim-parity/002-vim-profile-and-global-switch.md`
  status closed with closure record/receipt.

## Source verification

2026-12-20: checked against commits `db18a6cf8`, `83c10b062`, `3ad5d69c1`,
`be7bfd887` (`crates/codegg-tui/src/commands/editor_vim.rs`,
`crates/codegg-tui/src/commands/editor.rs`,
`crates/codegg-tui/src/commands/editor_tests.rs`,
`crates/codegg-tui/src/app/state/editor.rs`, `crates/codegg-tui/src/app/mod.rs`,
`crates/codegg-tui/src/input.rs`, `crates/codegg-tui/src/components/editor.rs`,
`crates/codegg-tui/src/app/render.rs`,
`crates/codegg-tui/src/components/dialogs/help.rs`, `crates/codegg-tui/src/editor.rs`,
`crates/codegg-core/src/command_catalog.rs`,
`crates/codegg-core/src/frontend_action.rs`, `docs/tui.md`,
`architecture/tui.md`, `architecture/command.md`, `architecture/overview.md`,
`.opencode/skills/tui/SKILL.md`, the implementation plan/roadmap/registry, and
the live receipt package at
`/Users/davidbowman/projects/screenshots/workorder6/receipts/k002-live/`
(`provenance.txt`, `logs/focused-tests.txt`, `logs/static-guards.txt`,
`logs/verify-quick-first-run.txt`, `logs/verify-quick.txt`, `logs/config-*.txt`,
`text/` and `screens/` captures). Re-ran focused tests, 19 static guards and
`scripts/verify.sh quick` as recorded in §4. No push.
