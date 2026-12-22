# ACP v1 Parity Corrective Milestone 001 — Closure Status

Status: **closed** (2026-12-21)

Source implementation plan:

- `plans/implementation/acp-v1-parity-corrective/001-permission-bridge-and-prompt-blocks.md`

Source subsystem roadmap:

- `plans/subsystems/acp-v1-parity-corrective-addendum.md#3-milestones`

Applicable ADR:

- `plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md` — **accepted 2026-12-21**

Repository baseline reviewed: `65cc901b9` (the changes remain uncommitted).

Implementation commits or pull requests:

- None — no commit was requested in this scope.

## 1. Executive finding

ACPC001 is complete. The adapter emits `session/request_permission`, maps all
four native choices, and fails closed on cancellation, error, invalid choice,
timeout, duplicate request and failed outbound write. `prompt_text` accepts
bounded `resource_link` blocks as display text without fetching a URI and
rejects named unsupported blocks. The obsolete `-32011` termination path is
removed. Focused ACP unit tests (32), the CLI protocol test (1) and the CLI
policy test (1) pass after the concurrent LSP compile block cleared.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Emit `session/request_permission` and map all four options | `src/acp.rs` `permission_request_frame`, `permission_response_decision`; `permission_request_and_response_mapping_are_fail_closed` | pass | `cargo test -p codegg --lib acp`: 32 passed. |
| Fail closed on cancelled, error, invalid, timeout, duplicate and failed send; clean pending requests on cancel/close/disconnect | `src/acp.rs` `run`, `deny_pending_permissions`, `cancel_if_ready`, `send_permission_request`; `a_prompt_has_only_one_pending_permission_and_timeout_is_bounded` | pass | One pending permission per prompt; second denied and cancelled; outbound write failure denies and requests cancellation. |
| Accept bounded `resource_link`; reject named unsupported blocks; never fetch a URI | `src/acp.rs` `prompt_text`; `resource_links_become_bounded_prompt_text_without_fetching`, `accepts_text_prompt_and_rejects_named_unsupported_blocks`, `rejects_oversized_prompt` | pass | No URI fetch or filesystem read path exists. |
| Remove obsolete `-32011` path | static search in `src/acp.rs` and `architecture/acp.md` | pass | No matches. |
| Documentation reconciled | `architecture/acp.md` | pass | Permission bridge, fail-closed cases and resource-link behavior documented; stale line-number and size claims removed. |

## 3. Production implementation evidence

`src/acp.rs::run` dispatches permission responses, tracks one pending request
per prompt, handles expiry, denies a second request, and fails closed when the
outbound frame cannot be written. `permission_response_decision` maps selected
options and treats cancellation, JSON-RPC error and invalid choices as denial plus
turn cancellation. `prompt_text` converts `resource_link` blocks into bounded
display text and does not open their URIs. `deny_pending_permissions` and
`cancel_if_ready` cover session close, cancellation, terminal completion and
connection teardown. Native permission authority stays in the daemon through
`PermissionRespond`; the adapter never resolves permissions locally.

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg --lib acp
cargo test -p codegg-cli --test cli_protocols acp
cargo test -p codegg-cli --bin codegg acp_policy
rustfmt --check src/acp.rs
python3 scripts/check_no_session_named_refusals.py
```

### Results

- `cargo test -p codegg --lib acp`: 32 passed, 0 failed.
- `cargo test -p codegg-cli --test cli_protocols acp`: 1 passed.
- `cargo test -p codegg-cli --bin codegg acp_policy`: 1 passed.
- `rustfmt --check src/acp.rs`: passed.
- `scripts/verify.sh quick` ran on the final tree after ACPC003: 151 guards passed, 0 failed, and `cargo check --workspace --locked` passed.

## 5. Invariant review

- Native permission authority remains in the daemon via `PermissionRespond`.
- One pending permission per prompt; a duplicate is denied and cancels the prompt.
- Resource links are bounded display text only; no adapter-side fetch exists.
- An outbound write failure attempts native denial and turn cancellation before
  returning the transport error.
- No `-32011` path remains.

## 6. Failure and recovery review

Response cancellation, JSON-RPC error, invalid choice and timeout select native
`deny` and request turn cancellation. Session cancel/close, `$/cancel_request`,
terminal completion and connection teardown call pending-permission cleanup.
A write failure on `session/request_permission` denies the native request, requests
cancellation and propagates the transport error.

## 7. Migration and compatibility review

No ACP-specific native schema migration is introduced. Existing
`PermissionRespond` choices carry the native answer. The wire change adds one ACP
client request and accepts `resource_link`; named unsupported blocks remain
explicit errors.

## 8. Security review

Tool and path fields are bounded before emission; a resource-link URI is never
fetched. Native authorization remains authoritative and no adapter-side
permission resolution exists.

## 9. Documentation and operations

`architecture/acp.md` documents the permission bridge, fail-closed cases,
resource-link behavior and current helper surface. No stale line-number claims or
obsolete `-32011` behavior remains.

## 10. Unresolved findings

None for ACPC001. ACPC003's live receipt and the pre-existing harness
`agent_trust_unanswered` fixture errors are recorded there.

## 11. Roadmap disposition

ACPC001–ACPC003 closed. ACPC003's live receipt and harness attribution are
recorded in `003-status.md`.

## 12. Registry updates

`plans/registry.md` records ACPC001–ACPC003 closed.

## Source verification

**2026-12-21** — inspected `src/acp.rs`, `architecture/acp.md`, and
`plans/adrs/ADR-0109-acp-permission-bridge-and-explicit-refusals.md`; ran the
commands above at baseline `65cc901b9` with uncommitted changes.
