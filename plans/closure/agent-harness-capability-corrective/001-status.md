# Agent Harness Capability and Output Clarity Corrective — Closure Status

Status: **closed**

Source implementation plan: `plans/implementation/agent-harness-capability-corrective/001-verified-tool-outcomes-and-output-bounds.md`
Source record: the 2026-12-05 finding audit recorded in that plan's §3
Repository baseline reviewed: `d7ea115f2` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

The plan's five verified findings were each implemented and committed on
2026-12-06, and the nine findings it dispositioned as "no change" were
dispositioned by the plan itself rather than left open. This record was
missing, not the work: the registry row still read `ready` while every
named change was in the tree. Each named change is verified here against a
symbol and a test in the tree, not against the commit hash alone.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| F1 — approval timeout is classified by source, not by reason wording | `src/agent/tool_batch.rs` defines `enum HumanApprovalDenyKind` and `fn classify_human_approval_deny_source`, matching `approval_source::TIMEOUT_DENY` and `approval_source::CHANNEL_CLOSED_DENY` with a `UserDenied` fallback at the call site. Test `timeout_and_channel_closure_are_distinct_typed_outcomes`. Commit `58094ca58`. | Pass | A non-timeout reason containing the word "timeout" no longer reads as a timeout. |
| F6 — grep output is a bounded page with a continuation offset | `src/tool/grep.rs` carries `MAX_RENDERED_BYTES = 4 MiB`, `MAX_PAGE_OUTPUT_BYTES = 16 KiB`, `fn render_grep_page` and a returned `next_offset`; the tool description states the 16 KiB cap and the `next_offset` contract. Commit `5bdf0afd5`. | Pass | `architecture/tool.md` was updated in the same commit. |
| F8 — glob output is a bounded page with byte and count caps | `src/tool/glob.rs` accepts `offset`, `limit` and `include_ignored`, returns `next_offset`, and the description states the 1000-item and 16 KiB caps. Commit `0510bb482`. | Pass | The 100k-entry walk cap is unchanged and now stated. |
| F9 — the repo map's local fallback discloses its filters and depth | `src/tool/repo_map.rs` builds `filtered_by` from `include_ignored` and emits `[local_tree root=… entries=… truncated=… include_ignored=… filtered_by=…]` above the listing. Commit `c564ca448`. | Pass | The summary never claims ignored files were enumerated. |
| F7 — the edit result labels its range as matched lines | `src/tool/edit.rs` renders `Edited … via … (matched lines {}-{}; {} -> {} lines)`, asserted by `output.contains("(matched lines 2-3; 2 -> 1 lines)")`. Commit `cd0c853a1`. | Pass | The hash reads `cd0c853a1`; `cd0c853a7` is not an object and was never the commit. |
| F2, F3, F4, F5, F10, F11, F13, F14 — no change | The plan's §3 dispositions them: F2 and F4 unverified at their reported seams, F3 unsupported by the report's evidence, F5's premise disproved, F10 no defect, F11 unverified at the reported seam, F13 a host sandbox result, F14 redaction already implemented. | Not run (by design) | "No change" is the plan's decision, not unfinished work. |
| F12 — a lane artifact owned by another worker | The plan excludes it explicitly and directs that its files are neither altered nor staged. | Not run (by design) | Out of scope. |
| Invariant — no comment-budget banking, guard weakening, test deletion or implicit staging | Each commit stages only its own plan, architecture and source paths; no guard or manifest changed. | Pass | No `docs/comment-budget.toml` edit appears in the five commits. |

## 3. Production implementation evidence

- `src/agent/tool_batch.rs` — `HumanApprovalDenyKind` plus the classifier and its two-arm use in `apply_human_outcome`.
- `src/tool/grep.rs` — bounded page rendering with a continuation offset.
- `src/tool/glob.rs` — bounded, paginated result set with `include_ignored`.
- `src/tool/repo_map.rs` — filter and depth disclosure on the local fallback.
- `src/tool/edit.rs` — matched-range label.
- `architecture/tool.md` — the bounded tool contract, updated in the same four tool commits.

## 4. Verification executed

### Commands run

```bash
git log -1 --format='%H %ad %s' --date=short 58094ca58 5bdf0afd5 0510bb482 c564ca448 cd0c853a1
git show --stat --format='' <each of the five>
grep -n 'classify_human_approval_deny_source|HumanApprovalDenyKind' src/agent/tool_batch.rs
grep -n 'next_offset|MAX_PAGE_OUTPUT_BYTES|render_grep_page' src/tool/grep.rs
grep -n 'next_offset|include_ignored' src/tool/glob.rs
grep -n 'filtered_by|include_ignored' src/tool/repo_map.rs
grep -n 'matched lines' src/tool/edit.rs
```

### Results

All five commits exist on this branch and each touches the file its finding
names; every symbol and test row in §2 resolves in the tree at this baseline.
The per-commit test runs and their exit codes are recorded by the plan's own
execution (2026-12-06), not re-run by this documentation pass.

## 5. Invariant review

- **Approval output follows the typed router source.** The classifier matches the
  two source constants and falls back to `UserDenied`; the reason string is never
  the discriminator.
- **Discovery output is bounded by count and bytes with a usable continuation.**
  Both tools return `next_offset` and cap rendered bytes.
- **Filtering is visible.** The repo map states `include_ignored` and
  `filtered_by`; the glob tool documents the same choice.
- **No other worker's files were touched, and nothing was staged implicitly.**

## 6. Failure and recovery review

Not applicable: no runtime state was added. A rejected input still returns the
tool's typed error, and a paged response that reaches its byte cap returns a
`next_offset` rather than a truncated page with no continuation.

## 7. Migration and compatibility review

No schema, protocol or storage change. The tool descriptions gained documented
parameters (`offset`, `limit`, `include_ignored`); a caller that sends none
receives the same first page it received before.

## 8. Security review

`include_ignored` widens discovery to files the project ignores. It does not
widen it to sensitive files: `.env`, key and SSH-configuration exclusions are
applied independently of the ignore rules, and `read` already reached ignored
files. No new path or secret is logged.

## 9. Documentation and operations

`architecture/tool.md` carries the bounded-output contract and the
`include_ignored` and continuation semantics for both discovery tools. No
`docs/` page changed, because no user-facing command or flag moved.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| — | None. F2, F4, F11 and F13 remain unverified at their reported runtime seams, as the plan recorded. | No claimed defect is left unfixed. | A future reproduction would need its own plan; nothing is owed by this one. |

## 11. Roadmap disposition

The corrective line closes. Its five verified findings are implemented and
verified in the tree; its nine "no change" findings are dispositioned by the
plan. No follow-on milestone is created by this record.

## 12. Registry updates

The `Agent harness capability and output clarity corrective` row moves from
`ready` to `closed` and links this record. The plan header moves from
`ready for handoff` to `implemented`.

## Source verification

2026-12-08 — verified against `src/agent/tool_batch.rs` (`HumanApprovalDenyKind`, `classify_human_approval_deny_source`, `timeout_and_channel_closure_are_distinct_typed_outcomes`), `src/tool/grep.rs` (`MAX_RENDERED_BYTES`, `MAX_PAGE_OUTPUT_BYTES`, `render_grep_page`), `src/tool/glob.rs` (`offset`, `limit`, `include_ignored`, `next_offset`), `src/tool/repo_map.rs` (`filtered_by`, `include_ignored`), `src/tool/edit.rs` (`matched lines`), and the five commits named in §2 by `git log`/`git show`.
