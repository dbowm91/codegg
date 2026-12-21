---
name: git
description: Typed Git operations, risk classification, guarded mutations, and recovery in codegg
version: 1.0.0
tags:
  - git
  - mutations
  - risk
  - recovery
---

# Git Subsystem Guide

Operational guide for changing Git code safely. The full module contract
lives in `architecture/git.md`; this skill covers the ownership boundaries
and invariants that are easy to violate.

## Ownership Map

| Layer | Location | Role |
|-------|----------|------|
| Typed workflow model | `crates/codegg-git/` | `GitOperation` (54 variants), `GitRiskClass` (11 classes), argv parser/renderer, `RepoPath`/`RefName` safety types, credential redaction |
| Read-only git facts | `crates/egggit/` | Structured status/diff/log/blame/refs/worktree/conflict/operation-state reads, including `diff::changed_line_ranges` (bounded changed-line ranges) and `status_v2::rich_repo_status`; canonical subprocess env policy |
| Read executor | `src/git_service.rs` | `GitExecutionService` — maps typed ops to egggit reads and the process boundary |
| Mutations | `src/git_mutations.rs`, `src/git_mutations_ops.rs` | `GitMutationExecutor`, snapshot/delta capture, stage/commit/branch/restore/stash/merge/rebase/cherry-pick/revert/tag ops |
| Contained worktree creation | `src/git_contained_worktree.rs` | The ADR-0048 route: `git worktree add --detach <path> <commit>` followed by `git symbolic-ref HEAD refs/heads/<branch>`, both inside an OS-contained child whose writable grant is the **shared** administration root `<common-gitdir>/worktrees/` (plus the new checkout and the daemon scratch). The child's argv pins `core.hooksPath`, so the repository's own hooks cannot run inside the containment — a defence in depth that does not narrow the grant |
| Network | `src/git_network_ops.rs`, `src/git_network_policy.rs` | Fetch/pull/push/remote/config/reset/clean; env hardening; URL credential redaction |
| Recovery | `src/git_recovery.rs` | `continue_in_progress`, `abort_in_progress_typed`, `skip_in_progress`, `assert_action_matches` |
| Projection | `src/git_mutation_projector.rs` | `project_mutation`, `project_network_mutation`, `project_destructive_mutation`, `project_recovery` |
| Persistence | `src/git_run_store.rs` | `persist_mutation`, `persist_recovery` (argv always sanitized) |
| Human Git panel | `src/core/daemon_reads.rs`, `src/core/daemon_git.rs`, `src/core/daemon_git_commit_message.rs` | Changes/History reads, diff sources, typed human stage/commit/push, one-shot commit-message generation |
| Commit-message document | `src/document_service.rs`, `src/core/daemon_documents.rs` | `DocumentScope::CommitMessage` in-memory virtual `COMMIT_EDITMSG` buffer (see `architecture/document.md`) |

## Hard Rules

1. **`egggit` never mutates.** All mutations live in `src/git_mutations*.rs`
   (+ network/config policy in `src/git_network_policy.rs`). New write paths
   must go through `GitMutationExecutor` with snapshot/delta capture, never
   direct `egggit` or raw `git` spawns.
2. **Single parser truth.** `parse_git_argv` / `render_argv` in `codegg-git`
   are the only argv parser/renderer. No duplicate parsing downstream.
3. **Credentials never leak.** Raw URLs cross into a child only via
   `expose_secret()` at the `render_argv` boundary. `Debug`/`Serialize`/
   `Display` on URL types stay redacted (`RedactedUrl`); persisted argv goes
   through `sanitize_argv_for_run_store`; result text through
   `sanitize_truncate_for_result`.
4. **Destructive ops stay denied by default.** Force-push classifies
   `DestructiveHistory` (`crates/codegg-git/src/operation.rs`), which the command-intent
   classifier turns into capability `DestructiveFileMutation` with default
   `Deny` (`src/command_intent/mod.rs`); `clean -f` classifies
   `DestructiveWorktree` the same way. Only a *broad* clean is refused
  outright — `CleanRequest::is_broad()` (`src/git_network_ops.rs`) is
  `ignored && paths.is_empty()`, rejected at the tool dispatch layer
  (`src/tool/git.rs`). Dangerous `git config` keys are denied by
  `CONFIG_DENIED_KEY_PATTERNS` (`src/git_network_ops.rs`):
  `credential.*`, `http.*`, `url.*`, `core.gitProxy`, `core.sshCommand`,
  `core.sshVariant`. Merge strategies are allowlisted
  (`ALLOWED_MERGE_STRATEGIES` at `src/git_mutations_ops.rs` (`ALLOWED_MERGE_STRATEGIES`)).
5. **Recovery re-reads state.** `assert_action_matches` re-reads operation
   state from disk immediately before acting (TOCTOU defense); mismatch is
   `GitMutationError::StateMismatch`. Recovery is never auto-resolved:
   conflicts surface as typed data, the agent edits + stages, then
   `recover: continue`.
6. **Shell stays shell.** Argv with pipes, redirects, substitution,
   semicolons, or env assignments is NOT rewritten to the Git backend
   (`ActualBackend::RawShell`).
7. **Tool Programs get reads only.** Programs cannot call the multiplexed
   `git` tool (`DirectOnly`); the hidden `ProgrammaticOnly` `git_read`
   adapter exposes `status`/`diff`/`log`/`branches` with a 64 KiB cap.
8. **Timeout cleanup is process-group scoped.** Unix children that may be
   killed as a tree must become their own process-group leaders before spawn;
   otherwise `getpgid(child)` can identify the caller's group and cleanup can
   kill the caller.
9. **Uncommitted-change highlighting is a daemon read, not a client diff.**
   `egggit::diff::changed_line_ranges` parses bounded unified-diff hunks and
   untracked prefix line counts for `GitReadOperationDto::WorkspaceChanges`;
   `CoreDaemon::workspace_change_facts` resolves the workspace binding and
   returns workspace-relative paths and inclusive line ranges only (no patch
   text, no absolute path). Clients never call `egggit` or compute a diff for
   highlighting; bounds are `MAX_GIT_CHANGED_LINE_RANGES_PER_FILE` (256) and
   `MAX_GIT_CHANGED_LINE_RANGES` (4096), and truncation is reported honestly.
10. **Human-attested Git is an explicit daemon opt-in.** `GitEnvPolicy::with_human_attested`
    (`crates/egggit/src/process.rs`) defaults off; `GitEnvPolicy::default()` remains the
    model-facing contract and still refuses `add`, index-only `restore`, and `push`.
    The opt-in discharges only certified `add` (non-dash paths), exact
    `restore --staged -- <paths>`, and typed non-force, non-delete `push` with
    capabilities `[RemoteHelper, Network, Credential]`, and only when
    `capabilities_for_report` is empty; a truncated inspection refuses. Handlers
    `handle_git_stage`, `handle_git_commit`, and `handle_git_push`
    (`src/core/daemon_git.rs`) resolve the checkout from the durable binding, validate
    every path as `RepoPath`, take and settle the session writer fence, and emit the
    `git_operation` audit. `DocumentScope::CommitMessage` accepts only virtual
    `COMMIT_EDITMSG` and never reads or writes disk or publishes to LSP.

11. **TUI `/git` is only a panel entry point.** `/git`,
    `/git changes|history|diff|stage|unstage|commit|push`, and `/panels` open
    or focus the Git panel; `dispatch_git` calls the panel's existing daemon
    requests and confirmation overlays and never runs `git` or mutates in the
    frontend.

## Static Guards

```bash
python3 scripts/check_git_forbidden_patterns.py  # secret boundary + policy drift
```

Run after touching any git file. It enforces `expose_secret()` discipline
and rejects duplicate env-policy copies (`ALLOWED_ENV_VARS` /
`GitEnvPolicy` live canonically in `egggit::process`).

## Testing

```bash
cargo test -p codegg-git          # parser, operation, risk, path, render
cargo test -p egggit              # structured reads, operation state, conflicts
cargo test -p codegg git_service  # read executor
cargo test -p codegg git_mutations
cargo test -p codegg git_network
cargo test -p codegg git_recovery
cargo test --test command_git -- git_mutations_integration
cargo test --test command_git -- git_network_integration
cargo test --test command_git -- git_recovery_integration
```

The root package's integration tests are **families** — one cargo executable
per subject area, under `tests/<family>/`. `cargo test --test <member>` names
no target, selects zero tests, and still exits 0, so it is a silent no-op.
The git members live in the `command_git` family: the correct form is
`cargo test --test command_git -- <member>`. A test's full path is
`family::member::test_name`, which is what `--exact` matches against.

## See Also

- `architecture/git.md` — authoritative contract
- `.opencode/skills/scheduler/SKILL.md` — git domains are deferred-domain
  executors in `docs/execution-ownership.toml`, not scheduler executors yet
- `.opencode/skills/human-shell/SKILL.md` — `!`/`!!` shell boundary (raw
  shell is not the typed git path)

## Source verification

Earlier verified 2026-12-03 against d32161e877160c6a23bec09c594b911a6fd8b848; checked 2026-12-18 the workspace-change read path against `crates/egggit/src/diff.rs::{changed_line_ranges,ChangedLinesSummary,ChangedFileLines,LineRange}`, `crates/egggit/src/status_v2.rs::rich_repo_status`, `crates/codegg-protocol/src/git.rs::{GitReadOperationDto::WorkspaceChanges,GitWorkspaceChangesDto,GitWorkspaceChangedFileDto,GitLineRangeDto,MAX_GIT_CHANGED_LINE_RANGES_PER_FILE,MAX_GIT_CHANGED_LINE_RANGES}`, and `src/core/daemon_reads.rs::{CoreDaemon::workspace_change_facts,CoreDaemon::resolve_workspace_git_root}`. Checked 2026-12-20 the human Git panel contract against `crates/codegg-protocol/src/git.rs::{GitChangesDto,GitHistoryDto,GitDiffRequestDto,GitCommitMessageOutcome,validate_git_commit_oid,COMMIT_MESSAGE_VIRTUAL_PATH}`, `crates/egggit/src/process.rs::{GitEnvPolicy::with_human_attested,ensure_trusted_git_request,human_attested_shape,capabilities_for_report}`, `src/git_mutations.rs`, `src/core/daemon_git.rs::{handle_git_diff,handle_git_stage,handle_git_commit,handle_git_push,human_executor}`, `src/core/daemon_reads.rs::{changes_facts,history_facts}`, `src/core/daemon_git_commit_message.rs::{handle_git_commit_message_generate,resolve_commit_message_model}`, `crates/codegg-protocol/src/document.rs::{DocumentScope::CommitMessage,validate_commit_message_filename}`, `src/document_service.rs::open_in_memory`, and `src/core/daemon_documents.rs::open_commit_message`. Checked 2026-12-21 for `/git` and `/panels` against `crates/codegg-core/src/command_catalog.rs` (`/git`), `crates/codegg-core/src/frontend_action.rs::FrontendAction::OpenGitPanel`, `crates/codegg-tui/src/commands/git_panel.rs::dispatch_git`, `crates/codegg-tui/src/app/state/git_panel.rs::GitPanelOverlay`, and `crates/codegg-tui/src/commands/panels.rs::open_panel_box`.
