# Harness Usability and Provider Resilience Milestone 021 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/021-discovery-tool-internal-directory-skipping.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Accepted ADR: `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`.

Repository baseline reviewed: `faf52b3c6`.
Implementation commit: `0d0034891` (M020–M023 implementation).
Live acceptance at clean `f979659ba`: WP C iteration 4 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/`.

## 1. Executive finding

Milestone 021 is closed. Default `list`, `glob` and `repo_map` walks now skip `.git` and
`.codegg` through `is_internal_discovery_name`, unless `include_ignored:true` is passed, and
`repo_map` names `internal` in `filtered_by`. The iteration-4 report does not repeat the
iteration-3 discovery-noise finding: its matrix records `list`/`glob`/`grep` as good and bounded,
and its remaining `repo_map` item is only the remote-fallback labeling P2 (M031), not internal
directory noise.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Shared internal-directory predicate | `src/tool/util.rs::INTERNAL_DISCOVERY_DIRS`, `is_internal_discovery_name` | pass | Covers `.git` and `.codegg` |
| Default `list` skips internals | `src/tool/list.rs` filter; description states it | pass | `include_ignored:true` includes them |
| Default `glob` skips internals | `src/tool/glob.rs` filter; description states it | pass | `include_ignored:true` includes them |
| `repo_map` skips internals and names the filter | `src/tool/repo_map.rs`; test asserts `filtered_by=gitignore,git_exclude,ignore,internal` | pass | Structured value lists the same filters |
| Iteration-4 report does not repeat the noise | Iteration-4 `agentfindings.md` §4 `list`/`glob` rows and §3 P2 `repo_map` item | pass | Only remote-fallback labeling remains |
| Clean full live receipt | Iteration-4 `verdict.txt` | pass | Wall 6,094,533 ms; 298 ledger rows; zero failed/timeout/stop lines |

## 3. Production implementation evidence

- `src/tool/util.rs`: `INTERNAL_DISCOVERY_DIRS` and `is_internal_discovery_name`.
- `src/tool/list.rs`: default filter through `is_internal_discovery_name`; `include_ignored`
  remains the opt-in bypass.
- `src/tool/glob.rs`: default match filter through `is_internal_discovery_name`; description
  documents the exception.
- `src/tool/repo_map.rs`: `local_tree_fallback` filters internal names and adds `internal` to
  `filtered_by`.
- Focused list, glob and repo_map tests passed.

## 4. Verification executed

```bash
cargo test -p codegg --lib -- is_internal_discovery_name
cargo test -p codegg --lib -- repo_map
scripts/verify.sh quick
```

- Iteration-4 verdict: submitted `2026-12-17T13:53:23Z` at clean `f979659ba`, terminal
  `2026-12-17T15:34:58Z`, wall 6,094,533 ms, `ttfs_ms=19000`, `admission_status=completed`,
  298 ledger rows at `deepseek/deepseek-v4.1-flash` with effort `max`, `unrecovered_failed_rows=0`,
  `final_ledger_outcome=ok`, `timeout_log_lines=0`, `stop_log_lines=0`, `LEAK_FILES=none`,
  and `agentfindings.md` at 36,569 bytes (sha256 `22ba4ae0...`).
- Iteration-4 report §4 records `list`/`glob`/`grep` as good and bounded and does not cite
  `.git`/`.codegg` discovery entries.

## 5. Invariant review

- `include_ignored:true` still includes ignored files and internal directories.
- `.hidden(false)` keeps other hidden files visible; the predicate targets only `.git`/`.codegg`.
- Containment, symlink skipping, paging, sorting, walk caps and output caps are unchanged.

## 6. Failure and recovery review

No walk failure semantics changed; a missing root still refuses clearly and a capped walk still
reports truncation.

## 7. Migration and compatibility review

No storage, wire or schema change. Default discovery output narrows by design.

## 8. Security review

The skip hides harness internals from model-visible listings without widening any read path;
`read` still sees those files when explicitly named. Receipt key-leak audit `LEAK_FILES=none`.

## 9. Documentation and operations

- Tool descriptions in `src/tool/list.rs`, `src/tool/glob.rs`, `src/tool/repo_map.rs` state the
  internal skip and opt-in.
- `architecture/tool.md` and `architecture/tool_programs.md` carry dated verification entries.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| `repo_map` local fallback still lacks an explicit remote-lookup-failed label | medium | Successor M031 |
| Other iteration-4 P0–P3 findings | high/low | Tracked as successor correctives M024+; Plan 009 active for WP C iteration 5 |

## 11. Roadmap disposition

Milestone 021 is closed and the roadmap row is marked closed. Plan 009 remains active for
iteration 5.

## 12. Registry updates

- `plans/registry.md`: milestone row 021 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 021 marked
  closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `0d0034891` (implementation), `src/tool/util.rs`,
`src/tool/list.rs`, `src/tool/glob.rs`, `src/tool/repo_map.rs`, and the iteration-4 receipt
under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-4/` (`verdict.txt`, `agentfindings.md`).
