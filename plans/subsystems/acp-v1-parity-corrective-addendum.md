# ACP v1 Parity Corrective Addendum

Status: **closed 2026-12-22** — ADR-0109 accepted 2026-12-21; ACPC001–ACPC003
closed with the live stdio receipt and attributed harness results.

Repository baseline: `65cc901b9`.

Parent roadmap:

- `plans/subsystems/agent-runtime-model-adaptation-acp-roadmap.md` — closed;
  this addendum's corrective work is tracked separately, as its own §1 requires.

Related ADRs:

- `plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md` —
  **accepted 2026-12-21**, the gate for ACPC001 and ACPC002.
- `plans/adrs/ADR-0001-programmatic-tool-execution-authority.md` — unchanged.

## 1. Purpose and ownership boundary

The Workorder 8 ACP review at `65cc901b9` verified the adapter is a thin stdio
bridge over native daemon sessions and found the gaps below. This line closes
them: a permission bridge, accepted `resource_link` prompt blocks, truthful
capability negotiation, projection event mapping, explicit refusals, harness
baseline attribution, and a live stdio receipt.

It owns `src/acp.rs` and its tests, the harness fixtures under
`dev/harness_lab/tests` that assert ACP behavior, and the ACP docs. It does not
own the daemon protocol, permissions registry, scheduler, projections, or a second
runtime; client-supplied MCP servers stay refused.

## 2. Findings carried from the review

- Permission pending cancels the prompt with `-32011`; no
  `session/request_permission` is sent.
- `prompt_text` refuses `resource_link` blocks.
- `sessionCapabilities` is missing; `session/set_mode` returns `-32601`;
  `session/list` returns `-32601`.
- Projection `ToolStarted`/`ToolCompleted` are no-ops; tool calls omit
  `kind`, `content`, `locations`, `rawInput`; plan/usage/commands/mode
  updates are never emitted.
- Non-empty `mcpServers` are silently ignored.
- The harness suite is red at the baseline (3 failures + 9 errors, 6 skipped);
  one failure is `resolve_acp_agent_index` rejecting a selectable agent.

## 3. Milestones

| Milestone | Status | Plan |
|---|---|---|
| ACPC001 — permission bridge and prompt content blocks | closed | `plans/implementation/acp-v1-parity-corrective/001-permission-bridge-and-prompt-blocks.md` |
| ACPC002 — capability truth, session methods and event mapping | closed | `plans/implementation/acp-v1-parity-corrective/002-capability-truth-and-event-mapping.md` |
| ACPC003 — harness attribution, live drive receipt and docs | closed 2026-12-22 (`plans/closure/acp-v1-parity-corrective/003-status.md`) | `plans/implementation/acp-v1-parity-corrective/003-harness-attribution-and-live-receipt.md` |

## 4. Completion definition

ACPC001–ACPC003 are implemented with their tests and a live stdio receipt under
`/Users/davidbowman/projects/screenshots/workorder8/receipts/acp-live/`. The
harness suite is either green or every remaining failure is recorded with its
baseline attribution; no failure is hidden.

## Source verification

**2026-12-21** — inspected `src/acp.rs`, `architecture/acp.md`,
`crates/codegg-cli/src/main.rs`, `crates/codegg-cli/tests/cli_protocols`,
`dev/harness_lab/supervisor.py`, and `dev/harness_lab/tests` at
baseline `65cc901b9`.

**2026-12-22** — inspected `plans/closure/acp-v1-parity-corrective/001-status.md`–`003-status.md`,
the receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/acp-live/`,
`plans/registry.md`, and the ACPC001–ACPC003 implementation plans at head
`65cc901b9` with uncommitted Workorder 8 changes; ran `scripts/verify.sh quick`
(151 guards passed, 0 failed).
