---
name: tui
description: Operational guide for changing the terminal UI safely - command registration, dispatch
boundaries, async spawn-and-complete pattern, dialogs, and background task lifecycle
version: 1.0.0
tags:
  - tui
  - commands
  - async
  - ratatui
---

# TUI Module Guide

Guide to `crates/codegg-tui/`; contract: `architecture/tui.md`. Each rule names its enforcing symbol/guard.

## Layout

| Path | Purpose |
|------|---------|
| `crates/codegg-tui/src/app/mod.rs` | `App` composition root, construction, facade, shutdown |
| `crates/codegg-tui/src/app/types.rs` | `Dialog`, `TuiMsg`, stable app-facing types |
| `crates/codegg-tui/src/app/state/file_tree.rs` | `FileTreeState`, `InlineEdit`/`InlineEditKind`, `FileMutationFence`, daemon availability mirrors |
| `crates/codegg-tui/src/commands/file_tree.rs` | Files-panel key handler, inline submit/cancel, daemon `WorkspaceFileMutation`/undo/redo requests, listing apply |
| `crates/codegg-tui/src/components/dialogs/files.rs` | `/files` modal box and docked panel; `HINT` is the published keymap model |
| `crates/codegg-tui/src/app/state/repos.rs` | `ReposState` and `ReposConfigDefaults`; cached snapshot, mutation fences, default-repository resolution |
| `crates/codegg-tui/src/commands/repos.rs` | `/repos` refresh, pin, remove/restore, directory browse, new-session and activation flows; `quick_switch` |
| `crates/codegg-tui/src/components/dialogs/repos.rs` | `ReposDialog` — pinned/repository rows, new-session box, directory picker, status bubbles |
| `crates/codegg-tui/src/components/file_tree.rs` | Tree pane rendering and the inline name row by its file/folder icon; `FileTreeView::with_changes` paints changed file/ancestor rows |
| `crates/codegg-tui/src/app/state/workspace_changes.rs` | `WorkspaceChangesState`, `WorkspaceChangedFile`, `WORKSPACE_CHANGES_REFRESH_INTERVAL`; daemon-owned change projection fence, wholesale replacement and strict ancestor directories |
| `crates/codegg-tui/src/commands/workspace_changes.rs` | One `GitRead`/`WorkspaceChanges` request path, refresh triggers, surface-gated tick (`tick_interval`, `service_refresh`) and completion apply (`apply_loaded`) |
| `crates/codegg-tui/src/file_tree.rs` | Tree row/node model and local-root refusal |
| `crates/codegg-tui/src/app/render.rs` | Cached render composition; no I/O or async work |
| `crates/codegg-tui/src/components/space_menu.rs` | Shared contextual space-menu view (`SpaceMenuEntry`, `SpaceMenuView`) and lower-right overlay renderer (`render_space_menu`) |
| `crates/codegg-tui/src/app/space_menu_dispatch.rs` | `App` space-menu toggle/dispatch, per-surface menu providers, and always-visible footer `status_notices` |
| `crates/codegg-tui/src/app/state/space_menu.rs` | `SpaceMenuState` transient open/source/path/context authority |
| `crates/codegg-tui/src/app/project_session.rs` | Active project/session and projection lifecycle |
| `crates/codegg-tui/src/commands/primary_projection.rs` | Default `/core` projection subscription, snapshot install, bounded pre-install events, ack/resync, teardown |
| `crates/codegg-tui/src/app/prompt_turn.rs` | Prompt submission and route-safe turn start |
| `crates/codegg-tui/src/app/state/` | `execution_context.rs` (explicit project scope), `async_request.rs` (finish/fail guard), `routing.rs` (`UiRouteToken`), `work_orders.rs` / `workspace_dashboard.rs` (pure Task and dashboard state) |
| `crates/codegg-tui/src/commands/work_orders.rs` | Project Task flows: composer toggle, sheet prefetch/confirm, `WorkOrderCreate` then chained `WorkOrderTriggerCreate`, view refresh/reorder/mutate, `/tasks` — spawn-and-complete with route+generation stale guards |
| `crates/codegg-tui/src/commands/workspace_dashboard.rs` | `Route::Workspace` flows: open/refresh, `Space` expand, empty-`Enter` descend, `/projects` + `/chat` focus; cancellation is `TuiTaskKind::Workspace` only |
| `crates/codegg-tui/src/command.rs` | Slash-command registry, scoped catalog, discovery metadata |
| `crates/codegg-tui/src/runtime/command_dispatch.rs` | `dispatch_tui_command(app, cmd)` maps `TuiCommand` variants to handlers |
| `crates/codegg-tui/src/async_cmd.rs` | `spawn_tui_task` / `spawn_registered_tui_task` |
| `crates/codegg-tui/src/route.rs` | `Route`/`RouteManager` primary views (Home, Session, Workspace, Editor) |
| `crates/codegg-tui/src/commands/agent_editor.rs` | Agent catalog, `:new` template, provenance; `AgentRow` carries `origin` and `scope` |
| `crates/codegg-tui/src/task_lifecycle.rs` | `TuiTaskRegistry` — spawned background tasks on `App` |

### Intent/effect direction

- `TuiMsg` is synchronous component/user intent. `App::process_msg` applies immediate UI state
  changes or enqueues an explicit runtime effect.
- `TuiCommand` is the runtime-channel boundary. Request variants start work through existing domain
  handlers; completion variants carry typed results back for synchronous `App` mutation.
- Do not add daemon completions to `TuiMsg`, or use `process_msg` as a completion router. Keep one
  top-level `runtime/command_dispatch.rs` entry point.
- Render modules may only read cached state and prepare widgets. They must not perform filesystem,
  network, daemon, process, or blocking work.

## Adding a New Command

1. Add the variant to `CommandRegistry::built_in_commands()` (`crates/codegg-tui/src/command.rs`).
   Keep its description and discovery domain searchable; the registry tests assert the built-in
   count.
2. Add a `TuiCommand` variant if the command needs backend work.
3. Handle the variant in `crates/codegg-tui/src/runtime/command_dispatch.rs`.

## Dispatch Rules

For LSP navigation, preserve the result's display label separately from its optional
`workspace_relative_path`. Missing identity means no navigation action. Pass a present candidate
through the existing `DocumentOpen` request; the daemon remains responsible for containment and
`file.read` authorization. Do not build a workspace path from a display basename or open an LSP URI.

- **`dispatch_tui_command` is `pub(crate) async fn`.** The match is overwhelmingly synchronous but
  holds five `.await` points of one shape — `match core_client.request(req).await` inside the
  durable-editor arms (`EditUndoLatest`, `EditReapplyLatest`, `EditUndo`, `EditReapply`,
  `EditCheckpointList`). Each awaits an in-process `CoreClient` round trip and returns a completion
  `TuiCommand`. Every other arm is non-async.
- **High-latency work uses spawn-and-complete instead.** `spawn_registered_tui_task(tx, registry,
  kind, name, fut)` registers with `TuiTaskRegistry`; on completion send a completion `TuiCommand`
  back through the channel; the handler MUST call `state.finish(request_id)` /
  `state.fail(request_id, err)` from `app/state/async_request.rs` and drop on `false` (stale
  superseded request). Every new apply handler needs a stale-completion test.

## Editor keymap configuration

- **One config file, one resolver.** `editor.toml` is parsed in
  `crates/codegg-config/src/editor.rs` (`KeymapFocus`, `ScopedKeyBinding`,
  `EditorConfigFile::{flatten_focus,flatten_legacy_modes}`) and compiled by
  `crates/codegg-tui/src/editor_keymap.rs::EditorKeymap` against
  `EditorKeyAction` (command names, Helix motions/verbs, global `ActionKey`
  names). Focuses are `global`, `editor`, `composer`, `panel`; each focus
  holds mode tables. Legacy `[keys.normal...]` is the editor Normal alias,
  and `codegg.jsonc` `keybinds` is the lowest overlay.
- **Dispatch order.** In Normal mode `commands/editor.rs::handle_normal_key`
  resolves the configured tree first (`EditorKeymap::editor_normal_lookup`);
  a sequence arms `EditorPrefix::Keymap(path)` and an unmatched key retries
  into the Helix tables. Run configured actions through `execute_key_action`
  (motion → `helix_motion`, edit → `apply_helix_edit`, insert → `enter_insert`,
  colon command → `EditorPendingEffect::RunCommand`, global →
  `App::run_keymap_global_action`). Never add a second write path.
- **Scoped maps stay layered.** `EditorKeymap::{apply_global,apply_composer}`
  overlay `ui_state.bindings`; `apply_panel` overlays `ui_state.panel_bindings`
  (focused side panel). Editor route global actions run through
  `App::run_keymap_global_action` before the buffer keymap in Normal mode.
- **Diagnostics and help.** `EditorKeymap::problems` surfaces as startup
  toasts in `App::with_config`; never panic on a bad entry. `HelpDialog::with_keymap`
  appends the active resolver's `Active bindings` rows (`EditorKeymap::help_rows`);
  the docked `HelpPanel` receives it through `PanelCtx::keymap`.
- Adding `EditorPrefix::Keymap` is a deliberate contract extension of
  `scripts/check_tui_editor_prefix_state.py` and the `leaves()` match in
  `crates/codegg-tui/src/editor.rs`; `swallows_unmatched` stays `Goto`, `View`,
  `Register`.
## VIM profile and global switch

- **One global profile flag.** `App.ui_state.vim_mode` is the source of truth;
  `config` key `vim_mode` seeds it, and
  `commands/editor.rs::dispatch_editor_key` syncs
  `EditorState.vim_mode` before routing, so a document opened after the switch
  follows the active profile. Never read a stale per-document flag.
- **Profile dispatch stays separate.** `commands/editor.rs::editor_buffer_key`
  sends the buffer to `commands/editor_vim.rs::vim_buffer_key` when
  `EditorState.vim_mode` is set and the mode is not Insert; when VIM is off,
  Helix dispatch is unchanged. In VIM Normal, `vim_normal_keymap_key` resolves a
  configured `editor.toml` editor binding (including a multi-key prefix) before
  VIM motions unless a visual selection, pending gesture, operator or count is
  armed; an unclaimed key falls through to `vim_buffer_key`. In
  `App::on_key_inner` a VIM editor in Normal or Visual owns ordinary keys
  ahead of center-tab chords. VIM gesture state is `EditorState.vim`
  (`VimState`, `VimPending`, `VimOperator`, `VimVisual`, `VimFind`) and is
  not a second prefix machine: leave `EditorPrefix` and its single
  `pending_prefix` field alone.
- **Every VIM edit uses the existing funnel.** Route mutations through
  `commands/editor.rs::{submit_edit,editable}` and the existing undo/register
  store (`document_session::RegisterName`, `write_register_text`); refuse
  mutating entries with the existing read-only notice. Clamp line motions with
  `editor_vim::last_reachable_line`, not `len_lines()`; leaving Insert calls
  `finish_insert` so the cursor settles on the last inserted character.
- **Switch once, refresh everything.** `editor_vim::switch_vim_profile` calls
  `apply_vim_profile_with`, which sets both flags, resets `VimState`, leaves
  Insert for Normal via `enter_editor_normal` + `finish_insert`, clears a
  Select presentation, rebuilds bindings and help through
  `refresh_profile_bindings` (`input::build_bindings` plus
  `EditorKeymap::{apply_global,apply_composer,apply_panel}` and
  `input::build_help_lines`), and sets the editor notice. Persist
  `vim_mode` through
  `codegg::config::config_write::{ConfigDelta,apply_delta}` with
  `ConfigLayerKind::Global`; a write failure keeps the live switch and
  surfaces a toast plus editor notice. Tests set
  `App.persist_vim_mode_to_config` false or call `apply_vim_profile_with`.
- **One command identity per surface.** `/vim` and `/helix` (alias `/hx`)
  live in `crates/codegg-core/src/command_catalog.rs` (catalog version 28),
  map to `FrontendAction::{EnableVimMode,DisableVimMode}`, and dispatch in the
  TUI through `BuiltinSlashAction::{Vim,Helix}`; the editor ex line parses
  `:vim` and `:helix`/`:hx` as `EditorCommandName::{VimMode,HelixMode}`.
  Adding a built-in updates `architecture/command.md` and its guarded count
  tests together.
- **Chrome and help name the profile.** The editor chrome takes
  `EditorWidget.profile` (a `ClusterWeight::Profile` group); help adds
  `Editor profile: VIM|Helix` in `input::build_help_lines` and
  `components/dialogs/help.rs::searchable_help_rows`. Update
  `architecture/tui.md`, `docs/tui.md` and
  `commands/editor_tests.rs` VIM tests with any grammar change.
- **Tandem parity shares helpers and records limits.** `commands/editor_vim.rs::{increment_number_at_cursor,transform_case,apply_char_operator,apply_line_operator,step_operator_pending,step_visual,step_normal,step_key}` own the shared number increment/decrement (Helix `Ctrl+a`/`Ctrl+x`, VIM Normal), case operators `g~`/`gu`/`gU` with doubled/visual forms, `>`/`<` indent/outdent via `editor::detect_indent_unit` (four-space fallback, empty-range cursor-line fallback), sentence motions `(`/`)`, `ge`/`gE`/`g_`/`g0`/`g$`/`gj`/`gk`/`gJ`, view alignment `zz`/`zt`/`zb` via `editor::view_align_line`, and visual `D/X/C/S/Y/r/</>`. Helix Normal adds `Home`/`End`/`Ctrl+b`/`Ctrl+f`; Insert adds `Home`/`End`/`PageUp`/`PageDown`. Deliberate divergences (no Vimscript/macros/marks/full ex/full registers/VIM replace mode; Helix-only multi-selection/tree-sitter; unbound `Ctrl+o`/`Ctrl+i`, `g|`, `Z`, `zm`, `gw`) are recorded in `docs/tui.md` and the K003 parity receipt; never bind one without updating the audit contract.

## Dialogs

### Editor LSP presentation

F2–F7 consume existing daemon reads: F2 diagnostics, F3 hover, F4 definition, F5 references, F6
document symbols, F7 workspace-symbol search for the current word. Bind every completion to
`EditorLspScope` and discard results after session/project/workspace/path/generation changes.
Preserve complete diagnostics on `NotReady` or error and visibly mark the retained set stale. Do not
add polling: the diagnostics publisher has no production driver.

The LSP panel renders untrusted payloads as bounded text. Definition and symbol navigation requires
the DTO's validated `workspace_relative_path` and must go through `open_editor`/`DocumentOpen`.
Semantic spans are ephemeral, revision-bound, UTF-16 validated, and rejected as a whole on malformed
or overlapping ranges. Do not cache snapshot text in the LSP state.

### Dialog invariants

- `Dialog::Info` does NOT exist even though `components/dialogs/info.rs` does. Use
  `App::show_short_or_info(info_type, lines)`: toasts when <= 3 lines, otherwise opens a scrollable
  `InfoDialog`.
- `Dialog::Plugin` is generic: one variant handles every plugin dialog.
- `DialogType` lives in `components/component.rs`, not `types.rs`.
- Focus management goes through `FocusManager` (`components/component/focus.rs`). Only the top
  mounted modal receives key input; unhandled keys are dropped, never bubbled to lower modals or the
  prompt. A modal whose own fields move on `Tab` overrides `Component::handles_tab()` and handles
  `Tab` in `Component::handle_key`; otherwise `FocusManager` intercepts `Tab` for focus-ring
  rotation (ADR-0042). `Snippets` and the `/ssh` add form own `Tab` this way.
- `FocusManager` owns mounted live modal components. Use its narrow typed `with_dialog`,
  `with_dialog_mut`, or `with_component` helpers for updates; do not clone a component into
  `DialogState` and replace the mounted copy. `ui_state.dialog` is a derived compatibility
  discriminator, while `active_dialog_type()` controls modal lifecycle.
- When changing a modal box, declare its Escape contract through
  `Component::dialog_esc_disposition`; do not add a parallel host key table. Test Normal-mode
  close, Insert-mode escape with retained input, the next Normal-mode close, and the rendered
  mode badge from the state that handles the filter. For authorization boxes, assert the exact
  existing outcome. Keep printable `q` as input data whenever an input state owns it; aliases must
  not be the only exit.

### Git panel and commit-message editor

- **Daemon owns every Git fact and mutation.** `commands/git_panel.rs` sends
  `CoreRequest::GitRead`/`GitStage`/`GitCommit`/`GitPush`/`GitCommitMessageGenerate`;
  never run `git` or read `.git` from the TUI. `GitPanelState` (`app/state/git_panel.rs`)
  retains no buffer text; `compute_display` is a bounded per-frame projection. Drop stale
  completions by generation; the Changes debounce arms only when the staged set changes after
  the first load.
- **One commit document and one tab.** The message lives under
  `DocumentScope::CommitMessage` at `COMMIT_MESSAGE_VIRTUAL_PATH`; closing its `FileTab`
  parks the `EditorState` (attachment and undo history) in
  `GitPanelState::retained_commit_editor` without closing the daemon document, and
  `e`/`i`/`n` reuse it. `apply_editor_opened` routes commit-scope completions
  (including a stale one found by generation) to `git_panel::after_commit_document_opened`.
  `:w` is a no-op notice; `:q`/`:wq` close into retained state.
- **Completion is workspace-only.** `commands/editor.rs::current_completion_scope`
  rejects every scope except `DocumentScope::Workspace`, so Insert edits in the
  virtual `COMMIT_EDITMSG` document never arm the completion debounce or send
  an LSP request.
- **Candidates wait for Tab.** `activate_generated_preview`/`blank_commit_message` replace
  the whole message as one undoable `TextTransaction`; a commit sends the current buffer
  snapshot (or queued activation) and checked paths. `ModelTarget::CommitMessage` stores the
  pick only in panel state; the footer shows actual model/reasoning labels.
- **Working-tree diffs split, history diffs browse.** `commands/diff_viewer.rs::open_diff`
  sends `CoreRequest::GitDiff` (`path`/`commit`/`staged`) and opens a working-tree file in
  `Route::Editor` with `app/state/diff_view.rs::EditableSplit` holding only the read-only
  baseline and changed ranges; the right pane is the standard document editor and saves
  through `save_editor`. Aggregate and commit diffs are read-only `DiffBrowserDialog`s in
  the hosted `Diff` panel. Fence stale completions by request id and editor generation;
  Normal Esc closes the split back to the Git panel, Insert Esc stays in the buffer.
- **`/git` and `/panels` enter the same Git panel.** `BuiltinSlashAction::Git`
  routes through `FrontendAction::OpenGitPanel` to
  `commands/git_panel.rs::dispatch_git`: bare/`changes`/`history` open and pick
  the view, `diff` calls `diff_viewer::open_diff`, `stage`/`unstage` require a
  path, and `commit`/`push` request `GitPanelOverlay` overlays consumed by
  `GitDialog::adopt`. `/panels` lists `SidePanelId::Git`; selecting it docks
  `Dialog::Git` with `PanelFill::Filled`.

### Debug panel and `/debug` (DBG002, ADR-0108)

- **Daemon owns every debug fact and transition.** `commands/debug_panel.rs` sends
  `CoreRequest::DebugRead`/`DebugControl` from `DebugPanelState`; the TUI never
  spawns an adapter or synthesizes debuggee state. Fence by scope and generation;
  a failed request keeps the last snapshot and sets a bounded notice. A terminated
  session returns the panel to the launcher with the reason.
- **Hosted `SidePanelId::Debug` and `/debug` share one surface.** `DebugDialog`
  (`components/dialogs/debug.rs`) adopts cached state through
  `App::refresh_debug_surfaces`. `/debug` (all 18 catalog forms) dispatches
  through `FrontendAction::OpenDebugPanel` (declared `NonMutating`) to
  `commands/debug_panel.rs::dispatch_debug`; `/panels` lists and docks the same
  panel through `dialog_map!` and `commands/panels.rs::open_panel_box`.
- **F9 toggles breakpoints only in Normal mode.**
  `EditorPendingEffect::ToggleBreakpoint` runs
  `commands/debug_panel.rs::toggle_editor_breakpoint`: load `BreakpointsGet` first
  when the daemon cache is stale, then send `SetBreakpoints`; non-project
  documents are refused with an editor notice. Insert-mode F9 keeps semantic-token
  refresh. `render_editor_view` passes cached `breakpoint_lines` and the stopped
  execution line into `EditorWidget`; the gutter reads only adopted daemon state.

## Other Invariants

**Project scope.**

- **Startup registers the launch directory; the resolver never does** (`ensure_bound_project_context`;
  `ProjectContextResolver` is catalog-only).
- **A missing project tab is never a refusal.** `resolve_composer_target` materializes the tab
  **before** `UiRouteToken`; only missing data or `TabCapacity` refuses, and capacity never closes a
  tab. Never reuse another workspace's session.
- **Task surfaces keep captured authority:** `ProjectGet` materializes the captured tab; stale
  completions drop; `capture_route` is typed `ComposerRefusal`. Prompts capture after materialization.
- **Sessionless refusals:** `architecture/tui.md`; every site is recorded in
  `docs/refusal-disposition.toml` and written only by
  `scripts/check_no_session_named_refusals.py --write --decisions FILE`.
- **`/test history` and `/rerun` carry the history workspace; never send `RunRerun` with
  `session_id: None`.** Reuse only a same-workspace session or create an Action locator, holding
  `run_rerun_in_flight` across both. See `architecture/authorization.md`.
- **Shell promotion binds via `DeferredAction::PromoteShellOutput`; `/share`/`/unshare`/`/export`
  open the session chooser without one; the Goal panel settles `PlaceholderState::Empty` on an
  empty read.**

**Command catalog and the side column.**

- **`CommandRegistry` is the only command catalog.** Domain, source, scope and keywords are
  presentation metadata that authorize nothing. `ActionKey::all()` is the configurable set;
  `InputAction::Char` is the exception.
- **`SidePanelHost` owns the side column:** active `SidePanelId`, focus and `PanelPlacement`
  (`Right` default), persisted as `ui.panel_placement` and changed with `p`. Placement strip is
  display-only.
- **A hosted panel is data, not branches.** Variant plus `SidePanelId::ALL` entry plus
  `label`/`title`/`hint`/`config_key` arms; the host builds `HostPanel` from `ALL` filtered on
  `is_bespoke()`.
- **Docking is a move.** `App::close_dialog` returns the unmounted component and
  `SidePanelHost::adopt` installs it, keeping filter, cursor and scroll.
- **A panel with nothing to show describes its state** — never an empty bordered box, never an
  instruction to run a command, because it is already in place. `SidePanelHost::focus` refuses an
  empty panel.
- **`render_hosted` is a deliberate bridge:** `SidePanel::render` takes `&mut Buffer`,
  `Component::render` needs `&mut Frame`, and `Frame` has no public constructor.
- **A focused panel owns navigation only in Normal mode,** and the host claims `Shift+Q` as exit.
  `PanelKey::PassThrough` exists only for a panel with no draft; chat emits
  `TuiMsg::ChatComposerSeed`.
- **Panels get named borrows via `PanelCtx`, never `&App`,** and express every mutation as a
  `TuiMsg` into an existing command. Do not grow per-panel footers.
- **`SidePanel::composer_hints` is the one panel-hint seam:** hosted panels advertise unfocused,
  leading with `PanelPlacement::toward`; a bespoke panel answers `None`; an empty panel is silent.
  `App::panel_hint_entries` turns its items into the panel's contextual space-menu entries.
- **No hint row is reserved and the input box never moves.** `session_layout` fixes the prompt
  chunk to a bottom-anchored height and carves the todo strip and other strips off its top; the
  space menu is an overlay painted last (`components::space_menu::render_space_menu`) and
  `App::reconcile_space_menu` is its single visibility authority.
- **A widget with chrome of its own overrides `Component::render_in_panel`, not `render`,** with
  both paths calling one routine parameterised by "draw chrome" (`FilesDialog`, `InfoDialog`).
- **A hint names only keys a docked box receives.** The host answers `Esc`, `q`, the arrows and
  bare/shifted `H`/`J`/`K`/`L` first, so spell scrolling `j/k`.
- **The files panel never mutates the local filesystem.** `n`/`d`/`r`/`Shift+D`/`Shift+P`/`Delete`/`Shift+Delete`
  submit `WorkspaceFileMutation` (rename, move, copy, duplicate, trash, permanent delete,
  append-ignore targets), `u`/`Shift+U` send `WorkspaceFileUndo`/`WorkspaceFileRedo`, and
  `Ctrl+r` refreshes; a missing core client warns instead of falling back. Clipboard copy
  (`Shift+C`) is presentation only. See `architecture/tui.md`, ADR-0101 and
  `scripts/check_tui_files_no_local_fs.py`.
- **Delete confirmations travel in `DialogState::pending_workspace_file_delete`.**
  `push_dialog` clears the pending payload before closing the space menu; a cancel answer
  clears it, and `ConfirmResult(Some(true))` revalidates the live project/workspace/root and
  selection before emitting the typed request. Duplicate, copy-name and paste set or read
  `FileTreeState::paste_source`, which clears on root change or project reset and reconciles
  completed rename/delete (including undo/redo) from the daemon's relative operation paths; the
  daemon remains authoritative for paste-source validity.
- **The files panel's space submenus live in `space_menu_dispatch.rs`.** `p` copies the full
  or relative selected path; `g` appends `.gitignore`/`.git/info/exclude`. Only a menu open on
  `FilesTree` or `SidePanel(Files)` owns the keys; disabled entries close and consume, and
  `Esc` closes the whole menu.
- **Key precedence in `App::on_key`:** hotkey recall → modals → timeline → command mode →
  completions → change review → side panel (Normal only) → Workspace → Editor → composer.
- **`Shift+S` is the only chord of the panel manager; `/panels` is the other route.** `Ctrl+Alt+W`
  is retired, and a chord alone is unreachable in Insert where `Shift+S` is the letter `S`.
- **The manager's fixed rows are budgeted:** `[Length(3) title, Length(3) filter, Min(1) list,
  Length(3) footer]` in ~44 columns.
- **The manager opens in Normal and must not change the frame.** It must not force a collapsed edge
  visible, and opening in Insert would make `j`/`k` filter text. Its directional is
  `TuiMsg::MovePanelTo`.
- **One panel list implementation.** `PanelManagerDialog` alone reads `PanelListState`
  (`components/dialogs/panel_list.rs`) for its cursor, scroll, filter and badge; the retired
  `PanelPickerDialog` must not return. The cursor indexes `SidePanelId::ALL`, never the filtered
  view. A selected panel row must do something.
- **A focused panel and the composer mode are one fact.** `focus_panel` parks the mode in
  `App::composer_mode_before_panel_focus` and forces Normal; `blur_panel` restores it.
- **Every dockable box answers the gesture from one place.** `App::handle_dialog_key` intercepts
  `Shift+←/→/↑/↓` before the mounted modal, gated on `Component::docks_as_viewer()`. Never add a
  bespoke `direction_of` check.
- **The directionals are one gesture family and their meaning is geometry.** `move_directionally`
  asks in order: a box is open → dock it to the named edge; the buffer holds the keyboard and the
  edge shows a panel → go there;
- **Edges are slots and a panel moves between them.** One `PanelSlot {panel, visible, history}` per
  `PanelPlacement`, state keyed by `SidePanelId`, so `host.dock` moves a panel and never loads one
  twice.
- **A gesture naming an empty edge moves the panel there; it does not refuse.**
  `ui_state.sidebar_visible` is a derived mirror — never branch on it. Uppercase only, bound with
  and without `SHIFT`.
- **Temporary toggles and focus view never reach the persisted layout.** `SidePanelHost`
  overlays `left_override`/`right_override` and `focus_view` (`FocusViewSnapshot`) on the per-edge
  `PanelSlot`s; `layout_map`/`persisted_panel_at` report only the base slots. The
  `ActionKey::{ToggleLeftRepos,ToggleRightSession,ToggleFocusView}` actions (`[`/`]`/`\`) are
  reached only through `App::main_composer_normal_context` (main composer, Normal), so Insert
  text, focused panels, modals, the editor and the Workspace route keep those keys; the picker is
  on `F`/`Shift+F`, never bare `\`. `SidePanelHost::settle_temporary_layout` runs before ordinary
  layout mutations, and `commands::panels::toggle_left_repos` restores the prior left state with
  a notice when Repos cannot materialize.
- **`App::input_target()` is derived on every read, never latched,** so leaving a panel re-arms
  `Build`; unbound `Chat` drops text with a warning rather than routing it to the agent.
- **Every surface the composer can target needs a name.** The badge reads `[NOR|INS] [agent] [LLM]`;
  mode is `App::composer_input_mode`, never raw `ui_state.input_mode`; destination is
  `App::composer_destination_title`.
- **`L` docks a box through one mapping table.** `DialogType::dock_target` reads
  `crates/codegg-tui/src/dialog_map.rs`; `App::dock_target` delegates to it. With no box open,
  the same key is a pane move.
- **A box and its panel may open in different modes and the caller decides.**
  `HelpDialog::new_with_mode`: `/help` passes Insert, the docked panel passes Normal.
- **A panel refuses focus only when it has nothing at all to show.** Chat unbound leaves the
  keyboard in the composer. Terminal is the exception: `i` takes a live terminal or starts a shell;
- **A command that means "open X" produces X.** `/terminal` with no live view starts
  `default_shell_argv()`, the answer `shell::ShellRuntime` gives `!cmd`.
- **A diagnostic dump is not a header.** `header_lines` leads with one line; the full dump is `D`
  away via `full_header_lines`. Anything changing what the visible rows mean stays on screen in both
  forms.
- **Side panels are mouse surfaces.** Record each occupied column's rect on render
  (`App::panel_areas`) and resolve `ClickTarget::Panel { placement }` from it, so the list never
  names an unpainted column.
- **A panel fronting a process opts into Insert-mode keys.** `SidePanel::claims_insert_keys` is what
  makes `panel_active` consult it in Insert; the default sends a PTY panel's typing to a composer
  nobody is watching.
- **Focus must never desync between the panel host and the PTY view.** `SidePanelHost::blur` and
  `TerminalFocus` are separate flags and `panel_active` requires `is_focused()`.
- **Panel resize is a modal frame gesture and `Ctrl+N` is the only chord.** `h/j/k/l` drag the
  focused surface's borders outward only, and only shared borders move.

**The `/files` navigator.**

- **`/files` is a navigator, not a second document surface.** The box holds a copy of
  `FileTreeState` (a widget cannot reach `App` from render), seeded on open and re-synced from the
  generation-guarded completion.
- **`Enter` and `l` are one motion.** `Enter` enters a directory; `l` peeks — the directory opens in
  place so parent and siblings stay visible but does not become the root;
- **A scope change is a daemon round-trip scoped by `WorkspaceDirectoryListRequestDto::prefix`,**
  never a local filter of loaded rows. `root_history`'s last entry is the current root — one axis —
  re-seeded before the first.
- **The panel filter is panel-local and survives leaving it.** `i` opens it and `Esc` leaves filter
  mode keeping the filter. The mode is `FileTreeState::panel_mode`, not `InputMode`, so the composer
  badge does not move;
- **Depth is display arithmetic owned by one function.** `display_depth` renders indent relative to
  the scope, clamped at `MAX_INDENT_DEPTH`; `indent_for` pairs it with last-ness;
  `file_icons::tree_indent` renders both.
- **`Ctrl+d`/`Ctrl+u` page a listing that does not fit.** They carry `Char('d')`/`Char('u')`, so the
  tree checks modifiers before character arms.
- **One icon table: `crates/codegg-tui/src/file_icons.rs`.** The folder glyph doubles as expansion
  state; a selected row is repainted so the type colour survives the cursor.

**The `/repos` panel (RP001, ADR-0103).**

- **The daemon owns the projection and every mutation.** `ReposState` caches
  `ReposPanelSnapshotDto` and fences each request; directory listing/creation
  use `ReposDirectoryList`/`ReposDirectoryCreate` (`src/core/daemon_repos.rs`),
  never local filesystem calls. Pin order, archive causes, project remove and
  restore live in storage (`session_pin` and `session.archive_cause`); the TUI
  only renders and requests.
- **Remote projects live only under active host groups.** `repos_panel_snapshot`
  puts local projects in `repositories` and `ssh` projects in the matching active
  `remote_hosts[].repos` (`RepoKindDto::Remote`, `remote_host_id`); a
  tombstoned host hides its repos, sessions and pins while storage keeps them,
  so re-adding the host restores the same group without re-registration.
  `ReposState::all_repositories` covers both lists for defaults and selection;
  `RemoteHostStatusChanged`/`RemoteHostRemoved` refresh an open panel.
- **Remote picking is host-fenced end to end.** `ReposMode::RemoteHosts` lists
  active hosts with shared traffic-light glyphs, counts and `Add new host…`.
  Enter/`l` opens `DirectoryPicker` with `host_id`; `ReposDirectoryRequest`,
  `ReposDirectoryCreate` and `ReposDirectorySelect` all carry `host_id`, and
  `ReposState::directory_host_id` clears the listing on a target switch while
  `apply_directory` rejects a mismatched-host listing. The add-new hand-off sets
  `ReposState::pending_remote_add` and opens `/ssh` in Add mode;
  `commands/ssh.rs::apply_add_finished` closes the box and continues into
  `open_remote_directory_picker` plus a fresh listing request for the new host,
  while `App::close_dialog` clears the pending flag and a failed add keeps it
  for retry. Confirmation sets `PendingReposAction::AddRemoteRepository` and
  `commands/repos.rs::register_remote_repository` sends
  `CoreRequest::WorkspaceRegisterRemote` on the `Register` slot; remote
  Delete/Backspace uses the same `ReposProjectRemove` archive/restore path.
- **Remote new-session boxes always start at the remote root (R006 gap).**
  `ReposDialog::new_session_repos` merges local and host repos (`· host` suffix
  and host-label filtering); `default_worktree_kind_for` and the repository-step
  `a` shortcut force `local` even when `[repos].new_session_worktree=new`; the
  worktree/branch columns show `Remote root`,
  `Managed worktrees unavailable (R006)` and `unavailable (R006)`, the status
  area renders `options.limitation`, and the daemon refuses `new`/`existing`
  with `remote_worktree_r006_dependency`.
- **Removal archives with cause `project_removal`; re-add restores only that
  cause.** `remove_project_for_panel` never deletes files, workspaces or
  worktrees; `restore_project_for_panel` unarchives `project_removal` sessions
  only, keeping user-archived sessions archived and pins untouched.
- **Archived/deleted pinned sessions stay hidden but keep their pin row** so
  relative pin order survives restore; a restart drops `ReposActivityRegistry`
  (memory-only) so every prior outcome returns to gray/open until new events.
- **Bubble and host-status colours are fixed traffic-light policy, not theme roles.**
  `crates/codegg-tui/src/theme.rs::traffic_light` maps good green `#50c878`,
  partial blue `#78b4ff`, error red `#ff5050`, inactive gray `#64646e` (darker
  light variants); `activity_bubble_color`, `host_status_display` and the `/ssh`
  status glyphs use it, and the spinner runs on the single `components::spinner` cadence.
- **Closing a `ConfirmDialog` clears pending confirm payloads** in
  `TuiMsg::CloseDialog` before `close_dialog`, so a cancelled remove/archive/
  delete action cannot fire from a later confirm. `ConfirmDialog` wraps long
  messages and computes height with `Paragraph::line_count`.
- **Inline text entry keeps its letters.** `ReposDialog::docks_as_viewer` is
  false while rename, filter, branch-target or mkdir entry is active; those
  keys must never dock the box. The shared `Shift+H/J/K/L` docking path maps
  through `DialogType::Repos` → `SidePanelId::Repos` when not typing.
- **Pinned-row `n` resolves a default repository, not the pinned session's
  repository.** Resolution order is selected row/current project, last-worked,
  `[repos].default_repository`, first alphabetical
  (`app/state/repos.rs::resolve_default_project_id`); quick-switch slot keys
  are main-composer Normal only and match `REPOS_PIN_LABELS` + the active
  snapshot's visible pins.
- **Switching from a live session to another clears the transcript**
  (`App::set_session_with_workspace_root`); creating from a draft (`None`)
  keeps optimistic local rows.

**The `/ssh` hosts box (RP003, ADR-0104, ADR-0105).**

- **The daemon owns host state and credentials; the TUI only renders and requests.**
  `crates/codegg-tui/src/app/state/ssh.rs::SshState` caches `RemoteHostSummaryDto`
  and fences list/mutation replies (`SshMutationSlot`); `commands/ssh.rs` sends
  `CoreRequest::RemoteHost*` through `spawn_registered_tui_task`. No SSH spawn,
  key read or password persistence exists in the TUI.
- **Status glyphs use the shared fixed traffic-light policy, not theme roles.**
  `theme.rs::traffic_light` maps connected green `●`, error red `✕`, disconnected
  gray `○` (light-background variants darker); the same helpers colour repos
  activity bubbles and remote-host groups.
- **The add form owns `Tab` only in Add mode.** `SshDialog::handles_tab` returns
  `self.mode == SshMode::Add`; the password lives only in `SshAddForm`, renders as
  a fixed eight-bullet mask, and clears on submit, cancel, close and error.
- **Unknown host keys are never trusted in the dialog.** Expanded detail shows the
  daemon's `unauthenticated_fingerprints` plus a `codegg remote trust` CLI hint
  (`trust_command`); there is no trust button or auto-accept path.
- **Delete is immediate and tombstone-only.** `d` sends `RemoteHostDelete` without
  a confirm; R003 stops/removes the credential/tombstones and archives no repo or
  session.
- **The repos add-host hand-off is explicit and cancellable.**
  `commands/ssh.rs::apply_add_finished` consumes
  `ReposState::pending_remote_add`: success closes the SSH box and opens the
  remote directory picker for the new host, a failed add keeps the flag for
  retry, and closing the box clears it through `App::close_dialog`.

**Workspace change highlights (M004, ADR-0102).**

- **The TUI never computes git facts for highlighting.** `commands/workspace_changes.rs` sends `CoreRequest::GitRead` with `GitReadOperationDto::WorkspaceChanges` and the bound `workspace_id`; no core client/transport keeps the previous projection or none quietly and never calls `egggit`/`git`.
- **`WorkspaceChangesState` is the one cache.** Keyed on `(project_id, workspace_id)`, same-key in-flight requests coalesce, key change/`reset()` clears and bumps the generation, stale or foreign answers drop, a success replaces `files` and strict ancestor `directories` wholesale (empty clears), a failure keeps the previous projection with a quiet `last_error`. Both tab switches, shutdown, reset_state and bootstrap identity bind reset it; `revision` keys `FilesDialog::adopt_changes`.
- **Refresh triggers share one path:** opening the files box, `TuiMsg::FilesRefresh`/`Ctrl+r`, showing the tree, workspace file mutation completion, tree focus and leaving to the editor, docked Files panel focus, panel blur to the editor view, editor open and Save completion. The existing idle-loop tick refreshes at most once per `WORKSPACE_CHANGES_REFRESH_INTERVAL` (1000 ms) only while a bound workspace has a projection-bearing surface open (`tick_interval`: visible tree pane, editor path, `Dialog::Files`, visible hosted `SidePanelId::Files`); `service_refresh` never overlaps an in-flight read.
- **Highlighting is foreground-only.** `Theme.changed` (semantic `diff.modified`; legacy warning amber) paints changed file/ancestor-directory names in `FileTreeView::with_changes` and `FilesDialog::adopt_changes` (modal and docked), with selection background/BOLD preserved; `EditorWidget.changed_lines` colours only the numeric gutter cell of covered lines, leaving marker, current-line background, document text and clean/empty rows byte-identical. Unsaved buffer edits are not diffed locally; the gutter refreshes after save and clears after commit/revert on the next refresh.

**The editor.**

- **`:` is one modal registry, opened from Normal only, owning every key while open** including the
  `Ctrl+S` chords. `EditorCommandName::ALL` is the single list the parser, palette and help read,
  and the palette matches the command name only, never the argument, so `:open <TAB>` completes
  while the path is still being typed.
- **The editor route has one mode axis: `ui_state.input_mode`.** `EditorFocus` was deleted for
  violating it: it sat beside `EditorMode`, the two could disagree, and the bare-text gate swallowed
  every printable.
- **`EditorMode::Select` is a verb mode, never a keyboard axis.** Entered and left by `v` and `Esc`;
  a movement grows the held selection only while it is held. It never coexists with
  `InputMode::Insert`;
- **The editor has one bottom row (`CHROME_ROWS` = 1) and it says the file's path.** Path left,
  cluster right, and the `:`/`/` modal line takes the same slot.
- **The cluster is ordered by persistence and fitted by rank.** Persistent signals, transient
  disclosure, notice, then the armed prefix last. Path keeps up to a third; Fitted by
  `ClusterWeight` in `components/editor.rs`.
- **An armed prefix indicator is a styled span, not a letter.** The scope badge and writable marker
  carry the same letters as `t`, `f`, `m`, `[`; read the indicator from the frame's styles, never
  the row text.
- **A file opens in `Normal`.** `open_document` and `:new` both call `enter_editor_normal`; opening
  in Insert made the first keystroke of a mistaken open an edit and made `j`/`k` insert newlines.
- **Insert mode has its own chords and its table is a tuple match.** `handle_insert_key` dispatches
  on `(key.modifiers, key.code)`, because every Helix insert chord is modified, and the catch-all
  character arm is last.
- **A typing burst is one undo step.** `insert_session` accumulates one `INS` burst and commits one
  `EditorUndoEntry` when insert mode ends. The session keeps bounded `TextTransaction`s, never a
  copy of the text;
- **The first edit of a run clears the same bar as every later one.** `absorb_insert_edit` asks
  `typing_run_continues`: the cursor must end where the inserted text ends.
- **`o`/`O` open a line through the shared edit funnel.** `editor_open_line` shares
  `editor_editing_command`'s read-only gate, snapshot and `resolve_edit`. A verb that writes claims
  its key and reports the refusal;
- **The history is one list with a cursor.** `history`, `history_bytes`, `history_cursor`; the
  cursor counts applied entries, so undo and redo are one movement, and it moves only after the
  apply is accepted.
- **A modifier is an exact bitmask and a capital has two spellings.** A predicate admits exactly the
  bitmasks it lists; Multi-modifier arms bind `KeyModifiers`.
- **The `m` grammar is two levels and the sub-state rides in the variant.** `EditorPrefix::Match` /
  `MatchArg(arg)` keeps the presentation to one pending-prefix field, so
  `check_tui_editor_prefix_state.py` stays green.
- **A bracket match that cannot land says which of two things went wrong.** No delimiter means move
  the cursor; a delimiter with no mate means the code is unbalanced. `match_note` carries it;
  `lift_motion_notes` lifts it into the notice.
- **A surround edits, then holds a selection.** `submit_edit` clears selections on success, so
  `HelixVerbOutcome::EditAndSelect` carries the members the command layer applies after submission.
- **A text object follows the motion:** `m i w` uses `is_word_byte`, `m i W` uses
  `is_long_word_byte`, so each agrees with the `w`/`W` that got the reader there.
- **The editor space menu is a table and a leaf names a request, not an action.** `SPACE_LEAVES`
  holds one row per gesture, each `PrefixAction::Effect(EditorPendingEffect)`; the box is the
  shared `components::space_menu` overlay, and bare `space` toggles it closed on the editor route.
- **`space f` is a request for a root, not a walk.** The listing is daemon-owned (ADR-0022, C005),
  resolved from the active tab's canonical binding; the TUI never walks its own filesystem.
- **A space key that cannot run says why.** `EditorPendingEffect::Unavailable` renders as a status
  row, not a toast, because a toast disappears. No Helix space glyph is dead.
- **A preview is a read, and a complete one can become an edit.** `space r` collects the name on the
  `:` line; a complete preview opens the change review, where `[a]pply` uses the daemon's checked
  path and `Esc` rejects.
- **A Normal chord that needs the App layer reports what it wants:** `=` returns
  `BufferKey::LspRead(LspReadOperation)` — the buffer decides what was asked, the App layer which
  holds the core client does how.
- **A leaf table is policed by its own guard.** `check_tui_editor_leaf_authority.py` rejects a
  duplicated glyph, a non-printable-ASCII glyph, one glyph claimed by two tables of a prefix, a leaf
  behind a guard-block.
- **A panel never claims a key that means text.** In `INS` a printable is text: the completion popup
  and the LSP diagnostics panel are mode-aware, and in `INS` `Enter` is a newline, arrows move the
  cursor, and `Tab`/`Shift+Tab` move the candidate selection.
- **`/` searches the document, not the command catalog.** An unclaimed `/` became `:/` and resolved
  to no command. `handle_normal_key` claims it and owns every key while open, with the same modal
  contract as `:`.
- **The cursor is painted last in `line_spans`:** four layers — syntax, search, selection, cursor —
  each overriding only its own fields. Nothing may bury the position.
- **Every background layer pins `fg(theme.foreground)` with it.** Patching only the background is
  the same dark-on-dark bug one layer down: a background colour used as a foreground. The current
  line is `bg(theme.alternate_bg)`.
- **The document area restates its theme background,** because `render_text` renders `Clear` over
  the text area: both `Paragraph`s carry `bg(theme.background).fg(theme.foreground)`.
- **The Normal cursor is reverse video, not an accent block.** `fg(background)` on `bg(foreground)`
  guarantees contrast on every theme without the renderer knowing which is light;
- **Syntax highlighting has a server-free floor.** `editor_highlight::EditorHighlight` is a bounded
  `syntect` scan keyed by path/code-theme/revision, holding byte ranges and colours only, so the
  text-authority guard is unaffected.
- **`Ctrl+d` continues to the last line** when half a page would land past the end; a motion that
  quietly refuses there reads as a dropped keypress.
- **`Esc` on the editor route is a mode step, never an exit.** Insert → Normal; Normal → a toast
  naming `:q`. It is answered above every other editor key, and closes an open `/` line first, then
  an open `:`.
- **The buffer speaks Helix, matching `/terminal`.** `hjkl`/arrows, paging, `e`/`b`, `v`, `x`, `d`,
  `space y`, `0`/`$`/`gg`/`G`/`u`/`Ctrl+r`, `i/a/I/A/o/O`. vi's `dd`/`dw` are gone; `D` stays.
- **Selection reuses `tui::helix_selection`; `editor.rs` owns only geometry.**
  `SelectionState<EditorPoint>` with `EditorPoint { byte, line }`, and `restore` drives the shared
  machine.
- **Syntax highlighting is ambient, debounced and never steals a key.** `clear_semantic` runs on
  every local edit and the re-request defers to `arm_semantic_refresh` +
  `service_editor_semantic_refresh` from the render pump.
- **The editor replaces the main buffer, so the composer arms with `:`.**
  `composer_refuses_bare_text()` is true only on `Route::Editor` in Normal, gated on the single
  `InputAction::Char` arm.
- **The directionals survive the editor buffer,** routed through `panels::handle_normal_only_action`
  — the same entry `App::on_key` uses. Two dispatchers for one gesture family is how a box and its
  panel drift.

**Agents and documents.**

- **Agent actions differ by provenance.** A project and a global agent can be edited, deactivated
  and deleted; a built-in can be overridden or restored but **not** deleted, because it is compiled
  into `generated.rs`.
- **Global agent editing is a second authority, not a relaxed workspace.** Never widen workspace
  containment to reach `~/.config/codegg/agents/`.
- **A document's scope is part of its identity and is always on screen.** `DocumentScope` is in the
  `DocumentKey`, so a global and a workspace `build.toml` are two documents, and it travels on the
  wire rather than being inferred, because it is the discriminator a later admin authorization
  check needs when one daemon serves many agents.
- **`t` on a default that already has an override opens it.** Re-seeding the disable template would
  be refused as an overwrite, which reads as a broken button.
- **`DocumentCreate`/`DocumentDelete` are additive and contained.** Both borrow every check
  `checked_workspace_text_write` applies, plus: never overwrite, bounded parent creation,
  `create_new(true)` so a race cannot destroy a file, and refuse to unlink a live attachment.

**Transcript and chat.**

- **Viewport click and drag share one press.** `Down` arms a selection, `Drag` extends, `Up`
  decides: release on the anchor cell is a click to `on_click`, which expands the part owning the
  row;
- **Disclosures are collapsed by default and a collapsed tool call is one row.** No preview row and
  no `(+N more lines)` hint while collapsed; the one remaining hint belongs to `MsgPart::ShellCell`.
- **A clicked row resolves to the part that owns it, not to the message.** `components/messages/layout.rs`
  records `RowPart::{ToolCall, Reasoning}` and `PartSpan`, and `MessageLayoutCache::part_offsets`
  holds the row ranges.
- **The expand-all gesture is `Ctrl+Alt+O`; `Ctrl+Shift+O` cannot be decoded.**
  `InputAction::ExpandAllDisclosures` is also an `ActionKey` and binds in both maps; `Ctrl+O` keeps
  the dashboard.
- **The viewport rect has exactly one owner.** `render()` picks one of the route view, the change
  review, or the open subagent tab: review outranks tab, tab outranks transcript.
- **One row producer for the main buffer.** `MessagesWidget::build_message_rows` is the only thing
  turning a message into rows, and `components/messages/layout.rs` derives every scroll offset from what it
  emits;
- **`/chat` and the chat panel are one implementation, not two.** `chat_browser.rs` owns cursor,
  keymap, rendering, anchor and hints; each surface owns only its composer. They were peers with a
  copied keymap and drifted.
- **The chat panel holds no composer buffer** — one composer, two destinations — and renders `No
  project bound` rather than an armed-looking row.
- **Chat surfaces open on the newest message, follow the tail, and centre the selection.**
  `follow_tail` starts true, `k` unpins, `j` past the newest and `G` re-pin, and `sync` runs on
  every render and snapshot.
- **`` is not the same trigger in both destinations.** It opens completion for the agent session;
- **Selection uses `bg`, not `fg`, and its text is `theme.selection_text`.** `theme.selection` is a
  background; used as a foreground it painted selected authors dark-on-dark.
  `Theme::selection_style()` pairs them;
- **A render path reads the theme it is handed and never caches one.** A box storing `Arc<Theme>`
  goes stale the moment the theme changes, because the reassignment sites do not re-push into an
  open box.
- **An input surface makes its mode observable and draws the whole buffer.** `/chat` reserves its
  row in both modes with a `NOR`/`INS` badge and renders `before + caret + after`;
- **`HelpDialog` is searchable and mode-aware.** Printable keys filter, `Esc` clears the filter
  before closing, and it badges `NOR`/`INS`. Arrows and paging scroll in both modes;
- **The tab strip is the identity surface and its row is one width budget.** `plan_strip` reserves
  the key hints first and in full, drops the oldest label with an ellipsis, and drops the persona
  below `MIN_STRIP_PERSONA_COLS`.
- **The sidebar's subagent row is a scan surface:** name, agent type, status, no prose. A subagent's
  name comes from the pool and a free pool name always wins, so `Sally-2` means every pool name was
  held.
- **A focusable row has an action.** The focus list is built from rows whose activation is not a
  no-op, and the `SidebarFocusTarget` variants are exactly that set. Todo rows are not focusable;
  the `Todos` header is, and it still folds the section.
- **Sidebar focus is projection-only.** Identities are shared by keyboard navigation and mouse hit
  testing; selection clears on project-scope changes; the bounded `agent_tree` joins runs only by
  exact canonical task IDs.
- **The git sidebar is cached:** `GitSidebarState` drops stale generations silently, and git state
  is never rendered live per frame.

**Subagent runs.**

- **Subagent rows are projection-derived and last-known-good.** `select_session_work` reads
  session-owned child instances, falling back to a turn tree only for legacy snapshots, and folds
  records by explicit ids.
- **The subagent buffer is a view, not a modal.** Clicking a row replaces the transcript in the
  viewport rect; `Esc` returns, below the modal short-circuit and above every other handler.
- **The delegated tab follows the run and the follow is not a poll.** It reads through
  `CoreRequest::AgentRunTranscriptRead` from three triggers only: the body-free
  `AgentRunTranscriptAdvanced` hint, a tab boundary, and a terminal run.
- **The delegated tab's scroll is anchored and the extent is the wrapped extent.** A pinned view
  follows new rows; one scrolled up stays put, its pin released only by an explicit scroll up. The
  renderer writes extent and pin back onto the tab.

**Turns and submissions.**

- **Reasoning deltas must reach `add_reasoning`.** `add_assistant_text` parses literal `<think>`
  tags, so a raw delta falls through to `MsgPart::Text` and thinking renders as prose with no
  header.
- **A refused submit is not a stall — release it immediately.** `send_prompt` stamps `Working`,
  appends the message and clears the composer before the daemon acknowledges, so every
  failed-acceptance path must undo that.
- **A turn already running is not an unstarted turn.** `turn_already_active` (in-memory collision or
  the ADR-0007 lease conflict) means a turn is running, and `fail_unstarted_turn` would null its
  identity and set `Error` on a session that is actively working.
- **Classify a refusal before consuming any state.** `app/turn_submit.rs` is the one seam reading a
  `turn.submit` result and produces a typed `TurnSubmitOutcome`.
- **Give the user's text back on a recoverable refusal.** Use
  `PromptState::restore_prompt_with_stash` so a newer draft is displaced into the bounded stash and
  `mark_retry_without_message` suppresses the duplicate entry.
- **Keep the daemon idempotency key and the local staleness marker separate.** `request_id` is the
  receipt key and its derivation must not change. The local marker is `App::turn_submit_request`'s
  generation, which answers a different question: is this completion still about the submission the
  user is looking at?
- **A turn must be interruptible and the id is what makes it so.** `TurnCancel` is addressed by
  `(session_id, turn_id)` and the daemon rejects a mismatch, so `active_turn_id` is the only way to
  stop a turn.
- **The stall watchdog measures silence and long tools are silent.** `bash` reports only on
  completion, so a multi-minute build emits nothing.
- **Transcript loads preserve rows on empty success and reject stale request/session results.** See
  `crates/codegg-tui/src/commands/sessions.rs::apply_session_messages_loaded`.
- **Shutdown leaves daemon turns alone:** `crates/codegg-tui/src/app/mod.rs::App::prepare_shutdown`
  sends no core request.
- **Never put arithmetic in `bool::then_some`.** It evaluates eagerly, so `cond.then_some(a - b)`
  underflows and `Duration`'s `Sub` panics. Use `then(|| ..)` and `saturating_sub`;
- **The launch directory starts its own session.** `App::ensure_launch_session` runs once from the
  binary entry and is a no-op when a session is bound;

**Cadence, approvals and remote.**

- **There is no working strip; the row above the composer is situational.** Nothing is reserved
  between transcript and composer, so the transcript cannot reflow when turn state changes; task
  state is the `Ctrl+T` overlay.
- **One spinner, one cadence, one phase enum.** `spinner_frame(elapsed)` is pure over one frame
  table at 100 ms, and a second `SpinnerWidget` on `App` would compete.
- **The reasoning indicator is status-bar content and the daemon owns the value.**
  `build_status_summary` pushes it unconditionally and `status_bar.rs` must not mention reasoning,
  so no bar dimension becomes a function of the selection.
- **One approval on screen; the rest queue, and the queued row is the way back.**
  `show_permission_dialog` appends; assigning straight into `permission_dialog` destroyed the
  previous request with its `perm_id` and stranded the daemon's waiter.
- **A toast is a floating overlay at the frame's top right, not a composer strip.** See
  `FramePlan::toast` in `architecture/tui.md`; `/logs` keeps the durable record.
- **A toast's box is sized by the rows it paints:** `toast_height` counts with
  `crate::wrap::wrap_count` and the painter draws `crate::wrap::wrap_to_strings`' rows.
- **Human shell cells render via `MsgPart::ShellCell`,** with `/shell-*` in `commands/shell.rs` (see
  the `human-shell` skill).
- **Remote protocol is event/state-driven.** The `/tui` WebSocket speaks
  `codegg_protocol::tui::TuiMessage` with sequence-tagged `EventEnvelope` replay.
- **Never attribute a refusal to a component that is not at fault.** `core_client == None` is a lost
  connection on the socket frontend but merely "never given a `CoreClient`" on the `/tui` attach
  frontend.

**The interactive terminal.**

- **Terminal keys are modal input, one key per meaning.** INS: every printable plus
  `Enter`/`Backspace`/`Tab`/arrows/`Ctrl-C`/`Ctrl-D` to the PTY, `Esc` to NOR, `Ctrl+]` sends a real
  `0x1b` and stays.
- **A surface with the keyboard is not a viewer.** For a terminal the question is `TerminalFocus`,
  not `InputMode`, because a terminal in INS still reports the app's `Normal`;
- **Output is pulled on the existing cadence and input is serialized.**
  `service_terminal_output_pull` rides the pump tick and skips unless a mounted surface holds a live
  attachment with no read outstanding.
- **"Rides the existing cadence" is a claim about the arming.** The pull's only call site parks on
  `pending()` when `next_wake` is `None`, and `None` does not mean "sleep": `animation_interval`'s
  contributors were all.
- **The `[NOR]`/`[INS]` badge reports where the keyboard is, not what the composer thinks.**
  `ui_state.input_mode` is the composer's own mode and is wrong whenever the keyboard is elsewhere.
- **The composer's caret is derived and `PromptWidget` has no `focused` flag.**
  `App::composer_holds_keyboard` mirrors `App::on_key`'s priority chain.
- **Two carets, mutually exclusive, and the blink is the terminal's.** Insert positions the terminal
  cursor with `Frame::set_cursor_position` (never `set_cursor`); Normal paints a block. Both read
  `PromptWidget::caret_cell`.
- **The terminal is a reader, not a text editor.** The emulator keeps a bounded 5,000-row
  scrollback. Selection rules live in `tui::helix_selection`; `sync_viewport` clamps before every
  read.

**The composer.**

- **The composer owns a closed set of Normal-mode letters and a claimed letter never falls
  through.** `composer_claims.rs` is the single table; the binding map is consulted only for
  unclaimed letters.
- **A condition lives on the entry.** `j`/`k` carry `ClaimCondition::ContentSpansMultipleRows`,
  measured in the layout pass and cached as `ComposerFit::Measured`, so the gate and layout
  cannot disagree.
- **A consumed claim that does nothing is a dead key.** `i` is the app's only route back to Insert —
  the `None` arm, not a binding — so a reserved `i` would swallow the key and strand the user in
  Normal.
- **The live verbs are the motions and selection verbs.** `w`, `b`, `e`, `j`, `k`, `v`, `x`, `d`,
  `p`, `i`, `a`, `o`, `u`, `U`; every claim is live, so the runner's match is exhaustive.
- **An edit that changes length drops the held selection, and undo never evicts its newest entry.**
  The rule lives in `ComposerText::replace_range`, the one place every edit passes; `undo` and
  `redo` change length too.
- **The composer space menu and the help are derived from the claim table and the guard polices
  both.** `composer_verb_entries` is a read-only view over `COMPOSER_CLAIMS`; the menu shows each
  verb's `ComposerVerb::menu_label` and availability from `ClaimCondition::holds`.
- **The copy verb belongs to the composer space menu, and the help box never copies.** `space`
  toggles the menu; `y copy selection` is available only with a selection; `?` opens the help box
  and `HelpRoute` has only `Command`. Space inserts text in Insert mode and filter fields.
- **A letter the composer claims is not available to the app.** The four app actions that owned `x`,
  `d`, `i`, `a` moved to `Ctrl+Alt+X/D/E/S` in both maps.
- **Never make one key answer two questions.** `Esc` was both "leave insert" and "pass an escape
  byte", disambiguated by a hidden `pending_escape` latch, so a keystroke's destination depended on
  state the user could not see.
- **Multi-modifier chords are `{CONTROL, ALT}` only.** The TUI never pushes keyboard-enhancement
  flags, so the terminal is in legacy xterm encoding where `Ctrl+Shift+X` and `Ctrl+X` are one byte;

### `/queue` box

`components/dialogs/queue.rs`, mounted by `commands::queue::open_queue_box`.

- **The box renders, it does not decide.** It must never sort, filter or reorder
  `SessionState::user_prompt_queue`; the daemon owns the ordinal. Selection follows `entry_id`
  across projections, not the index; index-keyed selection slides the cursor onto another
  prompt and a later `d` deletes the wrong one.
- **Advertise only keys `handle_key` implements.** M004 owns `j/k`, `r`, `d`; M005 adds `a`, `e`,
  `[`/`]`. Naming one that does not exist in the hint *or* `EMPTY_STATE` teaches a dead key. `Esc`
  is handled but deliberately not hinted, like `TreeDialog`, because the modal host claims it first.
- **A `delivering` row is listed and offered to `d`.** The daemon refuses it with
  `user_prompt_queue_entry_delivering` and the box reports it as *being delivered*, never *expired*.
- **A mutation applies its own response's projection.** `queue_projection` returns the post-write
  projection in the write's response; `commands::queue` must never follow it with a
  `UserPromptQueueList`.
- **A new `Dialog` variant gets its keys in its component via `FocusManager`; never add an app-side
  router.**
- `close_dialog`'s `Dialog::Queue` arm cancels `DialogState::queue_delete_request` (and M005's
  add/edit/reorder states) so a late completion mutates nothing. It must **not** call
  `requeue_open_permission` — the box has a cursor, not a pending human decision.
- `/queue` is blocked for observers by **omission** in the fail-closed `is_observer_allowed_command`
  allowlist. Do not add it, nor the M005 actions.

### `/queue` authoring

- **Guard the text step structurally, not per letter.** `handle_key` matches `is_text_step()`
  **first, as a separate match**, and returns from it, so the browsing arm is unreachable while a
  composer is open. A per-arm `if !self.is_text_step()` lets a sixth action skip the guard and
  typing `d` deletes a prompt. Copy `ConnectDialog::is_text_input_step`'s shape; never add a shared
  `App`-level `captures_text` predicate.
- **Reorder's permutation is built from `pending` rows only.** The projection carries `pending`
  *and* `delivering`, but `reorder` checks against `status = 'pending'` with exact length equality,
  so naming a delivering row earns `user_prompt_queue_order_mismatch`.
- **`order_mismatch` re-reads once and reports — never a retry loop.** Blind retrying against a
  stale projection is a contention source.
- **Two deliberate asymmetries.** M004 lets the daemon refuse a `d` on a `delivering` row, while
  reorder **cannot** (the permutation would omit that row, succeed, and reorder nothing), so
  `reorder_selected` refuses locally and names which end it is at. The `unowned` refusal names no
  slash command, because none is registered — naming one would be the dead-key lie again.

### Connection dialog model pane

The pane is scoped to one connection. `start_selection_refresh` must resolve a focus for the fetch —
an unbound session falls back to an `active` connection, then to the first row — or the pane stays
empty and the session can never bind itself. `Up`/`Down` emit `TuiMsg::ConnectionFocusChanged`,
which re-drives `SessionSelectionRefresh { focus_connection_id }`. Never let the highlight move
without refetching: `pending_update` pairs the rendered models with the highlighted connection and
would bind the wrong model.

- **A selection write's preference revision must be adopted.** A successful
  `SessionSelectionUpdated` carries the runtime-preference row the write bumped;
  the `SessionSelectionLoad` completion adopts its revision before refreshing the
  dialog. Dropping it left the policy cache behind the daemon and the next
  `/approval yolo` failed with `preference_conflict` (expected 0, current 1).

### Session panel vitals

See `architecture/tui.md` §"Session panel vitals and ordered sections (P001)".

- `App::apply_core_event` scopes fallback facts to the selected session; speed needs matching `TurnStarted`/`TurnCompleted` session and turn IDs. Never use `SessionState::working_since`; missing usage and cache-write stay unavailable.

### Session checkout surface

Read `architecture/tui.md` §"The session checkout surface (M006, agent-workstream-blackboard)".
Three rules, each a defect first:

- The row shows the checkout's **branch**, or `root` for the project's own working tree, and a `⚠`
  when the checkout needs an operator. A row showing only a title and a timestamp makes the checkout
  invisible.
- `n` (new session in a new checkout), `w` (new session in the selected session's **existing**
  checkout) and `F` (fork into a new checkout) are three different acts. `w` must **name** the
  checkout: reusing "nothing" would quietly allocate one. Lowercase `f` stays the pre-existing plain
  fork.
- The launch runs as a registered background task and reports itself in a toast. The dialog stays
  open while it runs — closing the dialog cancels the task that reports it.

## See Also

`architecture/tui.md` (module contract), `architecture/theme.md` (theming surface),
`architecture/command.md` (command intent the chords share), `architecture/permission.md` (approval
dialog and escalation), `architecture/project_catalog.md` (project/workspace authority),
`.opencode/skills/agent/SKILL.md` (the turn), `.opencode/skills/core/SKILL.md` (the facade),
`.opencode/skills/lsp-ide/SKILL.md` (LSP leaves and preview-apply),
`.opencode/skills/human-shell/SKILL.md` (`/shell-*` and `ShellCell`),
`.opencode/skills/testing-ci/SKILL.md` (the `tui_render` family).

## Static Guards

Every guard below fails `verify.sh quick` and the CI `verify` job; they are the rules above in
executable form.

| Script | Enforces |
|---|---|
| `check_tui_project_authority.py` | No `session_state.project_dir` or `std::env::current_dir()` as project authority |
| `check_tui_editor_text_authority.py` | No second text buffer, filesystem read API, or `DocumentBuffer`/`Rope` construction in the editor path |
| `check_tui_composer_key_authority.py` | Claim table and both binding maps agree; four-chord model plus retired actions; `--self-test` injects each violation class |
| `check_tui_editor_key_authority.py` | No chord claimed twice or by a later stage; exact modifier bitmask; `--self-test` runs ten cases |
| `check_tui_editor_prefix_state.py` | Exactly one pending-prefix mechanism, typed `EditorPrefix` |
| `check_tui_editor_leaf_authority.py` | Leaf tables: unique printable glyphs, one per prefix, none behind a guard-block chord |
| `check_tui_editor_apply_path.py` | One `build_apply_request`, one `LspPreviewApply` construction, no unregistered candidate |
| `check_tui_editor_completion_authority.py` | `F8` and `Ctrl-x` claimed once, in Insert only, not shadowing the guard block |
| `check_tui_editor_doc_drift.py` | Every owned leaf gesture and claimed chord documented in `docs/tui.md`; declared-unbound keys unbound |
| `check_tui_transport_authority.py` | Remote sends gated on `App::is_ws_attach_transport()`, never `AppMode` alone |
| `check_tui_subagent_name_pool_isolation.py` | The TUI never resolves a subagent descriptor against the name pool |
| `check_tui_files_keymap_drift.py` | The files-panel `HINT`, `architecture/tui.md` table and `docs/tui.md` table and status quote name one set of verbs |
| `check_tui_files_no_local_fs.py` | The files-panel modules contain no local filesystem mutation call, `OpenOptions`/`File::options` handle or `DirBuilder` |

## Testing

The socket-connected TUI owns a session-scoped projection separately from `/observe`.
`set_session`, tab switch, and reconnect start a generation-fenced subscription validating
project/session/tab and stream identity; until the snapshot lands, `Ctrl+T`, `/sessions` and the
sidebar show loading or unavailable. Drain the bounded pre-install queue only after installation;
never route projection events through `AppMode` or the raw session event subscription.

Observer binding is separate: install the snapshot before replay; resume only while subscription,
descriptor and snapshot stay bound (else fresh-subscribe); route by observer subscription/stream,
ack accepted cursors and resync on gaps. Stop/revocation clears only observer state; its viewport
replaces Workspace, outranks review/subagent tabs, header shows only locator/coarse status.

Integration tests are families: `cargo test -p codegg-tui --test tui_render -- <member>`
(`<member>` is a filter, not a target). Rendering tests assert on buffers; inject wall-clock time.

## Source verification

Checked 2026-12-18: `architecture/tui.md`; `crates/codegg-tui/src/dialog_map.rs::dialog_map!`; `crates/codegg-tui/src/app/mod.rs::App::dock_target`; `crates/codegg-tui/src/composer_claims.rs::{ClaimCondition,ComposerFit,ComposerVerb::menu_label}`; `crates/codegg-tui/src/components/messages/layout.rs`; `crates/codegg-tui/src/components/space_menu.rs::render_space_menu`; `crates/codegg-tui/src/app/state/space_menu.rs::SpaceMenuState`; `crates/codegg-tui/src/app/space_menu_dispatch.rs::{App::reconcile_space_menu,App::status_notices}`; `crates/codegg-tui/src/layout.rs::FrameClaims`; `crates/codegg-tui/src/input.rs::space_is_not_help_and_question_mark_remains_help`; the listed `check_tui_*` guards' `verify.sh`/CI wiring; `crates/codegg-tui/src/app/state/file_tree.rs::{FileTreeState,InlineEdit,InlineEditKind,FileMutationFence}`; `crates/codegg-tui/src/commands/file_tree.rs::{handle_panel_key,handle_inline_edit_key,submit_inline_edit,apply_workspace_file_mutation}`; `crates/codegg-tui/src/components/dialogs/files.rs::{HINT,FilesDialog::handle_key}`; `crates/codegg-tui/src/components/file_tree.rs::inline_edit_line`; `scripts/check_tui_files_keymap_drift.py`; `scripts/check_tui_files_no_local_fs.py`; `crates/codegg-tui/src/app/state/file_tree.rs::{begin_pending_mutation,finish_pending_mutation,mark_paste_source,clear_paste_source}`; `crates/codegg-tui/src/commands/file_tree.rs::{confirm_trash_selected,confirm_permanent_delete_selected,apply_pending_delete_confirmation,copy_selected_full_path,copy_selected_relative_path,append_ignore_selected}`; `crates/codegg-tui/src/app/space_menu_dispatch.rs::{handle_files_space_menu_key,files_space_entries,files_submenu_entries}`; `crates/codegg-tui/src/app/state/dialog.rs::PendingWorkspaceFileDelete`; `docs/tui.md`; `scripts/check_tui_files_keymap_drift.py` fixture; `plans/adrs/ADR-0101-daemon-owned-workspace-file-mutations.md`; M004 workspace change projection: `crates/codegg-tui/src/app/state/workspace_changes.rs::{WorkspaceChangesState,WorkspaceChangedFile,WORKSPACE_CHANGES_REFRESH_INTERVAL}`, `crates/codegg-tui/src/commands/workspace_changes.rs::{tick_interval,refresh,refresh_at,service_refresh,apply_loaded}`, `crates/codegg-tui/src/components/file_tree.rs::FileTreeView::with_changes`, `crates/codegg-tui/src/components/dialogs/files.rs::FilesDialog::adopt_changes`, `crates/codegg-tui/src/components/editor.rs::EditorWidget::changed_lines`, `crates/codegg-tui/src/theme.rs::Theme::changed`, `crates/codegg-tui/src/theme_projection.rs::Theme::from`, `crates/codegg-protocol/src/git.rs::{GitReadOperationDto::WorkspaceChanges,GitReadRequestDto,GitReadResultDto,GitWorkspaceChangesDto,GitWorkspaceChangedFileDto,GitLineRangeDto,MAX_GIT_CHANGED_LINE_RANGES_PER_FILE,MAX_GIT_CHANGED_LINE_RANGES}`, `src/core/daemon_reads.rs::{CoreDaemon::workspace_change_facts,CoreDaemon::resolve_workspace_git_root,git_read_facts}`, `crates/egggit/src/diff.rs::changed_line_ranges`, and `plans/adrs/ADR-0102-daemon-owned-workspace-change-projection.md`. Checked 2026-12-19 for the RP001 repositories panel against `crates/codegg-tui/src/components/dialogs/repos.rs::{ReposDialog,docks_as_viewer,activity_bubble_color,handle_key,hint_line}`, `crates/codegg-tui/src/commands/repos.rs::{quick_switch,is_quick_switch_label}`, `crates/codegg-tui/src/app/state/repos.rs::{ReposState,ReposConfigDefaults,resolve_default_project_id}`, `crates/codegg-tui/src/app/input.rs::TuiMsg::CloseDialog`, `crates/codegg-tui/src/components/dialogs/confirm.rs`, `src/core/daemon_repos.rs`, `src/core/repos_activity.rs::ReposActivityRegistry`, and `crates/codegg-core/src/project_catalog.rs::{remove_project_for_panel,restore_project_for_panel}`. Checked 2026-12-19 the RP002 temporary panel toggles and focus view against `crates/codegg-tui/src/panels/mod.rs::{SidePanelHost::layout_map,SidePanelHost::persisted_panel_at,SidePanelHost::toggle_left_repos,SidePanelHost::toggle_right_session,SidePanelHost::toggle_focus_view,SidePanelHost::settle_temporary_layout,FocusViewSnapshot}`, `crates/codegg-tui/src/commands/panels.rs::{toggle_left_repos,toggle_right_session,toggle_focus_view,select_panel,set_panel_placement,cycle_panel_placement}`, `crates/codegg-tui/src/input.rs::{ActionKey::ToggleLeftRepos,ActionKey::ToggleRightSession,ActionKey::ToggleFocusView,is_normal_only}`, `crates/codegg-tui/src/app/mod.rs::App::main_composer_normal_context`, `crates/codegg-tui/src/commands/editor_tests.rs::panel_toggle_keys_do_not_steal_the_editor_route_bindings`, and `crates/codegg-tui/tests/tui_render/tui_panel_placement.inc`. Checked 2026-12-20: `Component::handles_tab` in `crates/codegg-tui/src/components/component.rs`, `FocusManager::handle_key` and `tab_is_forwarded_when_the_component_owns_tab_fields` in `crates/codegg-tui/src/components/component/focus.rs`, `SnippetDialog::handles_tab` in `crates/codegg-tui/src/components/dialogs/snippet.rs`, and `SshDialog::{handles_tab,handle_key}` in `crates/codegg-tui/src/components/dialogs/ssh.rs`; `crates/codegg-tui/src/theme.rs::{traffic_light,is_light_background}`; `SshDialog::{status_glyph,host_detail_lines,trust_command,SshAddForm,handle_browse_key,handle_input_key}`; `crates/codegg-tui/src/components/dialogs/repos.rs::{activity_bubble_color,host_status_display}`; `crates/codegg-tui/src/app/state/ssh.rs::{SshState,SshMutationSlot}`; and `crates/codegg-tui/src/commands/ssh.rs`. Checked 2026-12-20 for RP003 WP-B remote repositories: `src/core/daemon_repos.rs::repos_panel_snapshot`; `src/core/remote_hosts.rs::handle_workspace_register_remote`; `crates/codegg-tui/src/app/state/repos.rs::{ReposState::all_repositories,ReposState::begin_directory_request,ReposState::apply_directory,ReposState::directory_host_id,ReposState::pending_remote_add,ReposState::take_pending_remote_add}`; `crates/codegg-tui/src/commands/repos.rs::{register_remote_repository,request_directory,create_directory,apply_directory_created,request_directory_selection,request_remote_add_confirmation,open_add_remote_host,open_remote_directory_picker}`; `crates/codegg-tui/src/commands/ssh.rs::apply_add_finished`; `crates/codegg-tui/src/app/mod.rs::{App::apply_core_event,App::close_dialog}`; `crates/codegg-tui/src/components/dialogs/repos.rs::{ReposMode::RemoteHosts,ReposDialog::open_remote_directory_picker,ReposDialog::handle_remote_hosts_key,ReposDialog::new_session_repos,ReposDialog::default_worktree_kind_for,ReposDialog::new_session_start_shortcut,render_remote_hosts,repo_column_lines,worktree_column_lines,branch_column_lines}`; and tests `remote_host_picker_lists_status_and_browses_host_folders`, `remote_directory_picker_carries_host_and_returns_to_host_list`, `remote_new_session_defaults_to_remote_root_and_shows_r006_limitation`, `remote_directory_and_registration_requests_carry_host_id`, `remote_host_events_refresh_an_open_repos_panel`, and `add_from_repos_picker_handoff_opens_remote_directory_picker`. Checked 2026-12-20 for selection-update preference revision adoption: `CoreResponse::SessionSelectionUpdated` in `crates/codegg-protocol/src/core.rs`, `start_selection_update` in `crates/codegg-tui/src/commands/session_selection.rs`, `TuiCommand::SessionSelectionLoad` handling in `crates/codegg-tui/src/runtime/command_dispatch.rs`, and the tests `a_successful_selection_update_reloads_the_connection_catalog` and `a_selection_update_revision_reaches_the_next_yolo_request`.; Checked 2026-12-20 for the configurable editor keymap: `crates/codegg-config/src/editor.rs::{KeymapFocus,ScopedKeyBinding,EditorConfigFile::flatten_focus}`, `crates/codegg-tui/src/editor_keymap.rs::{EditorKeyAction,KeymapPath,EditorKeymap::apply,EditorKeymap::help_rows}`, `crates/codegg-tui/src/editor.rs::EditorPrefix::Keymap`, `crates/codegg-tui/src/commands/editor.rs::{resolve_pending_prefix,execute_key_action}`, `crates/codegg-tui/src/app/mod.rs::App::run_keymap_global_action`, `crates/codegg-tui/src/components/dialogs/help.rs::HelpDialog::with_keymap`, and `crates/codegg-tui/src/panels/mod.rs::PanelCtx::keymap`; Checked 2026-12-20 for the VIM profile and global switch: `crates/codegg-tui/src/commands/editor_vim.rs::{VimState,VimPending,VimOperator,VimVisual,VimFind,vim_buffer_key,step_key,finish_insert,escape_normal,switch_vim_profile,apply_vim_profile_with,refresh_profile_bindings,last_reachable_line}`, `crates/codegg-tui/src/commands/editor.rs::{dispatch_editor_key,editor_buffer_key,submit_edit,editable}`, `crates/codegg-tui/src/app/state/editor.rs::{EditorState::vim,EditorState::vim_mode}`, `crates/codegg-tui/src/app/mod.rs::{App::on_key_inner,App::dispatch_frontend_action,App::persist_vim_mode_to_config}`, `crates/codegg-tui/src/input.rs::{build_bindings,build_help_lines}`, `crates/codegg-tui/src/components/editor.rs::{EditorWidget::profile,ClusterWeight::Profile}`, `crates/codegg-tui/src/components/dialogs/help.rs::searchable_help_rows`, `crates/codegg-tui/src/editor.rs::{EditorCommandName::VimMode,EditorCommandName::HelixMode}`, `crates/codegg-tui/src/command.rs::{BuiltinSlashAction::Vim,BuiltinSlashAction::Helix}`, and `crates/codegg-core/src/frontend_action.rs::{FrontendAction::EnableVimMode,FrontendAction::DisableVimMode}`. Checked 2026-12-20 for the K003 tandem Helix/VIM parity audit: `crates/codegg-tui/src/commands/editor_vim.rs::{VimPending,VimOperator,VimMotion,transform_case,apply_char_operator,apply_line_operator,motion_result,increment_number_at_cursor,step_operator_pending,step_visual,step_normal,step_key,join_lines,replace_visual_char}`, `crates/codegg-tui/src/commands/editor.rs::{handle_normal_key,handle_insert_key}`, `crates/codegg-tui/src/editor.rs::{IndentUnit,detect_indent_unit,outdent_bytes,view_align_line}`, the K003 tests in `crates/codegg-tui/src/commands/editor_tests.rs`, and the receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`. Checked 2026-12-21 for GP002 (ADR-0107): `crates/codegg-tui/src/app/state/git_panel.rs::{GitPanelState,PendingCommitAction,PendingCommitMessage}`, `crates/codegg-tui/src/commands/git_panel.rs::{compute_display,refresh,toggle_stage,confirm_commit,execute_push,activate_generated_preview,blank_commit_message,edit_commit_message,after_commit_document_opened,commit_message_text}`, `crates/codegg-tui/src/commands/editor.rs::{apply_editor_opened,save_editor,close_file_tab}`, `crates/codegg-tui/src/components/dialogs/git.rs::{GitDialog,Overlay}`, `crates/codegg-tui/src/dialog_map.rs`, and the tests in `crates/codegg-tui/src/commands/editor_tests.rs` and `crates/codegg-tui/src/command_route_tests.rs`. Checked 2026-12-21 for GP003 (ADR-0107): `crates/codegg-tui/src/app/state/diff_view.rs::{DiffRequestKind,DiffViewState,EditableSplit,changed_ranges}`, `crates/codegg-tui/src/commands/diff_viewer.rs::{open_diff,apply_diff_finished,apply_editable_finished,return_to_git_panel}`, `crates/codegg-tui/src/components/diff.rs::{DiffViewer::from_patch,render_baseline_pane}`, `crates/codegg-tui/src/components/dialogs/diff.rs::DiffBrowserDialog`, `crates/codegg-tui/src/app/render.rs::App::render_editor_view`, `crates/codegg-tui/src/commands/editor.rs::{dispatch_editor_key,handle_editor_key,save_editor,apply_editor_operation_finished}`, `crates/codegg-tui/src/unified_diff.rs::parse_patch`, and the `commands::diff_viewer`, `components::diff`, `components::dialogs::diff`, and `unified_diff` tests. Checked 2026-12-21 for GP004 (ADR-0107): `crates/codegg-core/src/command_catalog.rs` (`/git`), `crates/codegg-core/src/frontend_action.rs::FrontendAction::OpenGitPanel`, `crates/codegg-tui/src/commands/git_panel.rs::dispatch_git`, `crates/codegg-tui/src/app/state/git_panel.rs::GitPanelOverlay`, `crates/codegg-tui/src/components/dialogs/git.rs::GitDialog::adopt`, `crates/codegg-tui/src/commands/panels.rs::{open_panel_box,select_panel}`, and `crates/codegg-tui/src/command_route_tests.rs::the_git_forms_route_to_the_git_panel_action`; checked 2026-12-21 for workspace-only completion scoping: `crates/codegg-tui/src/commands/editor.rs::current_completion_scope` and `crates/codegg-tui/src/commands/editor_tests.rs::commit_message_edits_never_arm_insert_completion`. Checked 2026-12-21 for DBG002 (ADR-0108): `crates/codegg-core/src/command_catalog.rs` (`/debug`), `crates/codegg-core/src/frontend_action.rs::FrontendAction::OpenDebugPanel`, `crates/codegg-tui/src/commands/debug_panel.rs::{dispatch_debug,issue_operation,apply_loaded,tick_interval,service_refresh,toggle_editor_breakpoint}`, `crates/codegg-tui/src/app/state/debug_panel.rs::DebugPanelState`, `crates/codegg-tui/src/components/dialogs/debug.rs::{DebugDialog,adopt,handle_key}`, `crates/codegg-tui/src/app/render.rs::{App::refresh_debug_surfaces,App::render_editor_view}`, `crates/codegg-tui/src/components/editor.rs::EditorWidget`, `crates/codegg-tui/src/panels/mod.rs::SidePanelId::Debug`, and `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc`; Checked 2026-12-22 for R002 against `crates/codegg-tui/src/app/state/file_tree.rs::{FileTreeState::reconcile_paste_source,FileTreeState::begin_pending_history,FileTreeState::finish_pending_mutation_with_history}`, `crates/codegg-tui/src/commands/file_tree.rs::apply_workspace_file_mutation`, `crates/egggit/src/diff.rs::parse_changed_lines`, and `crates/codegg-tui/src/app/state/workspace_changes.rs::WorkspaceChangesState::{is_changed_file,ranges_for}`. Checked 2026-12-22 for R005 VIM Normal configured bindings against `crates/codegg-tui/src/commands/editor.rs::{editor_buffer_key,vim_normal_keymap_key}` and `crates/codegg-tui/src/commands/editor_tests.rs::vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion`.
