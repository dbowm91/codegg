# LSP IDE Surface Corrective Milestone 001 — Editor LSP Surface Parity

Status: implemented

Repository baseline: `65cc901b9`

Source roadmap:

- `plans/subsystems/lsp-ide-surface-corrective-addendum.md` §3, LSPC001

Applicable ADRs:

- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md`
- `plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md`
- `plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md` (code-action apply only)
- `plans/adrs/ADR-0021-native-editor-completion-read-and-local-edit.md` (Decision 4 bounds completion acceptance)

Primary class: capability

## 1. Objective

Close the editor-side LSP gaps found by the Workorder 8 review at `65cc901b9`:
add type-definition navigation (`gy`), a workspace-diagnostics gesture, and
code-action apply, and record which remaining gaps stay deferred with their
recorded owner decision. Two reviewed items are **not** implemented here because
they conflict with standing decisions:

- Applying completion `additionalTextEdits` is prohibited by ADR-0021 Decision 4
  (no `additionalTextEdits`, no command, no snippets) and listed in its
  `## Deferred` section; a new ADR/workstream is required first.
- A TUI signature-help gesture reverses D4, recorded at
  `crates/codegg-tui/src/components/editor.rs` where the SignatureHelp payload
  arm is explicitly model-only; the daemon read and model tool stay unchanged.

The reference-highlight overlay also remains deferred because no editor overlay
model exists.

## 2. Why this milestone is ready

The daemon read surface, the editor pending-effect machinery
(`EditorPendingEffect::Read`), the LSP panel, and the change review/apply path
exist. This milestone is additive: no daemon authority, capability, or process
owner changes. Each item is verified against current source before it is
implemented; an item that is already satisfied earns a regression test rather
than a change.

## 3. Current implementation evidence

- `crates/codegg-tui/src/editor.rs`: `gy` is
  `EditorPendingEffect::Unavailable` because the read surface lacks
  `textDocument/typeDefinition`; `space d` is `OpenDiagnostics`;
  `space h` is the references read, not a highlight overlay; the
  `LspReadPayloadDto::SignatureHelp` arm at the LSP panel is a no-op recorded
  as model-only by D4.
- `crates/codegg-tui/src/commands/editor.rs`: completion acceptance applies
  only the candidate's single plain-text edit; ADR-0021 Decision 4 prohibits
  applying `additionalTextEdits`.
- `crates/codegg-protocol/src/lsp.rs`: read operations and the signature
  DTOs exist; no workspace-wide diagnostics read was found in this review.
- `crates/egglsp` does not implement `textDocument/typeDefinition`
  (`crates/codegg-protocol/src/lsp.rs` `LspReadOperation` omits it).
- `crates/codegg-tui/src/components/dialogs/lsp.rs` (or the LSP panel) lists
  code-action previews and their diffs; the review found no TUI path that
  applies a selected action.
- `src/lsp/mod.rs::configured_service` and `crates/egglsp` own all requests;
  no new construction path may be added here.

## 4. Invariants that must not regress

- Every LSP read stays warm-only; no UI gesture can start or create a server.
- `Space` mode hint and `PREFIX_LEAVES`/`SPACE_LEAVES` guards stay green;
  a leaf that cannot act says why.
- Code-action and rename application go through the one ADR-0008 preview/apply
  builder; no second apply path.
- Completion acceptance keeps ADR-0021 Decision 4: one plain-text local edit,
  no `additionalTextEdits`, no server command, no snippets, no cross-document
  edits; unsupported variants stay visible with their explanation.
- Signature help stays model-only by D4: the daemon read and `lsp_read` tool
  remain intact, and no TUI gesture is added without reversing that decision.
- `check_lsp_service_identity.py` and every existing LSP test stay green.

## 5. Scope

### In scope

- `LspReadOperation::TypeDefinition` through protocol, daemon, egglsp
  operations, and `gy`.
- A workspace-diagnostics gesture (`space D`), backed by a bounded daemon read
  that reuses the existing diagnostics store or pull route.
- Code-action apply through the existing preview/apply route, or a recorded
  correction with tests if already implemented.
- Focused unit tests in protocol, daemon and TUI.
- Correction of any stale claim in `docs/LSP.md` or `architecture/lsp.md`
  touched by these changes.
- Closure records for the deferred items, naming the owner decision:
  completion `additionalTextEdits` (ADR-0021 Decision 4), TUI signature help
  (D4), and the reference-highlight overlay (no overlay model).

### Explicitly out of scope

- Completion `additionalTextEdits` application (ADR-0021 Decision 4; needs a
  superseding ADR before any work).
- A TUI signature-help gesture or renderer (D4 model-only; needs an owner
  decision reversal).
- Reference highlight overlay (needs an editor overlay model; recorded as
  deferred in the closure record).
- Config-declared languages (LSPC002).
- Formatters, tree-sitter, workspace-trust UI, server downloads.

## 6. Required production changes

### Protocol and DTOs

- `crates/codegg-protocol/src/lsp.rs`: add `LspReadOperation::TypeDefinition`
  if absent; add the workspace diagnostics read shape only if no existing
  bounded request answers it.
- Do not add fields or apply paths for completion `additionalTextEdits`.

### Core/domain

- `src/core/daemon_lsp.rs`: handle the new operation/read with the same
  warm-client resolution, bounded results, and non-enumerating denials.
- `crates/egglsp`: map the operation to the server request and cap locations
  consistently with Definition/Implementation.
- If `egglsp` lacks a `typeDefinition` operation method, add it with the same
  warm-client requirement as the other read operations; never reach
  `get_or_create_client`.

### Frontend or operator surface

- `crates/codegg-tui/src/editor.rs`: replace the `gy` unavailable leaf with
  `EditorPendingEffect::Read(LspReadOperation::TypeDefinition)`; add the
  `space D` leaf and its pending effect.
- `crates/codegg-tui/src/commands/editor.rs`: consume the workspace
  diagnostics result in the LSP panel/box; verify code-action apply uses the
  existing ADR-0008 preview/apply builder; leave completion acceptance and
  signature-help handling unchanged except for tests proving the recorded
  boundaries.
- Tests: editor tests for each gesture and payload; render tests for the
  workspace diagnostics listing and code-action apply; protocol/daemon tests for
  `TypeDefinition` and workspace diagnostics; regression tests recording the
  D4 signature-help no-op and the ADR-0021 refusal of additional edits.

## 7. Ordered work packages

### Work package A — Type definition

Required changes: protocol operation, daemon arm, egglsp mapping, `gy` leaf,
tests. Acceptance evidence: unit tests proving the request is sent to the warm
client and the editor navigates to the returned location; `gy` no longer says
unavailable.

### Work package B — Workspace diagnostics and code-action apply

Required changes: `space D` gesture and bounded read or listing; verify and fix
code-action apply through the existing route; tests. Acceptance evidence:
workspace diagnostics rows render from a daemon result; code-action apply test.

### Work package C — Recorded deferrals

Required changes: no production change for completion `additionalTextEdits`,
TUI signature help, or the reference highlight overlay. Acceptance evidence:
closure record entries citing ADR-0021 Decision 4, the D4 model-only arm in
`crates/codegg-tui/src/components/editor.rs`, and the missing overlay model;
regression tests keep the existing no-op/refusal behavior pinned.

## 8. Failure, cancellation, restart, and contention semantics

A stale server generation, timeout, or not-ready read behaves exactly as the
existing LSP reads do (typed status, no fabricated result). A workspace
diagnostics read that is not ready or unauthorized reports the typed status and
never renders an empty success list.

## 9. Compatibility and migration

Additive protocol variant only; no storage or capability change.

## 10. Required tests

### Focused unit tests

- `cargo test -p codegg --lib daemon_lsp`
- `cargo test -p codegg-tui --lib -- lsp`
- `cargo test -p codegg-tui --lib -- editor`

### Integration tests

- `cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support`

### Negative tests

- No warm server returns NotReady; unauthorized workspace diagnostics request is
  refused with its typed denial; existing completion-acceptance test proves an
  out-of-range edit is refused and the plain completion still applies.

## 11. Required verification commands

```bash
cargo test -p codegg --lib daemon_lsp
cargo test -p codegg-tui --lib -- lsp
cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support
python3 scripts/check_lsp_service_identity.py
scripts/verify.sh quick
```

## 12. Acceptance

- Type-definition navigation, workspace diagnostics, and code-action apply are
  implemented with tests, or each gap is recorded as deferred with its reason.
- Completion `additionalTextEdits` is deferred under ADR-0021 Decision 4; TUI
  signature help is deferred under D4; the reference highlight overlay is
  deferred for the absent overlay model.
- No warm-only invariant or guard is weakened.
- `scripts/verify.sh quick` is green.

## Source verification

**2026-12-21** — inspected `crates/codegg-protocol/src/lsp.rs`,
`src/core/daemon_lsp.rs`, `crates/codegg-tui/src/editor.rs`,
`crates/codegg-tui/src/commands/editor.rs`, `src/lsp/mod.rs`, and
`plans/adrs/ADR-0021-native-editor-completion-read-and-local-edit.md` at
baseline `65cc901b9`.
