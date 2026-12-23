# Agent Harness Capability and Output Clarity Corrective — Verified Findings

Status: implemented — the five verified findings landed on 2026-12-06 and are verified in the tree by `plans/closure/agent-harness-capability-corrective/001-status.md`.

Repository baseline: fcd8b8e52 on feat/auto-20261128-eff72923 (2026-12-05).

Owner findings: agentfindings.md (ignored harness probe report; do not modify).

Related architecture: architecture/permission.md, architecture/tool.md, architecture/security.md.

## 1. Objective

Correct only defects supported by the current source: use approval-source identity rather than free-form reason text for timeout wording; bound and paginate grep/glob output; expose repo-map fallback filtering; and label edit's line range as the matched span. Record the remaining probe claims as unverified or disproved instead of converting observations into policy or security changes.

## 2. Why this plan is ready

- The denial router already emits distinct approval_source::TIMEOUT_DENY and approval_source::CHANNEL_CLOSED_DENY sources, but ToolBatchExecutor::apply_human_outcome checks whether the reason string contains the word timeout. This is a local source-backed mismatch with a narrow correction.
- QuestionRegistry::register_with_session and AppEvent::QuestionPending are reached before the question waiter is retained; the TUI has handlers for that event. The report's claim that the registry never held the question is disproved, while the original harness's lack of a responding surface remains unverified.
- GrepTool::execute has a 10,000-result and 4 MiB internal guard but no user offset/limit and returns only a generic truncation marker. GlobTool::execute returns every match up to its scan cap without result or rendered-byte caps.
- RepoMapTool::local_tree_fallback enables Git ignore, exclude, and ignore-file filtering without disclosing those filters in the structured value. Its hidden-file filtering is explicitly disabled, so the report's dotfile explanation is not established.
- EditTool::execute says “at lines X-Y” for the matched span, then separately shows old/new line counts. It does not label the first range as the matched range.

## 3. Finding disposition

| Finding | Source disposition | Change |
|---|---|---|
| F1 | Partly verified: reason-substring classification is brittle; the claimed absent approval consumer is not proven. The router distinguishes timeout from channel closure. | Match the timeout source constant; preserve closed-channel wording and existing policy/security precedence. |
| F2 | Unverified: the report cites is_bash_command_auto_allowable, which is absent in the current tree. split_top_level_segments handles top-level ||, and find_ask_pattern calls the quote-sanitizing matcher. The reported harness policy and denial path are unavailable. | None until a current reproduction identifies the effective rule and responsible branch. |
| F3 | Unsupported by the report evidence: ToolCategory drives permission gating; explicit policy denials can still override a permission-free category. The effective rules and decision receipts from the probe were not recorded. | None; do not publish an effective-decision catalog without a demonstrated missing contract. |
| F4 | Unverified: no source trace establishes that execution tools were denied because no approval surface was attached. | None. |
| F5 | The claim that no pending question was registered is disproved: registration and pending-event publication are present. Whether the original harness had a responder is unverified. | None. |
| F6 | Verified: grep output has safety caps but no pagination/resume input. | Add bounded offset/limit pagination, a rendered-byte ceiling, and an exact next-offset hint. |
| F7 | Verified: edit labels the matched span as an unqualified at-lines range. | Identify the reported range as matched lines. |
| F8 | Verified: glob has a walk cap but no result page or output-byte cap. | Add bounded offset/limit and output-byte caps with a continuation hint. |
| F9 | Partly verified: local fallback applies ignore filters and omits filter metadata. Exact probe counts and its dotfile explanation are unverified; hidden(false) means hidden entries are not filtered by this walker. | Add an include_ignored choice and return filtered_by plus the selected depth. |
| F10 | No defect found in the reported pagination shape; no change. | None. |
| F11 | Unverified at the reported delivery seam: format_delegated_notice_content includes the complete agent-run-result:<run> reference. The outer harness truncation was not traced to a CodeGG producer. | None. |
| F12 | User-identified lane artifact; concurrent TUI work is owned by another worker. | Explicitly out of scope; do not alter or stage its files. |
| F13 | The observed /bin/ps denial is a host/harness sandbox result; no CodeGG-owned policy path was identified that could safely change it. | None. |
| F14 | Home-path redaction is implemented in the live advisory formatter. The report does not establish a separate persisted-log path or an approved disclosure rule. | Preserve redaction; do not expose home paths. |

## 4. Invariants

- Approval output follows the typed router source, not incidental reason wording.
- Discovery output is bounded by both item count and bytes, and every omitted continuation has a usable offset.
- Repo-map filtering and depth limits are visible without claiming ignored files were enumerated.
- No changes to another worker's TUI files, ignored agentfindings.md, or harness-probe-scratch.md.
- No comment-budget banking, guard weakening, test deletion, or implicit staging.

## 5. Scope

### Included

- src/agent/tool_batch.rs::ToolBatchExecutor::apply_human_outcome and focused source-classification coverage.
- src/tool/grep.rs::GrepTool::execute, src/tool/glob.rs::GlobTool::execute, and src/tool/repo_map.rs::RepoMapTool::local_tree_fallback with regression tests.
- src/tool/edit.rs::EditTool::execute wording and regression coverage.
- The corresponding bounded tool contract in architecture/tool.md.
- One registry row for this new corrective line.

### Excluded

- An approval-surface startup failure, a new non-interactive approval mode, or a changed permission policy.
- Bash authorization behavior without a reproducible effective-policy case.
- Dynamic permission outcomes in tool_search, process introspection, delegated-result assembly outside the verified formatter, or path-redaction changes.
- F12 and all pre-existing concurrent TUI work.

## 6. Required acceptance evidence

- A typed denial-source test proves timeout and channel-closed outcomes remain distinct even if a non-timeout reason contains the word timeout.
- Grep tests prove bounded pages and a continuation offset; glob tests prove result/byte bounds and continuation; repo-map tests prove filtered metadata and include_ignored; edit tests assert the matched-range label.
- Run the narrow codegg library tests covering each changed tool, cargo check -p codegg-tui --all-targets, python3 scripts/check_comment_budget.py, and rustfmt --check --edition 2021 on every changed Rust file. Report every exit code.
- Inspect git status before each commit and stage only the plan, registry, architecture, and explicitly owned source/test paths for that commit.

## 7. Source verification

2026-12-05 — checked src/agent/tool_batch.rs::ToolBatchExecutor::apply_human_outcome, src/permission/approval.rs::ApprovalRouter::request_human_approval, src/permission/mod.rs::tool_category_for_name, src/tool/grep.rs::GrepTool::execute, src/tool/glob.rs::GlobTool::execute, src/tool/repo_map.rs::RepoMapTool::local_tree_fallback, src/tool/edit.rs::EditTool::execute, src/scheduler/job_notifications.rs::format_delegated_notice_content, crates/codegg-tui/src/app/mod.rs question-event handling, and agentfindings.md. The F2/F4/F11/F13/F14 residual claims remain unverified at their reported runtime seams.
