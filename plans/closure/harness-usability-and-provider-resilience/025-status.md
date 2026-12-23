# Harness Usability and Provider Resilience Milestone 025 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/025-workspace-runtime-cache-hygiene-and-artifact-redaction.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 025 is closed. `ensure_codegg_gitignore` writes a self-ignoring `.codegg/.gitignore` from `gc_workspace_caches` when a `.codegg` tree sits under a Git ancestor, and `register_artifacts` redacts persisted artifact text through `redact_evidence_text` before computing the hash, length and token estimate. The iteration-4 P0 findings (`?? .codegg/` noise and unredacted persisted secrets) are corrected. Live iteration 5 confirms the ignore contract: the workspace contains a 293-entry `.codegg/context_artifacts` tree, `git check-ignore -v .codegg/context_artifacts` resolves to `.codegg/.gitignore:2:*`, and `git status --short` shows only the fixture-owned file and `scratch/`. A scan of persisted context artifacts found no `ghp_` or `sk-openscale-` secret.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Runtime `.codegg` state is out of `git status` | Iteration-5 `workspace-git-status.txt` shows only `?? .w2-009c-owned` and `?? scratch/` | pass | Live |
| Project skills/agents/instructions stay visible | `.codegg/.gitignore` negations; unit tests cover visible `skills/foo/SKILL.md` and `instructions.md` | pass | Unit test |
| Existing ignore file is not overwritten | `ensure_codegg_gitignore` writes only when absent; test covers preservation | pass | Unit test |
| Artifacts are redacted before storage | `register_artifacts` redacts text and derives hash/length/tokens from the redacted body; redaction test passes | pass | Unit test |
| No secret persisted in live artifacts | Grep of iteration-5 `.codegg/context_artifacts` for `ghp_`/`sk-openscale-` found none | pass | Live scan |

## 3. Production implementation evidence

- `src/workspace_cache.rs`: `CODEGG_GITIGNORE`, `workspace_has_git_ancestor`, `ensure_codegg_gitignore`; called from `gc_workspace_caches`; unit tests `self_ignoring_codegg_gitignore_keeps_project_skills_visible` and `codegg_gitignore_is_not_written_outside_git_or_over_existing`.
- `src/tool/broker.rs::register_artifacts`: persisted content now `redact_evidence_text(&value.display)`; content hash, length and token count derive from the redacted text; test `persisted_artifacts_redact_secrets_and_hash_the_redacted_body`.

## 4. Verification executed

```bash
cargo test -p codegg --lib workspace_cache   # 7 passed
cargo test -p codegg --lib tool::broker::tests::persisted_artifacts   # 1 passed
scripts/verify.sh quick                     # passed
```

A real temp Git worktree check confirmed runtime-only `.codegg` trees yield empty `git status --porcelain=v1`, while untracked `.codegg/skills/foo/SKILL.md` and `.codegg/instructions.md` remain visible. Iteration-5 live workspace confirms the same behavior.

## 5. Invariant review

- Cache reclamation bounds, test-run directory protection and age/size limits are unchanged.
- No source-file rewriting and no widening of tool authority.
- Existing user-authored `.codegg/.gitignore` is preserved.

## 6. Failure and recovery review

Ignore creation is best-effort and never blocks a turn; a missing Git ancestor writes nothing; redaction is pure and idempotent; a failed ignore write leaves reclamation unchanged.

## 7. Migration and compatibility review

Existing untracked `.codegg` runtime files become ignored on the next turn; tracked user files under `.codegg` and the named negated paths stay visible. No schema or wire change.

## 8. Security review

Redaction runs before persistence, so stored artifacts and their hashes never carry the raw secret; iteration-5 key-leak audit is `LEAK_FILES=none`, and the artifact scan found no persisted secret.

## 9. Documentation and operations

- `architecture/context-ledger.md` and `architecture/tool.md` carry dated 2026-12-17 verification notes naming `ensure_codegg_gitignore`, `gc_workspace_caches` and `register_artifacts`.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Iteration-5 run ended on a provider stream error without a final report | high | Recorded in `009-status.md` §10 |
| Cross-milestone deferred iteration-4 P2/P3 findings | low–medium | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 025 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 025 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 025 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
