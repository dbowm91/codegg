# Harness Usability and Provider Resilience Milestone 031 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/031-repo-map-local-fallback-labeling.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 031 is closed. `repo_map`'s local fallback now leads with `[repo_map fallback] remote lookup failed (no_native_tree); local tree follows` before the existing `[local_tree ...]` summary, and the structured value carries `fallback: "local"` and `remote_status: "no_native_tree"`. Focused tests passed (9). Live iteration 5 confirms the contract: a `repo_map` tool result in the workspace artifacts begins with the fallback line and reports `[local_tree root=<workspace> entries=5 truncated=false include_ignored=false filtered_by=gitignore,git_exclude,ignore,internal]`.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Header labels fallback and remote failure | `src/tool/repo_map.rs::local_tree_fallback` header; test asserts the leading line | pass | Focused tests |
| Structured value names fallback and remote status | JSON adds `fallback` and `remote_status`; test asserts both | pass | Focused tests |
| Live result shows the label | Iteration-5 `.codegg/context_artifacts/7a6d3901...json`, tool_name `repo_map`, begins with the fallback line | pass | Live observed |

## 3. Production implementation evidence

- `src/tool/repo_map.rs::local_tree_fallback`: header prefixed with the fallback line; structured JSON gained `fallback: "local"` and `remote_status: "no_native_tree"`; description notes the fallback heading; tests updated.

## 4. Verification executed

```bash
cargo test -p codegg --lib tool::repo_map   # 9 passed
scripts/verify.sh quick                     # passed
```

Iteration-5 artifacts confirm the live header and local-tree summary.

## 5. Invariant review

- Bounded entry/depth/output caps, ignore filters, `include_ignored` handling and `filtered_by` reporting are unchanged.
- No remote lookup is invented; the fallback still serves the local tree only.

## 6. Failure and recovery review

The fallback path remains the same; if no authorized local root is bound, the existing hint still explains the absence.

## 7. Migration and compatibility review

Additive header line and JSON keys; existing `[local_tree ...]` parsing that reads the second line could be affected, so the change is documented. No wire/schema change.

## 8. Security review

No authority change; the local tree is still rooted at the authorized workspace and still filters internal directories by default.

## 9. Documentation and operations

- `architecture/tool.md` carries a dated 2026-12-17 verification note naming the fallback header and structured fields.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| `repo_search` local fallback labeling was not part of M031 | low | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 031 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 031 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 031 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
