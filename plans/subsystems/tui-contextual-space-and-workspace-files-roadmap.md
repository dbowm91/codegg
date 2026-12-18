# TUI contextual space menu and workspace files roadmap

Status: closed

Repository baseline: `a44582b7e` (branch `feat/auto-20261217-8ab62ae2`).

Long-term references:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#29-system-invariants` (2, 3, 7, 8, 24)
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#phase-4--multi-project-and-multi-session-tui`

Related ADRs:

- `plans/adrs/ADR-0100-contextual-space-menu-replaces-composer-hint-row.md` — accepted 2026-12-18; amends ADR-0042's `space` chord and copy-verb decision.
- `plans/adrs/ADR-0101-daemon-owned-workspace-file-mutations.md` — accepted 2026-12-18; authority for create, rename, duplicate, copy, trash, permanent delete, git-ignore edits, and undo history.
- `plans/adrs/ADR-0102-daemon-owned-workspace-change-projection.md` — accepted 2026-12-18; authority for the files-panel change index and editor changed-line ranges.
- `plans/adrs/ADR-0042-composer-normal-mode-key-ownership.md` — accepted; all parts except its `space`/copy-verb amendment and Decision part 7 remain in force.
- `plans/adrs/ADR-0022-daemon-authorized-workspace-directory-listing.md` — accepted; the directory listing remains daemon-owned and bounded.

Adjacent lines not reopened: `plans/subsystems/tui-workspace-and-panel-surface-corrective-addendum.md` (unrelated M008/M012 work stays there), `plans/subsystems/tui-editor-helix-keymap-config-roadmap.md` (the editor's space-menu configuration remains its contract), and `plans/subsystems/file-picker-rework-roadmap.md` (panel chrome and tree authority stay closed).

## 1. Purpose and ownership boundary

This line delivers Workorder 4's four user-facing goals: the contextual space menu replaces the composer hint row; the files panel gains create, rename, undo/redo, duplicate/copy/paste, trash and permanent delete, and path/git-ignore submenus; and files-panel and editor gutter highlight uncommitted changes. The daemon owns every filesystem and git fact; the TUI owns presentation, key dispatch, and transient input state only.

The line owns:

- the shared space-menu model, its lower-right overlay rendering, its toggle and contextual provider contract, and the removal of the composer hint row;
- new daemon-owned workspace file mutation requests and their bounded undo/redo history;
- the files-panel interaction layer shared by its docked box and `/files` route surface;
- a daemon-owned changed-path and changed-line projection consumed by the files panel and editor gutter.

It does not own: document editing, git mutations, command-catalog entries, or the existing panel/editor key authority guards.

## 2. Work classification

### Invariants

- No composer hint row is reserved or painted in any route or mode.
- `space` in a text-entry or filter field inserts a space; in a navigation surface it toggles one shared menu overlay.
- `?` opens help; bare `space` never opens help.
- The menu overlay paints after every panel and stays bottom-right, visible over all panels; switching panels while it is open updates its content rather than closing it.
- The files panel never reads or mutates the local filesystem on its own; every mutation and every git fact crosses the daemon boundary.
- A blank name never deletes or renames an entry; `Esc` and blank `Enter` cancel inline creation/rename.
- A recoverable trash delete is undoable; a permanent delete is never undoable and its confirmation says so.
- Existing writer fencing, repository lock, checkout reservation, containment, and audit rules apply to every workspace mutation.

### Capabilities

- Contextual space menu with toggle, unified appearance, and live panel selection while open.
- Inline files-panel create file/directory and rename.
- Files-panel undo/redo for rename and trash delete.
- Duplicate, copy-and-paste, trash delete, permanent delete, path copy, and git-ignore/exclude additions.
- Uncommitted-change highlighting for files/directories and changed-line-number highlighting in the editor.

### Infrastructure

- Shared space-menu provider/renderer and App-level menu state.
- Workspace file mutation request family, daemon handlers, platform trash adapter, bounded undo/redo journal, and listing-refresh integration.
- Extended daemon git change projection with changed paths and inclusive working-tree line ranges.

### Polish

- Help, architecture, TUI skill, and user documentation updates; guard wiring; tui-test receipts under `/Users/davidbowman/projects/screenshots/workorder4`.

## 3. Non-goals

- Making every editor Normal-mode chord configurable; only the existing space menu remains configurable through `editor.toml`.
- Undo/redo for file creation, duplication, copy/paste, or permanent delete.
- Git staging, committing, or history rewriting from the files panel.
- A new panel chrome, a new file-tree walker, or a frontend-local filesystem fallback.
- Reopening closed milestones in the TUI workspace, file-picker, or editor parity lines.

## 4. Current state

`crates/codegg-tui/src/app/mod.rs::composer_hint_row` returns `Esc normal · type` in Insert and `space help` in Normal; `composer_hint_text_bounded` composes that row with panel hints, chat-seed hints, stop/working keys, resize/pending-shell labels, and `situational_facts()`. `app/render.rs::render_composer_hints` paints it above the composer and `layout.rs::FrameClaims::hint_rows` reserves its row. `input.rs` maps both `space` and `?` to `InputAction::Help` in both binding maps.

The editor already has a bottom-right space menu: `EditorPrefix::Space`/`SpaceMenu(MenuPath)` (`editor.rs`), `SPACE_LEAVES`, `EditorKeymap::menu_view` (`editor_keymap.rs`), and `EditorWidget::render_space_menu` (`components/editor.rs`). It is rendered inside the editor's text area, is not shared with other panels, and pressing `space` while it is open does not toggle it closed.

The files panel surfaces are the docked `FilesDialog` (`components/dialogs/files.rs`, hosted as `SidePanelId::Files`) and the `/files` tree pane (`commands/file_tree.rs::handle_panel_key`, `components/file_tree.rs`). Both consume the daemon-owned `WorkspaceDirectoryList`; `r` currently refreshes, and `d`/`u` are page motions with `Ctrl`. The daemon already exposes `DocumentCreate`/`DocumentDelete` for file content, with `checked_workspace_file_create`/`checked_workspace_file_delete` containment, repository lock and checkout reservation in `src/core/daemon_documents.rs`. It exposes no directory-create, rename, copy/duplicate, trash, permanent-delete, or ignore-append request.

Git reads are daemon-owned through `CoreRequest::GitRead` and `GitDiff`; `GitReadOperationDto::Diff` returns changed paths/kinds/counts only (`crates/codegg-protocol/src/git.rs`), and `egggit::status_v2::rich_repo_status` already reports staged, unstaged, untracked and conflicted paths. No daemon contract publishes changed line numbers or feeds the files panel/editor gutter.

## 5. Target architecture

- `components/space_menu.rs` + App-level `SpaceMenuState` own open/closed, source surface and nested path; `render_space_menu` paints last in frame composition. Surface providers supply ordered entries and leaf dispatch; the editor provider reads `EditorKeymap`.
- `CoreRequest::WorkspaceFileMutation` (family) owns create/rename/duplicate/copy/trash/permanent-delete/ignore operations and `WorkspaceFileUndo`/`WorkspaceFileRedo`; handlers run under the existing workspace lock, checkout reservation and writer-fence patterns in `src/core/daemon_documents.rs` and new bounded modules.
- A daemon-owned platform trash adapter moves entries to the OS trash and returns enough identity to restore on undo; unsupported platforms refuse rather than permanently delete.
- `GitReadOperationDto::Diff` gains bounded changed-line ranges and untracked entries, computed in the daemon from the read-only `egggit` layer; the TUI derives directory highlighting as a presentation over the daemon path set.

## 6. Dependency graph

```text
M001 contextual space menu (hard: none)
M002 files create/rename/undo (hard: none; ADR-0101)
        |
        `--> M003 duplicate/copy/delete + space submenus (hard: M002; ADR-0101)
M002 + M003 --> M004 files/editor git awareness (hard: M002, M003; ADR-0102)
```

## 7. Milestones

### M001 — Contextual space menu replaces the composer hint row

Class: capability (with invariant: no composer hint row).

Objective: one shared bottom-right space menu toggles across editor and panels, shows contextual entries for the active surface, updates while panels are selected, and removes the composer hint row.

Dependencies: ADR-0100 accepted; none code-level.

Deliverable boundary: `plans/implementation/tui-contextual-space-and-workspace-files/001-contextual-space-menu.md`.

Exit conditions: composer hint row and reservation removed; space toggles menu everywhere; panel switch while open updates it; `?` still opens help; todo strip intact; tui-test receipt proves toggle, absence of row, dynamic panel switch.

### M002 — Workspace files create, rename, undo and redo

Class: capability (with invariant: daemon owns all mutations).

Objective: `d`/`n` inline creation and `r` inline rename in the files panel, daemon-executed, with `u`/`Shift+U` undo/redo for name changes and trash-delete entries.

Dependencies: ADR-0101 accepted.

Deliverable boundary: `plans/implementation/tui-contextual-space-and-workspace-files/002-workspace-files-create-rename-undo.md`.

Exit conditions: inline inputs by the file icon; Enter applies, Esc/blank Enter cancels with no deletion; daemon request/handlers and undo/redo journal; no frontend filesystem calls.

### M003 — Workspace files duplicate, copy, paste, delete and space submenus

Class: capability.

Objective: duplicate/copy/paste/trash/permanent delete and files-panel space submenus for path copy and git ignore/exclude.

Dependencies: M002 (hard); ADR-0101 accepted.

Deliverable boundary: `plans/implementation/tui-contextual-space-and-workspace-files/003-workspace-files-copy-delete-space-submenus.md`.

Exit conditions: `Shift+D`, `Shift+C`, `Shift+P`, `Delete`, `Shift+Delete`, space `p`/`g` submenus work through daemon requests; confirmations; tests and tui-test receipts.

### M004 — Files panel and editor git awareness

Class: capability.

Objective: highlight files/directories with uncommitted changes and changed line numbers in opened files, driven by daemon-owned git facts.

Dependencies: M002 and M003 (hard, panel/list model); ADR-0102 accepted.

Deliverable boundary: `plans/implementation/tui-contextual-space-and-workspace-files/004-workspace-git-change-awareness.md`.

Exit conditions: daemon change projection; files-panel row highlighting and editor gutter line-number highlighting; refresh after commit; tui-test receipt.

## 8. Cross-cutting requirements

### Storage and migration

No durable schema migration is required. Undo history is bounded in-memory daemon state; its loss on restart is stated and never claims durable undo.

### Protocol and compatibility

New request/result DTOs are additive with serde defaults where they extend existing types. Older peers that do not understand a request answer `Unsupported`; clients do not fall back to local filesystem or git operations.

### Security and authorization

Every workspace file mutation uses `DirectProject` + `FileModify`, the daemon's bounded path containment, symlink refusal, repository lock, checkout reservation gate and audit coverage. `.git/info/exclude` writes resolve the git directory daemon-side and never follow a client-supplied path. Trash and permanent delete refuse the workspace root, `.git` metadata and symlink escapes.

### Concurrency, cancellation, and recovery

Mutation requests carry request ids; stale completions are dropped by generation/request fence; a failed copy/trash leaves the original intact; temporary staging paths are cleaned up. Conflict (target exists) refuses rather than overwrites unless the operation defines a free suffix.

### Observability and audit

Mutations are audited under the daemon's existing request audit path; user-visible refusals name the path or reason without exposing absolute daemon paths.

### Documentation and operations

`architecture/tui.md`, `docs/tui.md`, `.opencode/skills/tui/SKILL.md`, and `plans/adrs/README.md` are updated with the new contracts; doc/skill budgets are re-banked by their sanctioned commands.

## 9. Verification strategy

- Focused unit tests in protocol, egggit parsers, daemon mutation/trash/undo, and TUI state/rendering.
- `cargo test` for focused families only; `scripts/verify.sh quick` after each milestone; never `scripts/verify.sh full` per workorder 4 rules.
- tui-test driving the real TUI with receipts saved under `/Users/davidbowman/projects/screenshots/workorder4`.
- New/changed static guards wired into `scripts/verify.sh` and `.github/workflows/ci.yml` when a silent-failure class is introduced.

## 10. Risks and decision points

- ADR-0100 reverses ADR-0042's accepted `space` help chord; the ADR records the superseding clause and the composer copy verb moves into the space menu.
- System trash is platform-specific; the daemon adapter supports the host platform and refuses elsewhere rather than degrading to permanent delete.
- A unified menu overlay must preserve editor keymap configurability and panel-selection chords; any conflict is resolved by a single owner per key and covered by a test.
- Git change refresh after an external commit uses the existing tick/refresh triggers without adding a second timer.

## 11. Completion definition

All four milestones are closed, their acceptance criteria are demonstrated with tui-test receipts under the workorder provenance directory, `scripts/verify.sh quick` is green, and workorder 4's goals are marked complete in the living workorder list without a remote push.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 | closed | `plans/implementation/tui-contextual-space-and-workspace-files/001-contextual-space-menu.md` | `plans/closure/tui-contextual-space-and-workspace-files/001-status.md` | none |
| M002 | closed | `plans/implementation/tui-contextual-space-and-workspace-files/002-workspace-files-create-rename-undo.md` | `plans/closure/tui-contextual-space-and-workspace-files/002-status.md` | none |
| M003 | closed | `plans/implementation/tui-contextual-space-and-workspace-files/003-workspace-files-copy-delete-space-submenus.md` | `plans/closure/tui-contextual-space-and-workspace-files/003-status.md` | none |
| M004 | closed | `plans/implementation/tui-contextual-space-and-workspace-files/004-workspace-git-change-awareness.md` | `plans/closure/tui-contextual-space-and-workspace-files/004-status.md` | none |

## Source verification

Checked 2026-12-18 against baseline `a44582b7e`: composer hint row sources in `crates/codegg-tui/src/app/mod.rs` and `app/render.rs`, editor space menu in `editor.rs`/`editor_keymap.rs`/`components/editor.rs`, files panel keymap in `commands/file_tree.rs` and `components/dialogs/files.rs`, daemon document create/delete in `src/core/daemon_documents.rs`, git read DTOs in `crates/codegg-protocol/src/git.rs` and `crates/egggit/src/diff.rs`/`status_v2.rs`. Closure state checked 2026-12-18 against `0d2ed37f4`: M001–M004 and ADR-0100/0101/0102 are closed/accepted, with `plans/closure/tui-contextual-space-and-workspace-files/004-status.md` and the live receipt package verified.