# Harness Usability and Provider Resilience Milestone 020 — Research local evidence hygiene and explicit no-answer reporting

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/020-status.md`
Repository baseline: `faf52b3c6`

Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#26-reliability-and-recovery`

Applicable ADRs:

- `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`
- `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`

Original plans and closures:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
- `plans/closure/harness-usability-and-provider-resilience/019-status.md`

Primary class: capability

## 1. Objective

Keep research local evidence to project content and make a report without a verified answer say so
instead of emitting a header-only "answer".

## 2. Why this corrective is ready

WP C iteration 3 at clean `2d3f0a683` ran `research` on "What is the capital of France?" and got
`Network: enabled; Sources searched: local: 8, web: 0` with no answer. Its evidence included
`.git/hooks/pre-commit.sample`, `pre-merge-commit.sample`, `.codegg/context_artifacts/*.json`
and the question itself; duplicate context artifacts repeated.

Root cause: `src/research/sources/local_repo.rs::search_local` passes
`filter_entry(|e| e.file_type().is_dir() || !SKIP_DIRS.contains(...))` to `WalkDir`. Because
`is_dir()` is true for every directory, `.git`, `.codegg`, `node_modules`, `target` and
`.svn` are never pruned; only a *file* with one of those names would be skipped. The existing
`SKIP_DIRS` list is therefore dead for directories.

## 3. Current implementation evidence

- `src/research/sources/local_repo.rs`: `SKIP_DIRS`; `score_path` reads every file under
  `MAX_FILE_SIZE` without a binary check; `search_local` dedupes by path only and seeds
  `SEED_FILES` before the walk.
- `src/research/synthesis.rs::render_agent_answer` writes the header and only writes
  `## Answer` when a Recommendation or Fact claim exists; with no claims the report ends after
  the header.

## 4. Invariants that must not regress

- `SEED_FILES` (`scripts/verify.sh`, `AGENTS.md`, `architecture/testing.md`) are still
  checked first and the bounded scan still caps files, file size, and scan characters.
- Ranking (path hits beat content hits) and deterministic ordering are unchanged.
- A report with a Recommendation or Fact claim still renders `## Answer` and confidence exactly
  as before; the header fields are unchanged.
- No authority, network, or sandbox boundary changes.

## 5. Scope

In scope: fix the directory filter, skip binary files, deduplicate identical content, and state
an explicit no-answer/limitations section in `render_agent_answer` when no verified claim or web
source exists.

Explicitly out of scope: web provider failover, a new `sources_required` tool parameter, a new
search provider, and changing the report schema or source kinds.

## 6. Required production changes

- `src/research/sources/local_repo.rs`: prune `SKIP_DIRS` by entry file name for directories
  and files; skip binary content (NUL byte in the scanned prefix); dedupe ranked candidates by
  content hash; add focused tests.
- `src/research/synthesis.rs`: when no Recommendation or Fact claim exists, write an explicit
  `## Answer` stating that no verified answer was produced; add a `## Limitations` line when
  network was enabled with zero web sources or no sources were collected; add focused tests.
- `architecture/research.md`: record the local-evidence exclusions and the explicit no-answer
  report contract with dated source verification.

## 7. Ordered work packages

### Work package A — Local evidence hygiene

Required changes: `local_repo.rs` filter, binary skip, content dedupe and tests.

Acceptance evidence: fixture files under `.git/hooks`, `.codegg/context_artifacts`,
`node_modules`, `target` are absent from sources; identical content appears once; a real
matching project file still ranks first.

### Work package B — Explicit no-answer and limitations

Required changes: `synthesis.rs` report fallback and tests; architecture doc note.

Acceptance evidence: empty-claim report contains `## Answer` with the no-verified-answer text;
network-enabled zero-web report contains the web limitation.

## 8. Failure, cancellation, restart, contention semantics

Unchanged. A local collection error still produces a Failed retrieval receipt; a cancelled run still
cancels its children. Only which local files are eligible and the final report text change.

## 9. Compatibility and migration

No storage, wire, or configuration schema change. Existing research run artifacts are unchanged.

## 10. Required tests

- `src/research/sources/local_repo.rs`: `search_local_skips_vcs_and_harness_internals`,
  `search_local_deduplicates_identical_content`.
- `src/research/synthesis.rs`: `answer_states_when_no_verified_claim_exists`,
  `answer_notes_zero_web_sources_when_network_enabled`.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- research
python3 scripts/check_doc_budget.py
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/research.md` local corpus exclusions and report fallback contract, plus dated source
verification. User-facing docs only if they claim local search coverage.

## 13. Acceptance criteria

- No source URI from `.git/`, `.codegg/`, `node_modules/`, `target/` or `.svn/` appears
  in a local research result.
- Identical content is not repeated in the source list.
- A report with no verified claim says no verified answer was produced; a network-enabled report
  with zero web sources states that limitation.
- Focused tests and `scripts/verify.sh quick` pass.

## 14. Stop conditions

Stop and report if pruning `SKIP_DIRS` removes a needed project source or if the explicit
no-answer text breaks a report consumer test.

## 15. Closure evidence required

Focused tests and `scripts/verify.sh quick` pass; the next WP C iteration's `research` evidence
has no `.git`/`.codegg` sources and its report contains an answer or an explicit no-answer.
