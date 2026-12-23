# LSP IDE Surface Corrective Addendum

Status: **closed 2026-12-22** — ADR-0090 accepted 2026-12-11; LSPC002 closed
2026-12-21; LSPC001 and LSPC003 closed 2026-12-22 with a live editor receipt.

Repository baseline: `65cc901b9`.

Parent roadmaps:

- `plans/subsystems/config-declared-languages-roadmap.md` — M001 is the
  extensibility milestone; this addendum carries its implementation and closure.
- `plans/subsystems/daemon-lsp-frontend-convergence-roadmap.md` — closed; this
  line does not reopen it.
- `plans/subsystems/tui-editor-helix-capability-parity-roadmap.md` — closed;
  this line does not reopen it.

Related ADRs:

- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md` —
  **accepted 2026-12-11** (Option A).
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md`,
  `plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md`,
  `plans/adrs/ADR-0088-lsp-reads-are-project-scoped.md` — unchanged.
- `plans/adrs/ADR-0008-lsp-preview-apply-authorization-and-runtime-ownership.md` — the write boundary
  for code-action and rename application.

## 1. Purpose and ownership boundary

Workorder 8 Goal 2 asks whether the LSP server is used by the surfaces a
standard IDE uses, whether it is verified working in the text editor with
tui-test, which languages ship, and how easy it is to add a new language. This
addendum covers the editor-side surface corrections and makes the language
catalog configuration-declared per ADR-0090.

It owns `crates/codegg-tui/src/editor.rs` LSP gestures and renderers,
`crates/codegg-protocol/src/lsp.rs` read operations that are missing,
`crates/codegg-tui/src/commands/editor.rs` apply paths, the language catalog
implementation of config-declared-languages M001, and the LSP docs and skill.

It does not own: process admission or the live-server budget (closed convergence
line), LSP server implementations, tree-sitter, formatters, or workspace-trust UI.

## 2. Findings carried from the review at `65cc901b9`

- `gy` is an explicit `Unavailable` leaf because the read surface has no
  `textDocument/typeDefinition`.
- `space h` is bound to the references **read**, not Helix's reference
  highlight overlay; no highlight overlay exists.
- Signature help has a daemon read shape but no TUI renderer or gesture; the
  daemon-side renderer was deliberately removed by M004 of the closed
  daemon-lsp-corrective line.
- `space a` lists code-action previews and their diffs, but no TUI path applies
  a selected action; disabled/command-only actions are shown with their reason.
- Completion acceptance does not apply the server's additional text edits
  (`crates/codegg-tui/src/commands/editor.rs`).
- There is no workspace diagnostics gesture (`space D`).
- Languages are compile-time only: 42 `LspServerDef`s and a static extension
  table; `LspRule::Active.extensions` exists and is never read;
  `codegg doctor lsp` constructs a disabled stub.
- Existing LSP suites recorded in the closed sessionless-IDE closure: 25 + 77 +
  77 passing at `ecf4ce8cb`; not rerun in this review.

## 3. Milestones

| Milestone | Status | Plan |
|---|---|---|
| LSPC001 — Editor LSP surface parity (`gy`, workspace diagnostics, action apply; completion `additionalTextEdits`, TUI signature help and reference highlight recorded as deferred) | closed 2026-12-22 (`plans/closure/lsp-ide-surface-corrective/001-status.md`) | `plans/implementation/lsp-ide-surface-corrective/001-editor-surface-parity.md` |
| LSPC002 — Config-declared languages M001 (`languages.toml`, catalog, doctor report) | closed 2026-12-21 (`plans/closure/config-declared-languages/001-status.md`) | `plans/implementation/config-declared-languages/001-languages-toml-and-the-language-catalog.md` |
| LSPC003 — Live editor receipt with a real language server, docs and skill | closed 2026-12-22 (`plans/closure/lsp-ide-surface-corrective/003-status.md`) | `plans/implementation/lsp-ide-surface-corrective/003-live-editor-receipt-and-documentation.md` |

## 4. Non-goals

- No new LSP server implementation, no auto-download for a configured server, no
  hot reload, no tree-sitter, no formatter execution, no workspace-trust UI.

## 5. Completion definition

LSPC001 and LSPC002 are implemented with their tests; a live receipt in the TUI
with a configured real server (rust-analyzer on this host, or a deterministic
language-server fixture where absent) proves hover, definition, diagnostics and
the newly wired gestures; `scripts/verify.sh quick` is green; and the docs and
skill are reconciled with dated source verification.

## Source verification

**2026-12-21** — inspected `crates/egglsp/src/server.rs`,
`crates/egglsp/src/language.rs`, `crates/egglsp/src/config.rs`,
`crates/codegg-protocol/src/lsp.rs`, `crates/codegg-tui/src/editor.rs`,
`crates/codegg-tui/src/commands/editor.rs`, `src/lsp/mod.rs`,
`docs/LSP.md`, and `plans/closure/sessionless-ide-surface-corrective/004-status.md`
at baseline `65cc901b9`.

**2026-12-22** — inspected `plans/closure/lsp-ide-surface-corrective/001-status.md`–`003-status.md`,
the receipt at `/Users/davidbowman/projects/screenshots/workorder8/receipts/lsp-live/`,
`plans/registry.md`, and the LSPC001–LSPC003 implementation plans at head
`65cc901b9` with uncommitted Workorder 8 changes; ran `scripts/verify.sh quick`
(151 guards passed, 0 failed).
