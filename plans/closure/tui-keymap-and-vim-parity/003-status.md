# TUI Keymap and VIM Parity Milestone 003 — Closure Status

Status: **closed** (2026-12-20)

Source implementation plan:

- `plans/implementation/tui-keymap-and-vim-parity/003-helix-and-vim-parity-audit.md`

Source subsystem roadmap:

- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md` (K003)

Applicable ADR:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`

Repository baseline reviewed: `11758c2d9` on `feat/auto-20261217-8ab62ae2`

Implementation commits:

- `2ed8669e4` — Implement Helix and VIM parity audit fixes
- `4afa5d68f` — Document Helix and VIM parity and bank budgets
- `2b034dcd3` — Record Helix and VIM stock divergences from the parity audit

Live receipt: `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`

## 1. Executive finding

K003 is complete. Both motion layers were audited in tandem against local stock
Helix 25.07.1 and Vim 9.1, using source review, headless Vim probes, stock Helix
`tui-test` captures, and a live `tui-test` pass over codegg itself. No unrecorded
parity defect remains from the Helix or VIM checklists. The audit added the missing
Helix Normal `Home`/`End`/`Ctrl+b`/`Ctrl+f` and increment/decrement bindings, Helix
Insert navigation keys, and the VIM motions and operators `_`, `g_`, `ge`, `gE`,
`(`, `)`, `g0`, `g$`, `gj`, `gk`, `gJ`, `>`/`<`, `g~`/`gu`/`gU`, visual `D X C S Y >
`< r<char>`, `Ctrl+a`/`Ctrl+x` number edits, and `zz`/`zt`/`zb` view alignment.
Every deliberate divergence from stock is recorded in `docs/tui.md` and
`architecture/tui.md`. Focused suites, the full `codegg-tui` library run, 19 static
guards and `scripts/verify.sh quick` pass. The live receipt at clean
`4afa5d68f2bb212128dab7d96237dd8daf04e373` has 28 text captures, 28 PNG screenshots,
48 stock Vim probe rows and 8 stock Helix captures. No daemon, protocol, storage or
migration code changed; no push was performed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| WP-A Helix audit matrix against stock Helix 25.07.1 | `audit-matrix.md` WP-A table; stock captures under `stock/helix-*.txt`; live captures 18–28; `editor_tests.rs` Helix tests | pass | Covers Normal motion, goto leaves, Home/End, page motion, increment/decrement, Insert navigation, editing chords and Helix-only features. |
| WP-B VIM audit matrix against stock Vim 9.1 | `audit-matrix.md` WP-B table; `stock/vim-probes.txt` (48 rows); `driver/stock-vim-probes.vim`; live captures 01–17; VIM tests | pass | Covers motions, counts, goto leaves, line bounds, sentences, case and indent operators, join, visual commands, increment rules, view alignment and deliberate omissions. |
| Discovered Helix gaps fixed | `commands/editor.rs`, `commands/editor_vim.rs::increment_number_at_cursor`, `editor.rs::view_align_line`; tests `helix_normal_home_end_and_page_chords_move_the_cursor`, `helix_normal_ctrl_a_and_ctrl_x_increment_numbers_with_counts`, `insert_mode_home_end_and_page_keys_move_the_cursor`; live 19–28 | pass | Normal Home/End, `Ctrl+b`/`Ctrl+f`, `Ctrl+a`/`Ctrl+x` and Insert Home/End/PageUp/PageDown. |
| Discovered VIM gaps fixed | `commands/editor_vim.rs` (`previous_word_end`, `transform_case`, `sentence_boundaries`, `apply_visual_line_delete`, `apply_visual_indent`, `replace_visual_char`, `ranges_covered_lines`); `editor_tests.rs` nine new VIM tests; live 02–12, 14–16 | pass | Motions `_`, `g_`, `ge`, `gE`, `(`, `)`, `g0`, `g$`, `gj`, `gk`, `gJ`; indent/case operators and visual commands; `zz`/`zt`/`zb`. |
| Increment/decrement parity and numeric edge cases | Shared `increment_number_at_cursor`; `vim_increment_and_decrement_edit_numbers_with_counts_and_hex`; live 04–07, 19–20; stock probes `ctrl_a_*`, `ctrl_x_*` | pass | Decimal unpadded; hex/octal preserve digit width; invalid octal falls back decimal; negative values and counts; no-token no-op; read-only refusal. |
| Indent operators and detected indent unit | Shared `detect_indent_unit`; `vim_indent_operators_use_the_detected_unit_on_lines_and_motions`; live 11–12; stock indent probes | pass | Doubled, motion, visual and empty-range fallback; `d>>`/`d2>` no-op; detected unit (four-space fallback) is a recorded divergence from Vim `shiftwidth`. |
| Deliberate divergences explicit and documented | `docs/tui.md` and `architecture/tui.md` divergence lists; `audit-matrix.md` conclusions; commit `2b034dcd3` | pass | Helix `LineEnd` boundary, Helix token increment vs selection increment, VIM detected indent vs `shiftwidth`, `gq` unbound, and existing out-of-scope items. |
| Unit/regression tests for every fix | `logs/focused-tests.txt`: config editor 13, editor_keymap 18, keymap 30, input 84 (two pre-existing baseline failures skipped), editor_vim 31; full `codegg-tui --lib` 4,174 passed, 0 failed, 1 ignored, 2 filtered | pass | 12 new test functions added in `2ed8669e4`; test portfolio banked to 20,060 through the sanctioned script. |
| Live `tui-test` receipt with stock comparisons | `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`: `provenance.txt`, `captures.log`, `text/` (28), `screens/` (28), `stock/` (8 + 48 rows), `logs/`, `audit-matrix.md` | pass | Driver exit 0 at clean HEAD `4afa5d68f`; empty git status/diff hashes; fixture files and config snapshots recorded; no model turn or provider secret. |
| Guards, quick verification and planning corpus | `logs/static-guards.txt`: 19 guards pass; `logs/verify-quick.txt`: 151 guards passed, 0 failed; `check_planning_corpus_authority.py` pass | pass | Pre-closure quick failed only `cargo fmt --check --all`; `cargo fmt --all` formatted only K003 files (`logs/verify-quick-preclosure.txt`). |
| Closure planning, workorder 6 and living-list updates | This record; plan 003 closed; roadmap §11; `plans/registry.md`; workorder 6 progress log; living-list status | pass | Scope paths and no-push rule preserved; living-list path discrepancy recorded. |

Additional plan requirements:

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Helix default remains the default and VIM changes stay behind `vim_mode` | `commands/editor.rs` routes only when `EditorState.vim_mode`; live 17–28 after `:helix` switch; shared increment/view helpers used by both profiles | pass | No change to Helix selection or tree-sitter behavior. |
| Text authority and edit funnel preserved | All mutations use `submit_edit`/`editable` and `EditorEdit`; `increment_number_at_cursor`, indent/case/visual helpers build edits through the existing funnel; no retained buffer copy in state | pass | `check_tui_editor_text_authority.py`, `check_tui_editor_apply_path.py`, `check_tui_editor_leaf_authority.py`, `check_tui_editor_prefix_state.py` pass. |
| Single pending-prefix state machine and document bounds | New VIM states use the existing `VimState` pending fields; `sentence_boundaries`, `previous_word_end`, `line_last_nonblank`, `doc_last_offset` clamp to document contents; no second prefix mechanism | pass | `check_tui_editor_prefix_state.py` passes. |
| Documentation and records cite dated source verification | `docs/tui.md`, `architecture/tui.md`, `.opencode/skills/tui/SKILL.md` updated with 2026-12-20 verification; this closure and planning records dated 2026-12-20 | pass | `check_tui_editor_doc_drift.py` reports 52 leaf gestures and 106 chords documented; skill metadata and budget guards pass. |

## 3. Production implementation evidence

- `crates/codegg-tui/src/commands/editor.rs` — Helix Normal `Home`/`End`
  mapped to line start/content boundary, `Ctrl+b`/`Ctrl+f` page up/down,
  `Ctrl+a`/`Ctrl+x` routed through the shared increment helper; Insert
  `Home`/`End`/`PageUp`/`PageDown` handling.
- `crates/codegg-tui/src/commands/editor_vim.rs` — `_`, `g_`, `ge`/`gE`, `g0`,
  `g$`, `gj`/`gk`, `gJ`, sentence motions `(`/`)`, indent/outdent operators and
  doubled forms, case operators `g~`/`gu`/`gU`, visual `D X C S Y > < r<char>`,
  shared number-token increment/decrement helper, `zz`/`zt`/`zb` view alignment,
  and line/sentence/visual range clamping.
- `crates/codegg-tui/src/editor.rs` — `view_align_line` shared viewport helper
  used by VIM view commands; existing edit/undo primitives reused.
- `crates/codegg-tui/src/commands/editor_tests.rs` — 12 new tests in `2ed8669e4`
  covering Helix Home/End/page/increment, Insert navigation, and VIM goto leaves,
  `gJ`, case operators, sentences, indent operators, visual uppercase/replace,
  increment/decrement and view alignment.
- `crates/codegg-tui/src/command_route_tests.rs`,
  `crates/codegg-tui/src/commands/dispatch_tests.rs`,
  `crates/codegg-tui/src/components/dialogs/help.rs` — key-route/help updates for
  the audited chords.
- `docs/tui.md`, `architecture/tui.md`, `.opencode/skills/tui/SKILL.md` — parity
  and divergence contracts with dated source verification.
- Manifests updated only through sanctioned writers: `docs/comment-budget.toml`
  and `docs/skill-budget.toml` in `4afa5d68f`; `docs/test-portfolio.toml` banked
  to ceiling 20,060 for the 12 new tests.

No daemon, protocol, storage, migration, provider, authorization or config resolver
code changed.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-config --lib editor
cargo test -p codegg-tui --lib editor_keymap
cargo test -p codegg-tui --lib keymap
cargo test -p codegg-tui --lib input -- --skip attach_mode_with_a_remote_channel_still_uses_the_remote_input_path --skip socket_daemon_mode_never_takes_the_remote_input_path
cargo test -p codegg-tui --lib editor_vim
cargo test -p codegg-tui --lib -- --skip attach_mode_with_a_remote_channel_still_uses_the_remote_input_path --skip socket_daemon_mode_never_takes_the_remote_input_path
python3 scripts/check_test_portfolio.py --bank --reason "K003 Helix and VIM parity fixes add 12 regression tests covering motions, case/indent/visual operators, incremental number edits, sentence ranges and viewport alignment."
python3 scripts/check_<guard> ... (19 guards recorded in logs/static-guards.txt)
cargo fmt --all
scripts/verify.sh quick
```

Results: focused suites all pass (13 / 18 / 30 / 84 / 31); full
`codegg-tui --lib` 4,174 passed, 0 failed, 1 ignored, 2 filtered; 19 relevant static
guards pass; final `scripts/verify.sh quick` **151 guards passed, 0 failed** (log
`logs/verify-quick.txt`). The pre-closure quick run failed only `cargo fmt --check
--all`; `cargo fmt --all` changed only `editor_tests.rs`, `editor_vim.rs` and the
banked test-portfolio manifest, then the final run passed.

- Live tui-test receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`
  at clean HEAD `4afa5d68f2bb212128dab7d96237dd8daf04e373` (empty
  `git-status-at-run.txt`/`git-diff-stat-at-run.txt`; provenance records binary
  sha256 `7d291bd4de69370dd56bfcb6e15c2f20be1324a6f5b5f393486d2d5356725a0c`,
  `tui-test 0.1.1`, stock binaries and sha256s, isolated `HOME`/data/daemon dirs,
  `provider_fixture=none`): driver exit 0, 28 text captures, 28 PNG screenshots,
  48-row stock Vim probe, 8 stock Helix captures, fixture-before/after snapshots
  and config snapshots. Live steps cover VIM open, `gUw`/`gUU`, increment and
  decrement counts/hex/octal, visual `VjD` with undo, visual `vlrX`, indent/outdent,
  `:open nav.txt`, `zz`/`zt`/`zb`, `:helix` switch with config persistence, Helix
  open, Helix increment/decrement, Normal Home/End, Insert Home/End, page down/up
  and Insert PageDown/PageUp.
- Stock comparisons used `/usr/bin/vim` Vim 9.1 and `/usr/local/bin/hx` Helix
  25.07.1 (`a05c151b`); outputs are in `stock/`.
- Not run: `scripts/verify.sh full` (prohibited by workorder rule); no push.

## 5. Invariant review

- **Helix remains the default; VIM remains profile-gated**: all new behavior is
  selected through the existing profile dispatch; Helix-only selection and
  tree-sitter behavior is untouched. Live captures 17–28 exercise the Helix path
  after switching from VIM.
- **All edits go through the existing edit funnel**: new VIM and Helix edits use
  `submit_edit`/`editable`, `EditorEdit`, the shared undo tree and register store;
  no buffer copy is stored in gesture state. Text-authority and apply-path guards
  pass.
- **Single pending-prefix state machine**: new VIM motions extend `VimState`; no
  second prefix field or legacy mechanism was introduced.
- **Document bounds and empty ranges**: line, sentence, word and document-offset
  helpers clamp to reachable content; empty indent ranges fall back to the cursor
  line; `d>>`/`d2>` remain no-ops.
- **Read-only attachments**: increment/decrement and existing mutating paths check
  `editable` and surface the existing read-only notice; unit test covers the new
  refusal.
- **Config durability**: `:helix`/`:vim` still write `vim_mode` through the existing
  config-write authority; the live receipt confirms `{"vim_mode": false}` after
  `:helix`.

## 6. Failure and recovery review

- **Invalid or absent numeric token**: increment/decrement leaves text and cursor
  unchanged; invalid leading-zero octal falls back to decimal; covered by unit
  tests and stock probes.
- **Read-only document**: mutating commands refuse with the existing notice;
  covered by unit test (`vim_increment_and_decrement_edit_numbers_with_counts_and_hex`
  and `vim_read_only_attachment_refuses_edits_visibly`).
- **Empty or clamped ranges**: indent and case operators clamp to document lines;
  view commands clamp at last page and do not move the cursor.
- **Restart/cancellation**: no async handle or daemon resource was added; editor
  state resets through existing document attach/blur paths. The live driver
  restarts none of the profile state beyond the config snapshot already checked.
- **Stock divergence handling**: divergences are recorded rather than hidden; no
  recovery path depends on stock behavior that codegg does not model.

## 7. Migration and compatibility review

- No storage schema, protocol, daemon DTO, config schema or migration change.
- Existing Helix bindings remain valid; new bindings are additive in the Helix
  dispatch and in the VIM grammar.
- VIM indent uses the detected document indent unit with a four-space fallback
  instead of Vim `shiftwidth`; this is documented as a deliberate divergence.
- Helix `Ctrl+a`/`Ctrl+x` operate on the number token under the cursor rather than
  the current selection; documented as the single-cursor adaptation.
- Rollback is reverting `2ed8669e4`, `4afa5d68f`, `2b034dcd3` and the closure commit;
  no persisted value was added beyond the existing `vim_mode` flag.

## 8. Security review

- No process spawn, network access, provider credential, tool surface or arbitrary
  file path was introduced.
- Editor mutations remain bounded by the active document and read-only guard;
  `check_tui_editor_text_authority.py` and apply-path/leaf guards pass.
- No secrets appear in fixtures, stock probes, logs or receipts; the live driver
  records `provider_fixture=none` and sends no model turn.
- Documentation/skill budgets were banked through their sanctioned scripts; the
  test ceiling was raised only through `check_test_portfolio.py --bank --reason`.

## 9. Documentation and operations

Updated with dated `## Source verification` (2026-12-20):

- `docs/tui.md` — Helix/VIM parity behavior and deliberate divergences, plus
  live-profile guidance.
- `architecture/tui.md` — contract for the new motions, shared increment helper,
  view alignment, visual commands, indent detection and recorded divergences.
- `.opencode/skills/tui/SKILL.md` — path+symbol citations for the parity verifier
  and single-line source verification; skill budget banked in `4afa5d68f`.
- `plans/implementation/tui-keymap-and-vim-parity/003-helix-and-vim-parity-audit.md` —
  closed with commits and receipt.
- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md` §11 — K003 closed and
  subsystem closed; source verification updated.
- `plans/registry.md` — active roadmap/plan rows, recently closed row and narrative
  updated.
- `work_order_6.md` — K003 closure appended; living-list status updated to DONE
  while preserving the recorded path discrepancy.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Recorded deliberate divergences remain: Helix `End`/`$`/`gl` content-boundary semantics; Helix `Ctrl+a`/`Ctrl+x` token increment rather than selection increment; VIM detected indent unit rather than `shiftwidth`; `gq` unbound; VIM single-cursor and existing out-of-scope features. | Users moving from stock Helix/Vim see documented differences. | None for K003; revisit only if a future roadmap reopens parity. |
| low | Live receipt does not exercise read-only refusal or config-write failure; both are covered by focused unit tests. | Runtime failure behavior is unit-tested, not screenshot-proven. | Carry forward if a live failure-injection pass becomes a requirement. |
| low | Pre-existing unrelated baseline failures remain: `cargo test -p codegg-tui --lib async_cmd_tests::` misses the two known tests and `cargo check --workspace --tests` has the pre-existing `frontend_parity` compile failure. | Verification excludes only those known baseline failures. | Existing baseline; not introduced by K003. |
| low | Workorder 6 Goal 4 asks to push to remote, while the standing worktree rule forbids pushing; the living list path for workorder 6 points at nonexistent `workorder5/work_order_6.md`. | No remote push performed; status updates target the actual `workorder6/work_order_6.md`. | Recorded conflict; local commits only. |

## 11. Roadmap disposition

K003 closed; all milestones in `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md`
(K001, K002, K003) are closed. Workorder 6 has no remaining implementation
milestone. No other roadmap or plan depended on K003.

## 12. Registry updates

- `plans/registry.md` active roadmap row updated to closed with K003 closure path
  and commits; active implementation-plan K003 row marked closed; K003 added to
  `## Recently closed or conditionally closed work`; narrative appended with
  verification, receipt, divergences and no-push record.
- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md` §11 K003 closed and
  source verification updated.
- `plans/implementation/tui-keymap-and-vim-parity/003-helix-and-vim-parity-audit.md`
  status closed with closure path, commits and receipt.
- `work_order_6.md` progress log appended; living-list workorder 6 status set to
  DONE (path unchanged).

## Source verification

2026-12-20: checked against commits `2ed8669e4`, `4afa5d68f`, `2b034dcd3`
(`crates/codegg-tui/src/commands/editor.rs`,
`crates/codegg-tui/src/commands/editor_vim.rs`,
`crates/codegg-tui/src/commands/editor_tests.rs`,
`crates/codegg-tui/src/command_route_tests.rs`,
`crates/codegg-tui/src/commands/dispatch_tests.rs`, `crates/codegg-tui/src/editor.rs`,
`crates/codegg-tui/src/components/dialogs/help.rs`, `docs/tui.md`,
`architecture/tui.md`, `.opencode/skills/tui/SKILL.md`, the implementation plan,
roadmap and registry, and the live receipt package at
`/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`
(`provenance.txt`, `audit-matrix.md`, `captures.log`, `text/`, `screens/`, `stock/`,
`logs/focused-tests.txt`, `logs/full-lib-tests.txt`, `logs/static-guards.txt`,
`logs/verify-quick-preclosure.txt`, `logs/verify-quick.txt`). Re-ran focused tests,
19 static guards and `scripts/verify.sh quick` as recorded in §4. No push.

## Record correction — 2026-12-22

Workorder 9 Goal 1 review correction: the K003 receipt holds nine stock Helix
text captures, not eight. The receipt `stock/` directory contains
`helix-ctrl-b.txt`, `helix-ctrl-f.txt`, `helix-increment-selection-a.txt`,
`helix-increment-selection-x.txt`, `helix-increment-single.txt`,
`helix-insert-home-end.txt`, `helix-insert-pagedown.txt`,
`helix-normal-end.txt`, and `helix-normal-home.txt` (plus `versions.txt` and
`vim-probes.txt`). The 28 text/PNG captures and 48-row stock Vim probe are
unchanged. The earlier count of eight in §1 and §4 is off by one; the historical
text is kept as written.
