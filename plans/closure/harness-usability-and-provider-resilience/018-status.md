# Harness Usability and Provider Resilience Milestone 018 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/018-agent-tool-usability-fixes.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `b2a08b80a`.
Implementation commit: `65c9cddef` — fix(harness): apply M014-M018 corrective plans from WP C iteration 1.
Live acceptance at clean `2d3f0a683`: WP C iteration 3 receipt
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`.

## 1. Executive finding

Milestone 018 is closed. The iteration-1 agent-facing tool defects are addressed without
changing authority: `grep` skips `.git` and `.codegg` path components and binary files,
`apply_patch` states that update hunks require line numbers, `tool_search` listings use a
bounded one-line description, `task` spawn output drops internal compatibility/scheduler ids,
`present` refusals carry a files-written-this-turn hint, and a regression test pins supplied todo
ids across replace. Iteration 3's `agentfindings.md` does not repeat the iteration-1 tool
complaints; it confirms `grep` reports skipped binary files.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| `grep` skips `.git`/`.codegg` and binary hits | `src/tool/grep.rs::is_binary_file` and path-component skip; test `grep_skips_codegg_git_and_binary_files` | pass | Live iteration 3 reports the skipped binary file |
| `apply_patch` wording requires line numbers | `src/tool/apply_patch.rs` description updated; "bare @@ hunks" removed | pass | Schema and authority unchanged |
| `tool_search` listing is concise | `src/tool/tool_search.rs::concise_listing_description` (first line, 160-char cap) applied in both listing branches | pass | Plan's named bound test was not added (deviation) |
| `task` spawn output is concise | `src/tool/task.rs` returns `Task queued / Task / Run / Status / Placement rationale` and omits `Compatibility task` and `Scheduler job` | pass | Plan's `spawn_output_is_concise` test was not added (deviation) |
| `present` refusal carries a remediation hint | `src/tool/present.rs::PresentResult::refusal_message` appends `hint: include only files written or modified during this turn`; test `refusal_message_hints_files_written_this_turn` | pass | Refusal behavior unchanged |
| `todowrite` keeps supplied ids across replace | Regression test `replace_preserves_supplied_todo_ids` pins `keep-a`, `keep-b` | pass | No production change needed; `parse_item` already preserved ids |
| No authority or schema change | Diff is output shaping and optional filters only | pass | `grep` still searches ignored files on request |

## 3. Production implementation evidence

- `src/tool/grep.rs`: `.git`/`.codegg` component skip and `is_binary_file`; test
  `grep_skips_codegg_git_and_binary_files`.
- `src/tool/apply_patch.rs`: line-number wording.
- `src/tool/tool_search.rs`: `concise_listing_description` used for listing responses.
- `src/tool/task.rs`: concise spawn output and allowed-path resolution.
- `src/tool/present.rs`: refusal hint; test `refusal_message_hints_files_written_this_turn`.
- `src/tool/todo.rs`: `replace_preserves_supplied_todo_ids`.

## 4. Verification executed

```bash
cargo test -p codegg --lib -- grep
cargo test -p codegg --lib -- tool_search
cargo test -p codegg --lib -- present
cargo test -p codegg --lib -- todo
scripts/verify.sh quick
```

- Focused grep, present and todo tests passed; `scripts/verify.sh quick` passed at the
  implementation commit.
- Live: iteration-3 `agentfindings.md` confirms `grep` reports skipped binary files and does
  not repeat the apply_patch, tool_search, task-output, present-hint or todo-id findings.

## 5. Invariant review

- `grep` still searches ignored files on request (except `.git` internals and binary files),
  still bounds pages and validates paths.
- Tool schemas and authority categories are unchanged; only wording and output shape changed.
- `present` still refuses files not written this turn; `task` still exposes the task id a caller
  needs.

## 6. Failure and recovery review

Unchanged; all changes are output shaping and optional filters.

## 7. Migration and compatibility review

No schema or wire change. `grep`'s default still searches ignored files only when requested.

## 8. Security review

No path validation, authority category or refusal condition was relaxed; the changes reduce
noise and add a hint.

## 9. Documentation and operations

Tool descriptions are the user-facing contract and were updated in place.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Plan's named `spawn_output_is_concise` and tool_search listing-bound tests were not added | low | Behavior is code-verified and live-confirmed; recorded as a test deviation |
| Iteration 3 reports new discovery noise from `list`, `glob` and `repo_map` (94/91 entries dominated by `.git`/`.codegg`, `repo_map filtered_by` accuracy) | medium | Outside M018's grep scope; registered as a successor corrective |

## 11. Roadmap disposition

Milestone 018 is closed and the roadmap row is marked closed.

## 12. Registry updates

- `plans/registry.md`: milestone row 018 marked closed with this closure record; subsystem row
  and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 018 marked closed;
  dated verification entry appended.

## Source verification

Verified 2026-12-17 against `65c9cddef` and the iteration-3 `agentfindings.md` under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-3/`.
