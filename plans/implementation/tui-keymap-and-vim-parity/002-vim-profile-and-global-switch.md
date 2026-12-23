# TUI Keymap and VIM Parity Milestone 002 — VIM Profile and Global Switch

Status: closed (implemented) — closure `plans/closure/tui-keymap-and-vim-parity/002-status.md`; implementation commits `db18a6cf8`, `83c10b062`, `3ad5d69c1`, `be7bfd887`; live receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k002-live/`

Repository baseline: `11758c2d9` on `feat/auto-20261217-8ab62ae2`

Source roadmap:

- `plans/subsystems/tui-keymap-and-vim-parity-roadmap.md#milestone-2--vim-profile-and-global-switch`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Applicable ADRs:

- `plans/adrs/ADR-0106-unified-focus-scoped-keymap-and-vim-profile.md`

Primary class: capability

## 1. Objective

Add a separate VIM motion layer for the editor with broad stock VIM parity and TUI VIM
alternatives, selectable globally and persisted via `/vim`, `:vim`, `/helix`, `/hx`, `:helix`,
`:hx`.

## 2. Why this milestone is ready

- K001 supplies the resolver, scoped config and action catalog.
- Existing editor primitives (motions, selection ranges, delete/change/yank/paste BufferKey
  funnels, undo tree, registers) can be reused without changing text authority.

## 3. Current implementation evidence

- `editor.rs` implements Helix verbs/prefix grammar; `EditorMode` has Normal/Insert/Select.
- `vim_mode` config switches TUI `VIM_BINDINGS` and help only.
- `commands/editor.rs::handle_normal_key` owns Helix Normal-mode dispatch.
- `editor.rs` has search, `:` command line, undo/redo tree, registers, insert session.

## 4. Invariants that must not regress

- When VIM mode is off, Helix dispatch and defaults are unchanged.
- All edits flow through the existing `BufferKey`/`apply_local`/undo funnel; no retained text
  copies in state.
- Insert printable text integrity; single pending-prefix field invariant (VIM state lives
  outside `TuiDocumentPresentation` or inside `EditorPrefix` as a payload).
- Mode switch is immediate, global and persisted; config write stays authorized.

## 5. Scope

### In scope

- Dedicated VIM grammar module for Normal/Visual + insert entry: h/j/k/l, w/b/e/W/B/E, 0/^/$,
  gg/G, counts, f/F/t/T/;,, %, {/}, H/M/L, operators d/c/y/~/p/P/x/X/r/J, doubled operators
  (dd/cc/yy), text objects iw/aw/i(/a(/i[/a[/i{/a{/i"/a" and sentences/paragraphs where
  practical, visual char/line/block selection, registers, undo/redo, repeat insert where
  supported, search / ? n N, ex `:` commands, insert entry i/I/a/A/o/O.
- VIM dispatch selected by `vim_mode` without altering Helix path when off.
- TUI VIM binding alternatives where applicable and help/profile indicator.
- `/vim`, `/helix`, `/hx` commands in catalog/TUI dispatch; `:vim`, `:helix`, `:hx` editor ex
  commands; persisted `vim_mode` global config write.
- Tests and tui-test receipt for switching from composer and editor and profile-only motions.

### Explicitly out of scope

- Full Vimscript, macros beyond existing recorder reuse, plugins.
- Changing Helix default keymap.

## 6. Required production changes

### Core/domain

- Command catalog entries for `/vim`, `/helix` (alias `/hx`) and help text.

### Storage and migrations

- None (existing `vim_mode` config key).

### Protocol and DTOs

- None.

### Runtime and concurrency

- Profile switch updates `ui_state.vim_mode`, recomputed bindings/help/panel context and editor
  dispatch synchronously; config write to global layer; persistence errors surfaced as notice.

### Frontend or operator surface

- `crates/codegg-tui/src/commands/editor_vim.rs` (or equivalent module): VIM state/grammar.
- `app/state/editor.rs`: VIM state field (pending operator/count/register/visual).
- `editor.rs`: editor ex command enum/parser additions for `vim`/`helix`/`hx`.
- `commands/editor.rs`: route Normal dispatch to VIM module when `vim_mode`; set/clear VIM state.
- `input.rs`: VIM alternatives in global map, help entries/profile.
- `app/mod.rs` + command dispatch: switch commands and persistence; regenerate bindings/help.

### Security and authorization

- Config write via `config_write::apply_delta(ConfigLayerKind::Global, ...)`, respecting
  config-write authority; no secrets.

### Documentation and static guards

- Document VIM layer/switch/persistence and parity scope; update guards for deliberate
  dispatch additions; update skills/docs with source verification.

## 7. Ordered work packages

### Work package A — VIM grammar and state

Intent: implement VIM motion/operator/edit dispatch in a separate module using existing edit
funnels.

Acceptance evidence: unit tests for motions/operators/text objects/visual/registers/undo/redo.

### Work package B — Profile switch, persistence and TUI alternatives

Intent: `/vim`/`:vim` etc., persisted `vim_mode`, global binding/help update, TUI VIM map.

Acceptance evidence: unit tests for commands, persistence and binding swap.

### Work package C — Live tui-test proof

Intent: drive codegg TUI switching from composer/editor and verifying only-VIM/only-Helix
motions and restart persistence.

Acceptance evidence: receipt under workorder6 receipts with text + PNG captures.

## 8. Failure, cancellation, restart, and contention semantics

Config write failure keeps immediate switch in memory and reports notice; restart reloads last
persisted value. Profile switch mid-insert-mode safely returns to Normal where required.

## 9. Compatibility and migration

Existing `vim_mode` config true users now get the full VIM editor layer; false/default remain
Helix. No config schema rename.

## 10. Required tests

Focused VIM grammar tests, switch command tests incl. persistence and aliases, Insert text
integrity, Helix non-regression suite, tui-test receipt for switch and profile-only motions.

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

- broad stock VIM motions/operators work in VIM mode; Helix behavior unchanged when off;
- switching works from composer and editor, immediately and persisted across restart;
- profile-only motion proof (Helix keys do not act as Helix in VIM and vice versa) via tui-test.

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

**2026-12-20** — K002 closure review: checked the implemented VIM module, dispatch/state/help wiring, catalog/actions, docs, tests, guards, quick result, and live receipt against commits `db18a6cf8`, `83c10b062`, `3ad5d69c1`, `be7bfd887`; closure `plans/closure/tui-keymap-and-vim-parity/002-status.md`. No push.
