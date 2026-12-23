# Git Panel and Diff Viewer Milestone GP001 — Closure Status

Status: **closed** (2026-12-20)

Source implementation plan:

- `plans/implementation/git-panel-and-diff-viewer/001-daemon-git-panel-model-and-commit-agent.md`

Source subsystem roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp001--daemon-git-panel-model-human-mutations-commit-agent-commit-document`

Applicable ADR:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Repository baseline reviewed: `efdf10bdf` on `feat/auto-20261217-8ab62ae2`

Implementation commit:

- `1035dc484` — implement GP001 daemon Git panel model, human-attested mutations, commit agent, commit-message document, docs, guards and banked budgets

## 1. Executive finding

GP001 is complete. The daemon serves bounded Changes/History reads and working-tree/staged/commit diff sources, accepts typed human stage/unstage/commit/push requests under an explicit `GitEnvPolicy::with_human_attested()` opt-in that leaves the model-facing default refusals unchanged, owns a built-in `commit` agent with one-shot staged-diff commit-message generation and documented model precedence, and hosts an in-memory `DocumentScope::CommitMessage` at virtual `COMMIT_EDITMSG` whose save/reload are no-ops and whose latest text survives close. Focused protocol, policy, agent, document, daemon and integration tests pass; generated-agent, text-authority, writer-disposition, execution-ownership, Git-pattern, Git-consistency, agent-roster, agent-identity, comment, skill and test-portfolio guards pass; `scripts/verify.sh quick` is 151 passed / 0 failed; formatting is clean. No TUI presentation was added in this milestone.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Changes/History read model with bounds and consistency | `crates/codegg-protocol/src/git.rs` (`GitChangesDto`, `GitChangeRowDto`, `GitHistoryDto`, `GitCommitDto`); `src/core/daemon_reads.rs::{handle_git_request,changes_facts,history_facts}`; `panel_changes_and_history_report_bound_workspace_state_with_bounds` | pass | Resolves checkout from durable project/workspace binding; reports truncation and read consistency. |
| Diff sources: working tree, staged, commit, aggregate/per-file bounds | `GitDiffRequestDto::{commit,staged}`; `validate_git_commit_oid`; `src/core/daemon_git.rs::handle_git_diff`; `panel_diff_sources_cover_staged_commit_and_refusals`; `git_diff_request_defaults_keep_older_clients_working` | pass | Invalid OID, staged+commit, escape path, and unavailable source refuse with typed codes; old JSON defaults decode. |
| Human stage/unstage/commit/push with writer fence and audit | `CoreRequest::{GitStage,GitCommit,GitPush}`; `handle_git_stage`, `handle_git_commit`, `handle_git_push`; `human_executor`; `human_git_stage_commit_and_push_work_under_human_attested_policy`; `audit_instrumentation` coverage | pass | Stage/unstage via `add`/`restore --staged`; commit optional path staging then `commit`; push refuses force/delete; local bare remote push succeeds. |
| Human-attested policy is opt-in; default refusals unchanged | `crates/egggit/src/process.rs::{GitEnvPolicy::with_human_attested,admit_human_attested,ensure_trusted_git_request,human_attested_shape,capabilities_for_report}`; `src/git_mutations.rs` Add routing; existing `git_mutations_integration` 12/12 | pass | Clean certificate required; truncated inspection refuses; only certified index shapes and typed non-force push discharged. |
| Built-in `commit` agent and generated assets | `assets/agents/commit.toml`, `assets/prompts/agents/commit.md`, `AgentRuntimeKind::Commit`; `generate_builtin_agents.py --check` (11 agents); `agent::definition` 77/77; `agent::prompt` 32/32; roster and identity guards | pass | Role `commit_message_writer` has role/output contract arms; hidden, non-selectable, non-spawnable, non-default. |
| One-shot generation with model precedence and bounded output | `src/core/daemon_git_commit_message.rs::{handle_git_commit_message_generate,resolve_commit_message_model}`; `daemon_git_commit_message` 5/5; `commit_message_generation_refuses_without_staged_changes` | pass | Panel > commit agent > caller fallback > daemon config; 64 KiB diff, 8 KiB / 512 tokens, 60s timeout; typed `Refused` codes. |
| Commit-message document lifecycle and retention | `DocumentScope::CommitMessage`; `DocumentService::open_in_memory`; `CoreDaemon::open_commit_message`; `commit_message_document_is_in_memory_and_retained_across_close`; protocol document tests 15/15; root document tests 41/41 | pass | Only virtual `COMMIT_EDITMSG`; save/reload no-ops; delete refused; never writes disk or LSP; survives close; blank after restart. |
| Authorization and audit wiring | `crates/codegg-core/src/authorization/policy.rs` (`git_stage`, `git_commit`, `git_push` GitWrite; `git_commit_message_generate` GitRead); `authorization::policy` 6/6; `audit_instrumentation` 18/18 | pass | Direct-project descriptors; human mutations emit executor `git_operation` audit events. |
| Documentation and guards | `architecture/git.md`, `architecture/document.md`, `.opencode/skills/git/SKILL.md`; quick gate 151/151 | pass | Dated Source verification added; comment/skill/test-portfolio budgets banked via sanctioned scripts. |

## 3. Production implementation evidence

- **Protocol:** additive Git DTOs/requests/responses in `crates/codegg-protocol/src/git.rs` and `core.rs`, `DocumentScope::CommitMessage` in `document.rs`. Existing `GitDiffRequestDto` JSON decodes with defaults.
- **Git policy:** `GitEnvPolicy` gains default-off `admit_human_attested` and `with_human_attested()`; certified staging helper remains the single certificate path; network human push restores `NETWORK_ALLOWED_ENV_VARS` then re-strips `ALWAYS_STRIPPED_ENV_VARS`; `Add` routes to the private-index publisher unless the executor is human-attested.
- **Daemon:** Changes/History and diff source handlers in `daemon_reads.rs`/`daemon_git.rs`, human mutation handlers with `RepoPath` validation and writer-fence settlement, one-shot generation in `daemon_git_commit_message.rs`, and commit scope handlers in `daemon_documents.rs` with in-memory document support in `document_service.rs`.
- **Agent assets:** `assets/agents/commit.toml` plus prompt, generated builtins, runtime kind, and prompt contract arms; generator updated for the new runtime kind.
- **No storage migration, no new spawn owner, no schema change.** `docs/tui.md` has no GP001 update because no user-facing TUI surface landed; user-facing Git panel documentation lands with GP002/GP004.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-protocol git                                   # 10 passed
cargo test -p codegg-protocol document                              # 15 passed
cargo test -p codegg --lib git_mutations                            # 18 passed
cargo test -p codegg --lib daemon_git                               # 8 passed
cargo test -p codegg --lib document                                 # 41 passed
cargo test --test command_git -- git_mutations_integration          # 12 passed
cargo test -p codegg --lib panel_                                   # 10 passed
cargo test -p codegg --lib human_git_stage_commit_and_push          # 1 passed
cargo test -p codegg --lib commit_message_                          # 2 passed
cargo test -p codegg --lib daemon_git_commit_message                # 5 passed
cargo test -p codegg --lib agent::definition                        # 77 passed
cargo test -p codegg --lib agent::prompt                            # 32 passed
cargo test -p codegg-core --lib audit_instrumentation               # 18 passed
cargo test -p codegg-core --lib authorization::policy               # 6 passed
cargo check -p codegg --lib && cargo check -p codegg --tests
cargo check --workspace --lib
python3 scripts/generate_builtin_agents.py --check
python3 scripts/check_tui_editor_text_authority.py
python3 scripts/check_writer_disposition.py
python3 scripts/check_execution_ownership.py
python3 scripts/check_git_forbidden_patterns.py
python3 scripts/check_git_consistency_consumers.py
python3 scripts/check_agent_roster_consistency.py --self-test
python3 scripts/check_agent_identity_literals.py
python3 scripts/check_comment_budget.py
python3 scripts/check_first_party_skills.py
python3 scripts/check_doc_budget.py
python3 scripts/check_test_portfolio.py
scripts/verify.sh quick                                             # 151 passed, 0 failed
cargo fmt --all -- --check
```

Portfolio banked to 20,073 via `python3 scripts/check_test_portfolio.py --bank --reason ...`; comment and skill budgets banked via their sanctioned `--bank` writers.

### Results

All focused tests and the quick gate passed. No full verification run was attempted and no push was performed.

## 5. Invariant review

- Model-facing `GitEnvPolicy::default()` refusals unchanged; existing Git mutation integration tests unchanged and passing.
- No shell interpolation: human handlers render through typed `GitOperation`; paths validated by `RepoPath`; checkout resolved from durable binding only.
- Existing Git read/diff/revert protocol shapes preserved; serde stays snake_case with additive defaults.
- TUI text authority guard passes; commit document never reads/writes disk or LSP.
- Git forbidden-pattern and consistency-consumer guards pass; no new spawn owner.

## 6. Failure and recovery review

- Index-touching human mutations settle the session writer fence with `NoEffect`/`Settled`/`Unproven`; failures return typed refusal codes.
- Push timeout/network failure maps to `git_push_failed` without claiming a ref change; force/delete are refused before execution.
- Generation failures return `GitCommitMessageOutcome::Refused` with a typed code; no text or turn is created.
- Commit document is process-local; daemon restart starts blank; close retains the latest message; delete is refused.

## 7. Migration and compatibility review

Additive protocol and serde only; no storage migration. Old `GitDiffRequestDto` JSON decodes with `commit: None`, `staged: false`; old `DocumentSnapshotDto` scope defaults to `Workspace`, and `CommitMessage` serializes as `commit_message`.

## 8. Security review

`GitStage`/`GitCommit`/`GitPush` require `Capability::GitWrite`; `GitCommitMessageGenerate` requires `Capability::GitRead`; both direct-project. Human-attested policy requires clean configuration certificate and narrows to certified shapes; caller-supplied `-c`/`--git-dir`/`--work-tree`/`-C` remains refused. Paths reject empty, dash-prefixed and escaping values. Force/delete push refused. LLM prompt and output are bounded, timeout enforced, and stderr summaries redact URLs. Audit emitted through the existing `git_operation` executor path.

## 9. Documentation and operations

Updated `architecture/git.md` (human panel requests, human-attested policy, commit generation, commit document cross-reference), `architecture/document.md` (commit-message document scope), and `.opencode/skills/git/SKILL.md` (ownership rows, hard rule 10, dated source verification). Comment, skill-corpus and test-portfolio budgets were banked with their sanctioned scripts. Guard `scripts/check_agent_roster_consistency.py` now records the ADR-0107 `commit` builtin target axis row alongside the ADR-0068 table.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | `docs/tui.md` user-facing Git panel notes were not added in GP001 | No user-facing TUI surface exists until GP002/GP004 | Covered by GP002 and GP004 documentation updates |
| low | Live TUI receipt not produced in GP001 | Backend contracts only; live panel flow belongs to GP004 | GP004 live tui-test receipt |

## 11. Roadmap disposition

Milestone closed; GP002 may proceed.

## 12. Registry updates

Update the roadmap status table and registry rows to mark GP001 closed, GP002 active, and record this closure record and implementation commit.
