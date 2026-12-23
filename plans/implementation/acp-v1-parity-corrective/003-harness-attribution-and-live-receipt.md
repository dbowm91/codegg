# ACP v1 Parity Corrective Milestone 003 — Harness Attribution, Live Drive Receipt and Docs

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/acp-v1-parity-corrective-addendum.md` §3, ACPC003

Applicable ADRs:

- `plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md`

Primary class: polish

## 1. Objective

Attribute the harness suite failures against a clean baseline, drive the ACP
adapter live over stdio proving the new behavior, and reconcile the ACP docs and
closure records.

## 2. Why this milestone is ready

ACPC001 and ACPC002 implement the behavior to prove. The harness suite and
`dev/harness_lab/supervisor.py::AcpClient` are the drive seams.

## 3. Current implementation evidence

`python3 -m unittest discover -s dev/harness_lab/tests` reported 680 ran,
3 failures, 9 errors, 6 skipped at the baseline. At least one failure is
`session/prompt` rejecting `-32602 "requested CodeGG agent is not selectable"`
from `resolve_acp_agent_index`; the others are unattributed.
`architecture/acp.md` describes `src/acp.rs` as 1,695 lines (actual 2,497)
and its line citations are stale.

## 4. Invariants that must not regress

- No harness test is deleted or weakened to make the suite pass; a test that
  encodes the old `-32011` cancellation is updated to assert the bridge.
- `architecture/acp.md` is corrected against source, with a new dated
  `## Source verification`; symbols replace line numbers where they move.
- The receipt records its exact HEAD, binary SHA-256, and driver SHA-256.

## 5. Scope

### In scope

- Baseline attribution: run the harness suite before any fix (or reuse the
  recorded baseline at `65cc901b9`) and record every failure/error name with
  its cause. Fix the ACP-caused failures in this line; record the rest.
- A live stdio driver and receipt under
  `/Users/davidbowman/projects/screenshots/workorder8/receipts/acp-live/`
  using `dev/harness_lab/supervisor.py::AcpClient` or a direct NDJSON driver.
- Update `architecture/acp.md` and add closure records
  `plans/closure/acp-v1-parity-corrective/001-status.md`–`003-status.md`.

### Explicitly out of scope

- Client-supplied MCP servers, multimodal content, ACP v2.

## 6. Required production changes

### Tests and fixtures

- Update harness fixtures that assert the old permission cancellation to assert
  `session/request_permission` and the native response; record the baseline
  names in the closure record.
- If a harness failure is an adapter bug, fix it in `src/acp.rs` with a unit
  test. If it is a fixture drift for a nonstandard field, fix it with a
  recorded attribution.

### Live drive

The receipt driver must prove, at minimum:

1. `initialize` returns protocolVersion 1 and the advertised capabilities.
2. `session/new` with an absolute cwd creates a native session; a non-empty
   `mcpServers` returns `-32602`.
3. `session/prompt` with a text block and a `resource_link` block completes a
   turn (use a deterministic fixture or configured test provider; record the
   provider note in provenance).
4. A permission-gated tool produces `session/request_permission`; the driver
   answers `allow_once`; the turn continues and completes.
5. `session/list` returns the session; `session/set_mode` accepts the
   advertised mode.
6. Every stdout line is a JSON-RPC frame; no log lines appear on stdout.

### Documentation

- Fix `architecture/acp.md` method table, capability advertisement, event
  mapping, and its stale size/line claims; add the new permission bridge and
  refusals; add a dated `## Source verification`.

## 7. Ordered work packages

### Work package A — Baseline attribution and harness fixes

Acceptance evidence: the exact baseline failure/error list in the closure
record, the fixed ACP-caused ones, and the remaining names with reasons.

### Work package B — Live receipt

Acceptance evidence: driver, captures, provenance, and exit 0 in the receipt
directory.

### Work package C — Docs and closure

Acceptance evidence: updated `architecture/acp.md` and closure records.

## 8. Failure, cancellation, restart, and contention semantics

If no configured provider/model is available in the sandbox, the driver records
that environment fact and uses `dev/harness_lab`'s deterministic fixtures
instead, never claiming a model turn was made.

## 9. Compatibility and migration

None.

## 10. Required tests

### Integration tests

- `python3 -m unittest discover -s dev/harness_lab/tests`
- `cargo test -p codegg --lib acp`
- `cargo test -p codegg-cli --test cli_protocols acp`
- `cargo test -p codegg-cli --bin codegg acp_policy`

### Live drive

- The receipt driver under `/Users/davidbowman/projects/screenshots/workorder8/receipts/acp-live/`.

## 11. Required verification commands

```bash
cargo test -p codegg --lib acp
cargo test -p codegg-cli --test cli_protocols acp
cargo test -p codegg-cli --bin codegg acp_policy
python3 -m unittest discover -s dev/harness_lab/tests
scripts/verify.sh quick
```

## 12. Acceptance

- Baseline attribution is recorded, ACP-caused harness failures are fixed, the
  live receipt exits 0, the docs are corrected, and quick is green.

## Source verification

**2026-12-21** — inspected `src/acp.rs`, `architecture/acp.md`,
`dev/harness_lab/supervisor.py`, and `dev/harness_lab/tests` at baseline
`65cc901b9`.
