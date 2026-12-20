# Git Panel and Diff Viewer Milestone GP001 — Daemon Git Panel Model, Human Mutations, Commit Agent, and Commit Document

Status: closed (implemented) — closure `plans/closure/git-panel-and-diff-viewer/001-status.md`; implementation commit `1035dc484`

Repository baseline: `efdf10bdf` on `feat/auto-20261217-8ab62ae2` (2026-12-20)

Source roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp001--daemon-git-panel-model-human-mutations-commit-agent-commit-document`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Primary class: capability

## 1. Objective

Deliver the daemon-owned contract for the human Git panel: Changes/History reads, diff sources (working tree, staged, commit), human stage/commit/push requests with the explicit human-attested policy, the built-in `commit` agent and one-shot commit-message generation request, and the in-memory commit-message document scope.

## 2. Why this milestone is ready

- ADR-0107 settles the ownership boundary and the human-attested policy opt-in; no unresolved owner decision blocks the work.
- `egggit::status_v2::rich_repo_status`, `egggit::log::log_commits`, and the existing diff helpers already provide the read facts.
- The Git mutation executor, operation renderer, writer fence pattern (`handle_git_revert`), and one-shot inline generation pattern (`daemon_editor_inline.rs`) already establish the shapes to extend.

## 3. Current implementation evidence

- `crates/codegg-protocol/src/git.rs` has `GitReadOperationDto::{Status,Diff,Branches,WorkspaceChanges}`, `GitReadResultDto`, `GitDiffRequestDto { project_id, workspace_id, session_id, path }`, and `GitRevertRequestDto`.
- `src/core/daemon_git.rs` serves `GitDiff` and `GitRevert`; `src/core/daemon_reads.rs` serves `handle_git_request` and `workspace_change_facts`; `src/core/daemon_family.rs` and `src/core/daemon.rs::project_for_request` list Git requests.
- `crates/egggit/src/process.rs` owns `GitEnvPolicy` (`admit_certified_staging` off by default), `classify_git_request`, and `ensure_trusted_git_request`; `src/git_mutations.rs` routes `Add` to private-index publication and refuses without a publisher.
- `crates/codegg-protocol/src/document.rs` defines `DocumentScope::{Workspace,GlobalAgent,ProjectAgent}`; `src/core/daemon_documents.rs` handles document requests; `src/document_service.rs` owns the in-memory document store.
- `assets/agents/` and `scripts/generate_builtin_agents.py` own built-in agents and generated Rust; `src/agent/definition.rs` owns `AgentRuntimeKind`.

## 4. Invariants that must not regress

- Model-facing `GitEnvPolicy::default()` behavior and `tests/command_git/git_index_publication.inc` refusals.
- No shell interpolation; every Git argv rendered by `codegg-git` or validated fixed argv.
- Checkout resolved from durable project/workspace binding; every path validated with `RepoPath` (reject absolute, `..`, NUL, outside checkout).
- Existing Git read/diff/revert protocol shapes and JSON round trips.
- TUI text authority guard and daemon document authority.
- `scripts/check_git_forbidden_patterns.py` and `scripts/check_git_consistency_consumers.py`.

## 5. Scope

### In scope

- `GitReadOperationDto::{Changes,History}` and result DTOs with bounds/consistency.
- `GitDiffRequestDto` additive source fields and daemon support for working tree, staged, commit aggregate/per-file.
- `CoreRequest::{GitStage,GitCommit,GitPush,GitCommitMessageGenerate}` plus responses and authorization/policy/routing.
- Explicit human-attested `GitEnvPolicy` opt-in for certified index operations and typed push, with tests proving default refusal remains.
- `assets/agents/commit.toml` plus prompt asset, `AgentRuntimeKind::Commit`, generated built-ins; generation handler with model precedence.
- `DocumentScope::CommitMessage` daemon in-memory document lifecycle (open/create/change/snapshot/save/reload/close), retained latest message.
- Focused protocol/daemon/policy/document/agent tests.

### Explicitly out of scope

- TUI rendering, commands, panel/diff UI.
- Contained remote Git backend, force-push/delete flows, remote nodes.
- Storage migrations.

## 6. Required production changes

### Core/domain

- Extend protocol DTOs in `crates/codegg-protocol/src/git.rs`, `core.rs`, `document.rs`; keep serde names snake_case and additive defaults.
- Add request descriptors in `crates/codegg-core/src/authorization/policy.rs`; update `daemon_family.rs`, `daemon.rs` project extraction, and any exhaustive matches (workspace view, command docs, protocol tests).
- Add `GitEnvPolicy` human-attested opt-in (new constructor/field) that discharges only certified index shapes (`add`, index-only unstage) and typed `push` with network env restoration; keep `classify_git_request` argv-only and default test contracts untouched.

### Protocol and DTOs

- `GitChangesDto` (branch/head/detached/upstream/ahead/behind, tracked rows with path/kind/staged/unstaged/conflicted/old_path, untracked rows, counts, truncated, consistency), `GitHistoryDto { commits: Vec<GitCommitDto>, total, truncated, consistency }`.
- `GitDiffRequestDto` gains optional `commit` and `staged` with defaults; commit OID strictly hex-validated.
- `GitStageRequestDto { project_id, workspace_id, session_id: Option<String>, paths: Vec<String>, stage: bool }`; `GitCommitRequestDto { project_id, workspace_id, session_id: Option<String>, message: String, paths: Option<Vec<String>>, amend: bool, allow_empty: bool }`; `GitPushRequestDto { project_id, workspace_id, session_id: Option<String>, remote: Option<String>, branch: Option<String>, set_upstream: bool, tags: bool, force_with_lease: bool }`; results carry typed outcome fields.
- `GitCommitMessageGenerateRequestDto { project_id, workspace_id, session_id: Option<String>, model: Option<String>, reasoning: Option<ReasoningOverride>, fallback_model: Option<String>, fallback_reasoning: Option<ReasoningOverride> }` and outcome `Generated { text, model, reasoning: Option<String> } | Refused { code }`.

### Runtime and concurrency

- Git handlers resolve the workspace-bound checkout when `workspace_id` is provided (refuse mismatch/unknown), validate paths, acquire/settle the session writer fence for stage/commit, and map errors to typed codes (`git_stage_failed`, `git_commit_failed`, `git_push_failed`, `git_*_unavailable`, etc.).
- Generation reads staged diff bounded (e.g. 64 KiB with truncation marker), resolves model precedence, uses provider machinery with timeout and max tokens, and never creates a turn.
- Commit document keeps one in-memory document per daemon/workspace key with revision counter; `save` returns current state without disk writes; reload returns same content; close detaches without discarding retained message.

### Frontend or operator surface

- None in this milestone beyond generated agent assets.

### Security and authorization

- `GitStage`/`GitCommit`/`GitPush` to `GitWrite` direct-project; `GitCommitMessageGenerate` to `GitRead` direct-project (or matching minimal capability).
- Human-attested policy requires clean certificate; refuses truncated inspection; no force/delete push; audit events emitted.

### Documentation and static guards

- Update `architecture/git.md` and `architecture/session.md`/`storage.md` document-scope contract plus `git` skill; run generated-agent check; update guards if a new spawn owner is introduced (none intended: reuse `GitMutationExecutor` and existing spawn owners).

## 7. Ordered work packages

### Work package A — Protocol and authorization

Intent: define all new DTOs/requests/responses and descriptors.

Required changes: protocol files, policy descriptors, routing tables, protocol serde tests.

Acceptance evidence: cargo test for protocol Git/Document modules and authorization policy tests.

### Work package B — Daemon reads and diff sources

Intent: serve Changes/History and extend GitDiff.

Required changes: `daemon_reads.rs`, `daemon_git.rs`, helper reuse, bounds and consistency tests.

Acceptance evidence: unit tests over temporary Git repositories covering dirty/untracked/branch/ahead/history/truncation/staged/commit diffs/root commit/binary/path escape.

### Work package C — Human-attested Git policy and mutations

Intent: stage/unstage/commit/push from daemon with explicit policy.

Required changes: `egggit::process` opt-in, `git_mutations` support if needed, `daemon_git.rs` handlers and writer fence reuse, audit emission, focused policy and mutation tests.

Acceptance evidence: default policy still refuses; human-attested stage/unstage/commit/push succeed on a temporary repo with a local bare remote; path escape and missing-certificate refusals; fence settlement tests where feasible.

### Work package D — Commit agent and generation

Intent: built-in `commit` agent plus generation request.

Required changes: asset, prompt, generator list, runtime kind, daemon handler/model precedence, registered generation test with fake provider if available or unit precedence tests.

Acceptance evidence: generated assets check passes; agent registry tests; generation precedence and refusal tests.

### Work package E — Commit-message document scope

Intent: in-memory document lifecycle.

Required changes: `DocumentScope::CommitMessage`, daemon document handler arms, document service support or dedicated store, tests for open/create/change/save no-op/reload/close/retention.

Acceptance evidence: document protocol/service/daemon tests and text-authority guard.

## 8. Failure, cancellation, restart, and contention semantics

- Stage/commit mutation failure leaves writer fence `Unproven` when the effect cannot be determined; typed error returned.
- Push timeout or network failure maps to typed failure with sanitized stderr summary; no ref change claimed on failure.
- Generation failures return `Refused`/no text; stale generations are filtered by the frontend.
- Commit document has no disk state; daemon restart starts blank (frontend can re-seed from last known message if needed).

## 9. Compatibility and migration

Additive serde only. Existing tests unchanged except exhaustive matches updated. No schema migration.

## 10. Required tests

### Focused unit tests

Protocol serde round trips; policy certificate/default refusal tests; DTO mapping; document scope tests.

### Integration tests

Daemon handler tests with temporary repositories: changes/history/diff, stage+commit, push to local bare remote, path escape, commit document lifecycle.

### Restart and recovery tests

Commit document restart semantics; writer fence unproven path if harness supports it.

### Contention and cancellation tests

Stale diff/panel reads are frontend-fenced; commit document revision conflicts follow existing document conflict behavior.

### Security and negative tests

Model-facing policy refusals stay; human-attested refuses unclean certificate, escaping paths, invalid OIDs, force push; bounded output/diff.

### Migration and compatibility tests

Old `GitDiffRequestDto` JSON decodes with defaults; old `DocumentScope` JSON still decodes.

## 11. Required verification commands

```bash
cargo test -p codegg-protocol git
cargo test -p codegg-protocol document
cargo test -p codegg --lib git_mutations
cargo test -p codegg --lib daemon_git
cargo test -p codegg --lib document
cargo test --test git_mutations_integration -- git_mutations_integration
python3 scripts/generate_builtin_agents.py --check
python3 scripts/check_tui_editor_text_authority.py
cargo fmt --all -- --check
```

## 12. Documentation updates

- `architecture/git.md` (human-attested policy, new requests, read model)
- `architecture/session.md` / `architecture/storage.md` (commit-message document scope)
- `.opencode/skills/git/SKILL.md`
- `docs/tui.md` user-facing Git panel notes where applicable

## 13. Acceptance criteria

- Daemon serves Changes/History and diff sources with bounded, consistent DTOs.
- Stage, unstage, commit, and push succeed via typed human requests on a repository with a local remote; default model policy still refuses.
- Commit-message generation honors panel > agent config > session fallback > default and returns actual model/reasoning.
- Commit-message document supports standard editor lifecycle with no-op save and retention.

## 14. Stop conditions

Report instead of improvising if the human-attested policy cannot be added without weakening a model-facing test/guard, if a new process spawn owner is required, or if provider one-shot generation requires a contract not present in `daemon_editor_inline.rs`.

## 15. Closure evidence required

Focused test results, policy refusal proofs, document lifecycle evidence, generated-asset check, guard results.

## 16. Handoff notes

Existing baseline failures in `codegg-tui --lib async_cmd_tests` are unrelated; do not run `scripts/verify.sh full`.
