# ADR-0107: Daemon-Owned Human Git Panel, Commit Message Agent, and Editable Split Diff

Status: accepted

Date: 2026-12-20

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`

Affected subsystem roadmaps:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md`

## Context

Workorder 7 requires a keyboard-first human Git panel and an editable split-pane diff viewer in the TUI, wired through `/panels` and `/git`. The repository already has a daemon-owned Git read model (`GitReadOperationDto::{Status,Diff,Branches,WorkspaceChanges}`), a typed daemon revert/diff route (`src/core/daemon_git.rs`), a typed Git mutation executor and network adapter (`src/git_mutations.rs`, `src/git_mutations_ops.rs`, `src/git_network_ops.rs`), a hosted side-panel/dialog infrastructure, and an inline one-shot LLM generation precedent (`src/core/daemon_editor_inline.rs`, ADR-0066).

Nobody owns the human Git workflow yet: there is no Changes or History read DTO, no daemon request for staging, committing, or pushing from a human surface, no commit-message agent, no temporary commit-message editor, and no no-op save path suited to a non-file editor tab. The typed mutation policy deliberately refuses model-facing staging (`add` requires the contained publisher), index reset, and network operations (`push` requires the contained remote backend defined by ADR-0044, which is still absent). Those refusals are correct for model-driven tool calls and must not be weakened by a human UI.

The TUI also cannot perform Git itself: business logic belongs in the daemon so other frontends can reuse it, and the TUI holds no local filesystem authority. Any new frontend surface therefore needs a daemon contract first.

## Decision drivers

1. Business logic and Git execution stay in the daemon; the TUI only presents daemon-owned facts and dispatches typed requests.
2. The model-facing Git refusal contract (default `GitEnvPolicy`, private-index publication for model staging, no contained remote backend) stays unchanged; widening it must be explicit, narrow, and recorded.
3. Human Git actions in the panel are at least as constrained as the human shell that already permits `!git add`, `!git commit`, and `!git push` under the operator sandbox profile and `GitWrite` capability: typed argv, no shell interpolation, path validation against the daemon-bound checkout, certificate check, writer fence where the worktree or index changes, and audit.
4. Commit messages are a one-shot LLM generation like session titles and inline assist: no session turn, no tools, bounded output, with a built-in `commit` agent that carries an editable default prompt and model configuration.
5. The commit-message editor is the standard text editor over a daemon-owned in-memory document, so undo/redo, keymaps, VIM/Helix modes, and tab behavior come from one implementation.
6. The diff viewer is an extension of the existing editor: the working-tree side is a live editable document, the baseline side is daemon-provided content, and historical/aggregate diffs are read-only.
7. Every new panel and command is registered canonically so `/panels`, `/git`, docking, focus, help, and the static guards agree.

## Considered options

### Option A — Frontend-side Git execution (spawn or raw reads in the TUI)

Benefits: no protocol or daemon changes. Costs: violates daemon business-logic ownership, duplicates Git logic per frontend, gives the TUI process-spawn and filesystem authority it deliberately lacks, and bypasses Git policy, writer fencing, and audit. Rejected.

### Option B — Reuse the model-facing executor unchanged

Benefits: no policy change. Costs: `git add` routes to the private-index publisher that requires Linux containment and is not available on macOS; `git push` always returns `BackendUnavailable` because ADR-0044 has no backend; `unstage` hits the destructive-reset refusal. The acceptance criterion that commits and push work from the panel driving the TUI cannot be met, even though the human shell can already run the same commands. Rejected.

### Option C — Daemon-owned human Git contract with an explicit human-attested executor policy (selected)

The daemon gains typed human requests (`GitStage`, `GitCommit`, `GitPush`, `GitCommitMessageGenerate`) plus extended reads (`Changes`, `History`) and diff sources (working tree, staged, commit). Model-facing tools keep the default `GitEnvPolicy`. A new explicit opt-in on `GitEnvPolicy` — scoped by ADR and named for human-attested panel operation — discharges only the narrow typed shapes the panel renders: certified index staging (`add`), certified index-only unstage (`restore --staged` with paths), and typed `push` with the operator network environment. The certificate (no capability-bearing repository configuration surface, no truncated inspection) must hold for every index-touching shape; a caller-supplied `-c`, `--git-dir`, `--work-tree`, or `-C` remains refused before inspection; force-push and delete remain gated away from ordinary panel pushes. The daemon resolves the checkout from its durable binding (`workspace_id` when supplied, never an arbitrary path), validates every path with `RepoPath`, takes the existing session writer fence for index/commit mutations, and emits audit events.

Benefits: one daemon contract for every frontend; the human panel works on macOS and Linux; model-facing tests and refusals stay exactly as pinned; the widening is small, typed, certified, fenced, and auditable. Costs: a new opt-in flag on the shared Git policy and new protocol/authorization surface; credential-helper flows for HTTPS push are limited to what the hardened environment allows (SSH agent and environment-provided credentials work; global credential helpers stay disabled unless a later decision widens that).

### Option D — Route panel Git operations through the daemon human-shell runner

Benefits: reuses the existing sandboxed shell and user credentials. Costs: requires building shell command strings from paths (quoting hazard), conflates panel Git actions with `!` shell history, and gives up the typed snapshot/delta mutation model and writer fence. Rejected.

## Decision

Adopt Option C.

1. **Read model.** `GitReadOperationDto` gains `Changes` and `History`. `Changes` returns the daemon-bound workspace branch/HEAD/upstream/ahead/behind, tracked entries (staged/unstaged/conflict flags, change kind, path), untracked entries, aggregate counts, truncation, and read consistency, built from `egggit::status_v2::rich_repo_status`. `History` returns bounded `GitCommitDto` rows from `egggit::log::log_commits`. Both resolve the checkout through the daemon durable project/workspace binding.

2. **Diff sources.** `GitDiffRequestDto` additively gains an optional commit OID and a staged flag. The existing working-tree semantics stay the default. Commit diffs read the commit tree against its parent (or the empty tree for a root commit) through the typed read route and return bounded per-file patches plus per-file old/new text where requested. Aggregate reads stay bounded by the existing file/byte caps and report truncation.

3. **Human Git mutations.** New `CoreRequest` variants: `GitStage` (stage or unstage validated paths with the certified human-attested policy), `GitCommit` (message, amend/allow-empty flags, staged-only or stage-selected-paths selection), and `GitPush` (remote, branch, set-upstream, tags, and force-with-lease only; unconditional force and delete are refused). They resolve the checkout from the durable binding, validate argv/paths, take the session writer fence when the session has a run, execute typed `GitOperation`s through `GitMutationExecutor` with the human-attested policy, and return typed results or typed refusals. Model-facing Git tools are unchanged.

4. **Commit agent.** A built-in `commit` agent (`assets/agents/commit.toml` with prompt file and `runtime_kind = 'commit'`) owns the default commit-message prompt and optional model configuration; existing agent overlay resolution lets a user or project override it. `GitCommitMessageGenerate` is a one-shot daemon request that reads the staged diff itself (bounded), resolves the model in this order — panel-selected model/reasoning, then the resolved `commit` agent model, then the caller session model fallback, then daemon default — and returns `Generated { text, model, reasoning }` or `Refused { code }`. It never creates a session turn or tool call.

5. **Commit-message document.** `DocumentScope` gains `CommitMessage`, a daemon-owned in-memory document at the virtual path `COMMIT_EDITMSG`. It is opened/created through the existing document requests, supports open/change/snapshot/close with full revision semantics, and treats save/reload as verified no-ops that never touch disk. The daemon retains the latest message after the tab closes so a later commit uses the last editor content. The TUI edits it with the standard editor tab and undo stack; loading an LLM message or a blank message through the panel replaces the buffer as an undoable edit without creating a second tab.

6. **Editable split diff.** The working-tree file diff is rendered as a split view: left pane is the daemon-provided baseline (HEAD or staged/index content) read-only; right pane is the live editable document of the target file using the standard editor widget, document controller, undo stack, and save path. Aggregate diffs and historical commit diffs are read-only: a file list/commit detail view shows bounded per-file patches and opens a read-only split/unified view. The Git panel opens these through the daemon diff route.

7. **TUI surface.** A hosted `Git` side panel and matching dialog provide Changes and History views, collapsible tracked/untracked groups borrowing `/files` mechanics, `j`/`k`/arrow navigation, per-file and section checkboxes toggled with `Enter`, `d` diff (file or all), `c` changes, `h` history, `t` tree toggle, `p` push options, `m` model picker targeted at commit messages, `Tab` commit preview box, `c` commit confirmation box, and NOR/INS modes for the commit message box. `/git` is a canonical command-catalog descriptor with common subcommands; bare `/git` opens the panel box. `Git` joins `SidePanelId::ALL` so `/panels` and docking work canonically.

8. **Authorization and audit.** New requests receive direct-project capability descriptors (`GitWrite` for stage/commit/push, `GitRead` for commit-message generation) matching the existing Git family; the family/project routing tables list them. Human Git mutations emit the existing Git operation audit events and file-mutation authority where applicable.

## Consequences

### Positive

- The TUI becomes a usable Git client for inspect, stage, commit, and push without acquiring any local process or filesystem authority.
- Model-facing safety contracts stay pinned; the only policy widening is an explicit human-attested opt-in that is certificate-gated and typed.
- Commit-message generation is reusable by future frontends through one daemon request and one customizable built-in agent.
- The commit-message editor and diff right pane reuse the existing editor, document, undo, keymap, and VIM/Helix infrastructure.

### Negative

- Protocol, authorization, and command-catalog tables grow; every exhaustive match over `GitReadOperationDto`, `CoreRequest`, `DocumentScope`, `SidePanelId`, `DialogType`, and `Dialog` must be updated.
- HTTPS push relying on a global credential helper will fail under the hardened environment; SSH agent and environment-provided credentials are supported. A future decision may extend the human-attested environment profile.
- The split diff adds a route/state that must keep the editor text-authority guard and diff bounds satisfied.

### Neutral or deferred

- Graph rendering of history (`t`) is a textual/ASCII graph over the same bounded commit rows; richer lane algorithms are deferred.
- PR creation from the push box uses a typed push-and-command path only where available; the box primary accepted behavior is push options (normal, set upstream, force-with-lease).
- Remote-node workspaces and contained remote Git (ADR-0044) remain out of scope; a workspace that cannot resolve locally returns a typed refusal.

## Compatibility and migration

All protocol additions are additive serde variants/fields with defaults, so older peers decode existing shapes unchanged; no storage migration is required. `DocumentScope::CommitMessage` is a new serde variant not persisted to disk. New command-catalog and frontend-action entries keep the catalog/frontend bijection guards green. Existing `/review-change patch` and `/revert` behavior is unchanged.

## Security and reliability implications

The human-attested policy opt-in is never enabled for model tool registries. Index-touching shapes require a clean configuration-surface certificate (same detector as certified staging; truncated inspection refuses). Paths are validated with `RepoPath`; argv is rendered by the typed `codegg-git` renderer with no shell. Stage/commit take the session writer fence when a run exists and settle it with the observed outcome; ambiguous failures are reported, never reported as success. LLM generation is bounded (diff bytes, output tokens, timeout) and failures return typed refusals without touching the repository. Diff reads are bounded and report truncation. The push route refuses force/delete from ordinary panel options.

## Verification

Focused daemon/protocol tests for Changes/History DTOs, diff sources and bounds, human stage/commit/push (including refusal without certificate and path escape refusal), commit-message generation precedence/refusal, and commit-message document lifecycle; TUI unit tests for panel navigation/checkboxes/commit box/editor tab/models target/history/tree; diff viewer tests; `/git` and `/panels` catalog/registry tests; live tui-test receipt driving the TUI from Git panel through edit/commit/push and diff views; `scripts/verify.sh quick` green; static guards for command catalog, frontend actions, editor text authority, execution ownership, Git forbidden patterns, and Git consistency consumers.

## Acceptance record

Accepted by the repository owner on 2026-12-20 under the workorder 7 directive after review of the draft against the repository baseline. No unresolved decision remained: the human-attested policy scope and the commit-message model precedence are settled by this ADR and the four implementation plans. Acceptance authorizes GP001 through GP004 only.

## Supersession

None.

## Source verification

**2026-12-20** — inspected `crates/codegg-protocol/src/git.rs`, `crates/codegg-protocol/src/core.rs`, `src/core/daemon_git.rs`, `src/core/daemon_reads.rs`, `src/git_mutations.rs`, `src/git_mutations_ops.rs`, `src/git_network_ops.rs`, `src/git_publication/{mod,publisher,staging}.rs`, `crates/egggit/src/process.rs`, `crates/egggit/src/status_v2.rs`, `crates/egggit/src/log.rs`, `src/core/daemon_documents.rs`, `src/document_service.rs`, `crates/codegg-tui/src/panels/mod.rs`, `crates/codegg-tui/src/dialog_map.rs`, `crates/codegg-tui/src/commands/diff.rs`, `crates/codegg-tui/src/components/diff.rs`, and `src/agent/title.rs` at baseline `efdf10bdf`.
