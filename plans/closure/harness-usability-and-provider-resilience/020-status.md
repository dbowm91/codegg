# Harness Usability and Provider Resilience Milestone 020 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/020-research-local-evidence-hygiene-and-explicit-no-answer.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Accepted ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`,
`plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`.

Repository baseline reviewed: `faf52b3c6`.
Implementation commit: `0d0034891` (M020–M023 implementation).
Live acceptance at clean `f979659ba`: WP C iteration 4 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/`.

## 1. Executive finding

Milestone 020 is closed. Local research prunes `.git`, `.codegg`, `node_modules`, `target` and
`.svn` by directory name, skips binary content, deduplicates identical content by SHA-256, and
`render_agent_answer` always writes `## Answer` plus `## Limitations` when no verified answer
exists. The clean WP C iteration 4 report does not repeat the iteration-3 local-evidence or
header-only-answer findings: it records that `research`, `repo_search` and `security_search`
surface provider failures and evidence gaps instead of fabricating answers, and that `research`
reported an honest no-verified-answer result. New iteration-4 findings (the untracked `.codegg`
runtime tree and the other P0–P3 items) are tracked as successor correctives M024+.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Local research prunes internal directories | `src/research/sources/local_repo.rs::search_local` uses `filter_entry` against `SKIP_DIRS`; test `search_local_skips_vcs_and_harness_internals` | pass | Directories are pruned before descent |
| Binary content and duplicate content are skipped | `src/research/sources/local_repo.rs::score_path` binary check; `seen_hashes` SHA-256 dedupe; test `search_local_deduplicates_identical_content` | pass | Identical bodies appear once |
| Empty-claim report still says no verified answer | `src/research/synthesis.rs::render_agent_answer`; tests `answer_states_when_no_verified_claim_exists`, `answer_notes_zero_web_sources_when_network_enabled` | pass | Always emits `## Answer` and `## Limitations` when applicable |
| Iteration-4 report does not repeat the iteration-3 findings | Iteration-4 `agentfindings.md` §1 item 8 and §4 research row | pass | Research surfaces provider failures and evidence gaps; honest no-verified-answer |
| Clean full live receipt | Iteration-4 `verdict.txt` | pass | Wall 6,094,533 ms; 298 ledger rows; zero failed/timeout/stop lines |

## 3. Production implementation evidence

- `src/research/sources/local_repo.rs`: `search_local` filters `SKIP_DIRS` through
  `filter_entry` (directory names now prune), `score_path` skips binary content, and
  `seen_hashes` deduplicates procedurally identical content by SHA-256.
- `src/research/synthesis.rs`: `render_agent_answer` writes `## Answer` with an explicit
  no-verified-answer sentence when no Recommendation or Fact claim exists, and writes
  `## Limitations` for no sources or network-enabled zero-web runs.
- Tests: `search_local_skips_vcs_and_harness_internals`,
  `search_local_deduplicates_identical_content`, `answer_states_when_no_verified_claim_exists`,
  `answer_notes_zero_web_sources_when_network_enabled`.

## 4. Verification executed

```bash
cargo test -p codegg --lib -- research
python3 scripts/check_doc_budget.py
scripts/verify.sh quick
```

- Focused research tests passed (178).
- Iteration-4 verdict: submitted `2026-12-17T13:53:23Z` at clean `f979659ba`, terminal
  `2026-12-17T15:34:58Z`, wall 6,094,533 ms, `ttfs_ms=19000`, `admission_status=completed`,
  298 ledger rows at `deepseek/deepseek-v4.1-flash` with effort `max`, `unrecovered_failed_rows=0`,
  `final_ledger_outcome=ok`, `timeout_log_lines=0`, `stop_log_lines=0`, `LEAK_FILES=none`,
  and `agentfindings.md` at 36,569 bytes (sha256 `22ba4ae0...`).
- Iteration-4 report cites the honest no-answer behavior in §1 item 8 and §4.

## 5. Invariant review

- `SEED_FILES`, bounded scan caps, ranking and deterministic ordering are unchanged.
- A report with a Recommendation or Fact claim still renders its answer and confidence.
- No authority, network or sandbox boundary changed.

## 6. Failure and recovery review

A local collection error still produces a Failed retrieval receipt; a cancelled run still
cancels its children. Only eligible files and fallback report text changed.

## 7. Migration and compatibility review

No storage, wire or configuration schema change.

## 8. Security review

Local evidence now excludes VCS and harness internals and avoids persisting duplicate content.
Receipt key-leak audit `LEAK_FILES=none`.

## 9. Documentation and operations

- `architecture/research.md`: local-evidence exclusions and explicit no-answer contract with
  dated source verification.
- Comment budget and test portfolio banked for the new tests.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Iteration-4 report records new P0–P3 findings (python_script key collision, untracked `.codegg` runtime state, Python test resolution, text-inspection noise, YAML preflight framing, apply_patch wording, plan-mode git_query, scratch-dir mismatch and polish) | high/low | Tracked as successor corrective plans M024+; Plan 009 remains active for WP C iteration 5 |

## 11. Roadmap disposition

Milestone 020 is closed and the roadmap row is marked closed. Plan 009 remains active for
iteration 5 because the iteration-4 report surfaced new findings.

## 12. Registry updates

- `plans/registry.md`: milestone row 020 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 020 marked
  closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `0d0034891` (implementation), `src/research/sources/local_repo.rs`,
`src/research/synthesis.rs`, and the iteration-4 receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/` (`verdict.txt`, `agentfindings.md`, `db/`).
