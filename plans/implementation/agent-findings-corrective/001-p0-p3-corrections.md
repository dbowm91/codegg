# Agent-findings corrective pass (A002)

Status: **in progress**. Registered 2026-12-06.

Source record: `agentfindings.md` in this worktree (git-ignored, never committed),
written 2026-12-06T13:53Z by the fourth live harness run — the TUI itself, on
`opencode_go/deepseek-v4.1-flash`, given the owner's verbatim acceptance prompt.
Three earlier runs did not produce it and their diagnoses are part of this record.

Applicable contracts: `architecture/tool.md` (tool result envelope),
`architecture/tool_broker.md` (the single tool-call boundary),
`architecture/writer_permit.md` (checkout writers),
`architecture/agent.md` (delegation and progress recovery).

## Why this exists

The owner's acceptance document requires the harness to be driven live, the
resulting `agentfindings.md` reviewed for actionable items, a corrective plan
written from it, and that plan executed. This is that plan. Its ranking is the
report's own (§12), not a re-ranking: P0 items are the ones that can make an
agent believe it verified work it never verified.

## What the live runs established before the report existed

- Run 1 stalled on an unanswered `Permission Request – bash` dialog while nine
  utility tools failed at exactly 8 s, because the lane config allowed only
  some tools while setting `approval_timeout_secs: 8`. The dialog rendered the
  command as `[unknown]` with `No additional details`, so it could not be
  decided even by a human reading it.
- Run 2 proved `--yolo` suppresses the dialog (footer `yolo · workspace-write`)
  and that `/reasoning` is a mode cycle, not a setter.
- Run 3 reached 3/9 todos, summarized 11 candidate findings, then went `idle`
  with the report unwritten. `/reasoning` cycled only `default ↔ off` although
  the `/models` picker listed `default · low · high · max · off` for the same
  model — the ladder is known to the picker and not to the cycle.
- Run 4 produced the report after bounded `continue` prompts.

## Work packages

### WP-A — A zero-test run is never reported as passed (P0.1)

`test` headlines a run that executed no tests as `Test run passed` while its
own summary says it was not a pass. Criterion: `status` and the
machine-readable block agree with `no_tests`; no vocabulary is invented where
the existing taxonomy already names the state.

### WP-B — `glob`'s `*` must not silently cross `/` (P0.2)

A single `*` matches across path separators, so a "how many of this shape
exist" query returns a wrong count with `scan_truncated=false` asserting
completeness. Criterion: either `*` stops at `/` with `**` as the recursive
form, or the result never claims completeness it does not have. The report's
own standard applies: a warning a human reads and an agent skims is the weaker
fix.

### WP-C — A parent can cancel its own child (P1.3)

`task cancel` refuses on the caller's own child run, so a looping subagent
cannot be stopped by the run that spawned it. Criterion: the spawning parent is
authorized; a refusal names the missing capability rather than reporting a
generic denial.

### WP-D — Concurrent checkout mutation is refused or attributed (P1.4)

The report observed three files mutated mid-session by another writer. **Half
of that observation is not a product defect**: the second writer was this
orchestrator's own concurrent work in the same worktree, and the nested agent's
`.probe/` tree is that hazard made concrete rather than a mystery. What stands
is the missing attribution — a session cannot say which run wrote a file.
Criterion: a second writer either refuses (the writer permit already exists) or
every mutation carries per-file `run_id` attribution.

### WP-E — One envelope rule (P2.6, P2.7, P2.8)

`ok:false` means transport failure only; domain verdicts stay in the result;
nested "tool execution failed" prefixes are flattened; `CODEGG_VALIDATION_RESULT`
is emitted exactly once, unlabelled and last; a delegated result is recorded
once, not twice-and-concatenated.

### WP-F — Usability (P3.9–P3.12)

Collapse `bash` preflight advisories to one line with detail behind a flag;
permit read-only `ps` or add a `daemon_status` tool (its absence is what
blocked diagnosing WP-D); state plainly whether the sandbox is an egress
boundary; adopt `grep`'s skip-reporting affordance in `glob` and `list`.

## Status

| WP | Item | Status |
|---|---|---|
| A | zero-test run never passed | in progress |
| B | `glob` `*` semantics | in progress |
| C | `task cancel` for the parent | registered |
| D | concurrent writer refusal or attribution | registered |
| E | envelope consistency | registered |
| F | usability items | registered |

Two further defects surfaced by the same live runs belong to the acceptance
document rather than to this report, and are tracked there: the approval dialog
that cannot show the command it asks about, and `/models` reporting reasoning
capabilities unavailable until a session exists.

## Validation

- Every work package lands with a regression test that fails before it and
  passes after, quoted verbatim in its commit body.
- No guard is weakened; `docs/writer-disposition.toml` and
  `docs/toast-disposition.toml` may only shrink and only with the code change
  that needs the entry.
- The pass closes with `CARGO_BUILD_JOBS=2 scripts/verify.sh full` green on the
  final tree, each stage reported separately.

## Residuals

- WP-C to WP-F are registered and not started; this document does not claim
  them.
- The report's §7 attribution is corrected above rather than accepted as
  written.
- `agentfindings.md` is git-ignored scratch: it is evidence for this plan, not
  a tracked deliverable, and it is never committed.

## Source verification

2026-12-06 — `agentfindings.md` read directly (507 lines, 26,419 bytes, sections
0–13); the four live-run diagnoses read from their frame captures and text
dumps; the contracts named above read at their symbols, not at line numbers.
