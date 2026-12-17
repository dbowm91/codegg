# Harness Usability and Provider Resilience Milestone 025 — Workspace runtime cache hygiene and artifact redaction

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/025-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Keep `.codegg/` runtime state out of `git status` while keeping `.codegg/skills`, `.codegg/agents` and `.codegg/instructions.md` visible, and persist large tool artifacts redacted.

## 2. Why this corrective is ready

WP C iteration 4 recorded `?? .codegg/` (235 context artifact files), `git check-ignore .codegg/context_artifacts` exiting 1, and `.codegg/context_artifacts` persisting the full text of `security` output including a `ghp_...` token.

## 3. Current implementation evidence

- `src/workspace_cache.rs`: `codegg_dir` is `.codegg`; `gc_workspace_caches` reclaims files but never ignores the tree.
- `src/tool/broker.rs::register_artifacts` stores `persisted_content = value.display.clone()` and hashes it unredacted.
- `src/context/evidence.rs::redact_evidence_text` redacts URL credentials, secret assignments and `sk-`/`ghp_` tokens.

## 4. Invariants that must not regress

- Reclamation bounds, protection of test-run directories and age/size limits are unchanged.
- No source-file rewriting, no widening of tool authority.
- An existing user-authored `.codegg/.gitignore` is not overwritten.

## 5. Scope

In: self-ignoring `.codegg/.gitignore` creation (only inside a Git work tree), artifact redaction at broker persistence.
Out: moving all runtime state out of the workspace, changing context artifact retention policy.

## 6. Required production changes

- `src/workspace_cache.rs`: `ensure_codegg_gitignore` writes `.codegg/.gitignore` with `*` plus negations for `.codegg/skills/`, `.codegg/skills/**`, `.codegg/agents/`, `.codegg/agents/**`, `.codegg/instructions.md`; called from `gc_workspace_caches` only when an ancestor `.git` exists.
- `src/tool/broker.rs`: redact display text with `redact_evidence_text` before storing; compute `content_hash` and token estimate from the redacted body; keep `raw_bytes_len` as persisted length.

## 7. Ordered work packages

1. Add the ignore writer and invoke it from the turn-boundary cache GC.
2. Redact the persisted artifact body and digest.
3. Add tests for clean status with runtime files and visible skills, and for secret redaction with consistent hash/length.

## 8. Failure, cancellation, restart, contention semantics

Ignore creation is best-effort and never blocks a turn; a missing `.git` writes nothing; redaction is pure and idempotent.

## 9. Compatibility and migration

Existing untracked `.codegg` files become ignored on the next turn; tracked user files under `.codegg` are unaffected.

## 10. Required tests

`workspace_cache` unit tests; `tool::broker` redaction test.

## 11. Required verification commands

```bash
cargo test -p codegg --lib workspace_cache
cargo test -p codegg --lib tool::broker
```

## 12. Documentation updates

`architecture/tool.md` and `docs/configuration.md` (or the owning runtime-state doc) get a dated note.

## 13. Acceptance criteria

After a session creating `.codegg/context_artifacts` and `.codegg/runs`, `git status --porcelain` is clean; untracked `.codegg/skills/foo/SKILL.md` still shows; a large tool output containing `ghp_...` is stored as `[redacted]`.

## 14. Stop conditions

Report if ignoring `.codegg` hides a project-owned tracked surface beyond the named exceptions.

## 15. Closure evidence required

Focused tests, a real Git worktree check and the clean iteration-5 receipt.

## 16. Handoff notes

Keep the negations explicit so project skills and agents remain versionable.
