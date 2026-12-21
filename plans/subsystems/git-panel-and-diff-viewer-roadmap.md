# Git Panel and Diff Viewer Roadmap

Status: closed (2026-12-21)

Long-term references:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Related ADRs:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

## 1. Purpose and ownership boundary

This workstream owns the human-facing Git workflow in codegg: the daemon-owned Git panel read model and human Git mutations, the commit-message agent and commit-message document, the TUI Git panel, the editable split-pane diff viewer, and canonical `/git` and `/panels` wiring. It consumes existing Git reads (`egggit`), the typed mutation executor, the document/editor controller, the panel host, the model picker, and the command catalog. It does not own model-facing Git tool policy, contained Git execution (ADR-0048/ADR-0044), remote-node execution, merge-conflict resolution UI, or history rewriting beyond typed commit/push results.

## 2. Work classification

### Invariants

- TUI performs no local Git execution or filesystem reads; all Git facts and mutations arrive through daemon requests.
- Model-facing Git tool refusals remain unchanged; the human-attested policy is an explicit daemon opt-in only.
- Editor text authority stays in the daemon document controller; the commit-message document never touches disk.
- `/git`, `/panels`, docking, help, and frontend-action guards remain the single source of truth.

### Capabilities

- Git panel Changes and History views, selection, checkboxes, diff open, commit preview/confirmation, NOR/INS commit box, push options, model picker target.
- LLM commit-message generation with debounce, customizable `commit` agent prompt, and model/reasoning precedence.
- Commit-message tab in the standard editor with undo/redo, no-op `:w`, and retained last message.
- Editable split-pane diff for working-tree files; roll-up and read-only views for all outstanding diffs and history commits.

### Infrastructure

- `GitRead` Changes/History DTOs, diff sources, `GitStage`/`GitCommit`/`GitPush`/`GitCommitMessageGenerate` requests, authorization descriptors, commit agent asset, `DocumentScope::CommitMessage`, human-attested Git policy opt-in.
- Hosted `Git` panel/dialog identity and state, diff route/state, command-catalog and frontend-action additions.

### Polish

- Footer model/reasoning indicator, truncation notices, empty/error states, and docs/architecture/skill updates.

## 3. Non-goals

- No contained remote Git backend (ADR-0044) and no remote-node Git operations.
- No frontend-side `.git` parsing or working-tree scanning.
- No merge/rebase/cherry-pick conflict editor, stash management UI, or interactive history rewrite in this workstream.
- No new authentication mechanism; Git credentials stay with the existing environment and sandbox profile.

## 4. Current state

At baseline `efdf10bdf`: `crates/codegg-protocol/src/git.rs` defines `GitReadOperationDto::{Status,Diff,Branches,WorkspaceChanges}` and `GitDiffRequestDto`/`GitRevertRequestDto`; `src/core/daemon_git.rs` serves `GitDiff` and `GitRevert` and `src/core/daemon_reads.rs` serves the Git read facts; `GitMutationExecutor` refuses `Add` without the private publisher and network operations via policy; `src/core/daemon_editor_inline.rs` and `src/agent/title.rs` establish the one-shot LLM pattern; `crates/codegg-tui` has hosted panels, `Dialog`/`DialogType`/`SidePanelId`, files-panel mechanics, read-only `DiffDialog`/`DiffBrowserDialog`, `/models` picker (session/advisor targets), and the slash-command registry. No Git panel, commit editor, `/git` command, or editable split diff exists.

## 5. Target architecture

The daemon exposes the Git panel read model and human Git mutations under the Git family, authorized as direct-project `GitRead`/`GitWrite` and routed through the workspace binding and writer fence. Commit-message generation is a one-shot daemon request using the `commit` agent overlay and staged diff; the commit-message document is a daemon in-memory document scope. The TUI `GitPanel` hosted component holds only view state and dispatches requests, refreshing on generation-fenced responses. The diff viewer extends the editor route: the right pane is the live document for working-tree paths, the left pane is daemon baseline content; read-only browser/detail views cover aggregate and commit diffs. `/git` is a catalog descriptor; bare `/git` opens the Git panel box; `Git` is a first-class `/panels` entry.

## 6. Dependency graph

```text
GP001 daemon Git panel model and commit agent
    | hard
    +--> GP002 TUI Git panel and commit editor
    | hard
    +--> GP003 editable split diff viewer
             | hard
             `--> GP004 /git and /panels wiring, live receipt, closure
```

GP002 also depends on GP003 for the panel `d` action to open the split diff; the interfaces are stable from GP001.

## 7. Milestones

### Milestone GP001 — Daemon Git panel model, human mutations, commit agent, commit document

Class: capability (with infrastructure).

Objective: deliver the daemon contracts and state the TUI consumes: Changes/History reads, diff sources, human stage/commit/push with the explicit policy opt-in, commit-message generation, and the commit-message document scope.

Dependencies: ADR-0107 accepted.

Deliverable boundary: protocol/DTO additions, daemon handlers, authorization descriptors, `commit` agent asset and generated code, document scope, focused daemon/protocol tests.

User or operator value: any frontend can list changes/history, stage/commit/push, and generate commit messages.

Exit conditions: all protocol shapes serialize/round-trip; daemon tests prove stage/commit/push and refusals; commit agent precedence and generation bounded; commit-message document opens/edits/saves as no-op and retains last message.

Deferred work: TUI presentation.

### Milestone GP002 — TUI Git panel and commit-message editor

Class: capability.

Objective: deliver the hosted Git panel/dialog with Changes and History views, collapsible groups, navigation, checkboxes, diff/history/tree/changes toggles, LLM commit message with debounce, Tab commit box, commit editor tab with undo/redo and no-op save, commit confirmation, NOR/INS modes, model picker target, and push options box.

Dependencies: GP001.

Deliverable boundary: `Git` side panel/dialog, Git panel state and commands, commit editor document integration, model-target extension, focused TUI tests.

User or operator value: a keyboard-first Git workflow inside the TUI backed by daemon state.

Exit conditions: TUI tests cover navigation/group collapse/checkbox toggling/section toggle, commit preview/accept/back-out/blank, commit editor reuse with undo and no-op save, model selection indicator and generation, history/tree toggle, push box, and commit/push requests reaching daemon responses.

Deferred work: editable split diff and canonical command/panel wiring (GP003/GP004).

### Milestone GP003 — Editable split-pane diff viewer

Class: capability.

Objective: extend the editor path with a split diff view whose working-tree side accepts edits and saves through the standard document pipeline; add roll-up and historical read-only browsing wired from the Git panel `d` actions and History view.

Dependencies: GP001, GP002.

Deliverable boundary: split diff component/route/state, daemon diff request wiring, read-only aggregate and commit diff browser, focused tests.

User or operator value: inspect outstanding or historical changes and edit files in place from the diff.

Exit conditions: edits in the diff right pane mark the document dirty and save through the document controller; `d` in Changes/History opens single-file, all-files, and commit diffs; tests cover both editable and read-only paths.

Deferred work: none.

### Milestone GP004 — `/git`, `/panels`, docs, live receipt, closure

Class: capability and polish.

Objective: wire `/git` as a canonical command descriptor and frontend action with common subcommands, register `Git` in the panel manager and docking, update architecture/docs/skills, produce the live tui-test receipt, and close the workstream.

Dependencies: GP002, GP003.

Deliverable boundary: catalog/TUI command, panel manager entry, guard updates, docs/skills/architecture, live receipt, closure records.

User or operator value: canonical keyboard and command access with proven live behavior.

Exit conditions: `/git` bare opens the panel box; subcommands dispatch; `/panels` lists and docks Git; tui-test receipt drives changes/select/commit/editor/diff/history/push; quick verify and guards pass; closure records written.

Deferred work: none.

## 8. Cross-cutting requirements

### Storage and migration

No durable storage migration. Commit-message document is in-memory; latest message retention is daemon-process state.

### Protocol and compatibility

Additive serde variants/optional fields only; existing Git read/diff/revert shapes unchanged.

### Security and authorization

New direct-project descriptors; model-facing Git policy unchanged; human-attested opt-in requires a clean certificate; typed argv/path validation; writer fence settlement; bounded LLM and diff payloads; audit events.

### Concurrency, cancellation, and recovery

Generation-fenced responses drop stale panel loads and stale commit-message generations; writer fence settles `NoEffect`/`Settled`/`Unproven`; diff reads never mutate; push timeouts return typed failure.

### Observability and audit

Git mutations emit existing Git operation audit events; refused requests return typed codes.

### Performance and resource use

Bounded history rows, changed files, diff bytes, staged diff bytes for generation, and generation timeout; debounce prevents request storms while checking files.

### Documentation and operations

Update `architecture/git.md`, `architecture/tui.md`, `architecture/command.md`, matching skills, and user docs for `/git` and the Git panel.

## 9. Verification strategy

Focused unit/integration tests per milestone; static guards (command catalog, frontend action set, editor text authority, Git forbidden patterns, Git consistency consumers, execution ownership, comment/test budgets, generated agents); `scripts/verify.sh quick`; live tui-test receipt under `/Users/davidbowman/projects/screenshots/workorder7/receipts/`.

## 10. Risks and decision points

- Human-attested Git policy scope and credential environment: settled in ADR-0107; if strict HTTPS helper support is required later, a follow-up decision is needed.
- Commit-message document undo across LLM/blank reloads: requires replacing buffer content as an undoable transaction rather than resetting the editor session; tracked in GP002.
- Editor text-authority guard: the diff split and commit editor must not hold text outside `DocumentSnapshot`; tracked in GP002/GP003.

## 11. Completion definition

All four milestones closed with evidence; panel and diff driven live through tui-test; commits and push performed from the panel; `/git` and `/panels` confirmed live; quick verification and guards green; docs updated.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| GP001 | closed 2026-12-20 | `plans/implementation/git-panel-and-diff-viewer/001-daemon-git-panel-model-and-commit-agent.md` | `plans/closure/git-panel-and-diff-viewer/001-status.md` | — |
| GP002 | closed 2026-12-21 | `plans/implementation/git-panel-and-diff-viewer/002-tui-git-panel-and-commit-editor.md` | `plans/closure/git-panel-and-diff-viewer/002-status.md` | — |
| GP003 | closed 2026-12-21 | `plans/implementation/git-panel-and-diff-viewer/003-editable-split-diff-viewer.md` | `plans/closure/git-panel-and-diff-viewer/003-status.md` | — |
| GP004 | closed 2026-12-21 | `plans/implementation/git-panel-and-diff-viewer/004-git-command-panels-wiring-and-receipt.md` | `plans/closure/git-panel-and-diff-viewer/004-status.md` | — |

## Source verification

**2026-12-20** — roadmap drafted against repository baseline `efdf10bdf` after inspecting the protocol, daemon, Git policy, editor/document, panel/dialog, command catalog, and diff modules named in ADR-0107.

**2026-12-20** — GP001 closed at implementation commit `1035dc484` with closure `plans/closure/git-panel-and-diff-viewer/001-status.md`: Changes/History reads and diff sources, human-attested stage/commit/push, built-in `commit` agent and one-shot generation, and `DocumentScope::CommitMessage`; focused tests and `scripts/verify.sh quick` 151 passed / 0 failed; GP002 promoted active.

**2026-12-21** — GP002 closed at implementation commit `a207cf499` with closure `plans/closure/git-panel-and-diff-viewer/002-status.md`: hosted TUI Git panel with Changes/History, collapsible groups, checkbox staging, debounced model-targeted commit-message generation, Tab preview/commit and push overlays, NOR/INS commit box, reusable commit-message editor tab and daemon commit dispatch; focused tests and `scripts/verify.sh quick` 151 passed / 0 failed; GP003 promoted active.

**2026-12-21** — GP003 closed at implementation commit `9b36623a3` with closure `plans/closure/git-panel-and-diff-viewer/003-status.md`: editable split working-tree diff over the editor route with read-only baseline pane and document-pipeline save, read-only aggregate/commit diff browsers in the hosted Diff panel, request-id and editor-generation fencing, Normal-Esc return to the Git panel, per-file patch parsing through `DiffViewer::from_patch`, inline and paired diff rendering, and focused diff/git_panel/dialog/editor tests plus `scripts/verify.sh quick` green; GP004 promoted active.

**2026-12-21** — GP004 closed at implementation commits `7e25c2820`, `7ef325341`, and `fb31517da` with closure `plans/closure/git-panel-and-diff-viewer/004-status.md`: canonical `/git` forms and `FrontendAction::OpenGitPanel`, hosted Git panel overlays and `/panels` docking, docs/architecture/skills, the 25-step isolated live `tui-test` receipt at `/Users/davidbowman/projects/screenshots/workorder7/receipts/gp004-live/`, hosted Diff browser inset, and workspace-only completion scoping. All GP001–GP004 are closed; no push was performed.
