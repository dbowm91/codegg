# Daemon LSP Corrective M004 — Closure Status

Status: closing

Source implementation plan:
`plans/implementation/daemon-lsp-corrective/004-signature-help-renderer-removal.md`

Source roadmap: `plans/subsystems/daemon-lsp-corrective-addendum.md` §7 M004, including the
recorded D4 disposition (model-only).

Repository baseline reviewed: `cf2edc632`.

## 1. Executive finding

The producer-less `SignatureHelp` renderer is gone. The milestone is **`closing`, not
`closed`**, for two recorded reasons: acceptance criterion 1 is not met literally, because the
variant is still *named* in an empty exhaustive arm; and WP3's behavioural payload test was not
produced, because the plan's premise that the fake-LSP harness already serves the operation is
false. Neither reason weakens the removal, which was the milestone's only code half.

## 2. Production evidence

Removed, `crates/codegg-tui/src/components/editor.rs`: the 38-line
`Some(LspReadPayloadDto::SignatureHelp { .. })` render arm, which formatted up to eight
signatures, marked the active one against `self.lsp.selected_index`, and printed 'No signature
at this position' when empty.

Removed, `crates/codegg-tui/src/commands/editor.rs` (`lsp_result_count`): the
`Some(LspReadPayloadDto::SignatureHelp { .. }) => signatures.len()` counting arm. That match
already ends `_ => 0`, so the variant now counts zero, which is the truthful answer once nothing
renders it.

Added, `crates/codegg-tui/src/components/editor.rs`: `Some(LspReadPayloadDto::SignatureHelp {
.. }) => {}` in the existing no-op arm group beside `SemanticTokens` and `UnsupportedCapability`,
with a comment recording the model-only disposition.

## 3. Acceptance criteria, item by item

| Criterion (plan §13) | State |
|---|---|
| 1. `SignatureHelp` appears nowhere in `crates/codegg-tui/src` | **not met literally** — two mentions remain, both in the empty arm and its comment (§4) |
| 2. The protocol variant and the daemon's handler are unchanged, and the tool still returns the payload | **structural half met**: `git diff --stat cf2edc632` over `src/core/daemon_lsp.rs`, `src/tool/lsp.rs`, `crates/codegg-protocol/src/lsp.rs`, `crates/egglsp` and `src/core` is empty. The behavioural half was not produced (§5) |
| 3. No keybinding was added for any of the three model-only operations | met — no keymap file was touched |
| 4. `scripts/verify.sh quick` exits 0 | see §6 |

## 4. Recorded deviation — stop condition S2 fired

The enclosing payload match is exhaustive and carries **no wildcard**, so removing the arm
forces the variant to be named somewhere. The plan's S2 says so, reports it, and prefers 'a `_`
arm or restructuring the match' over a stub renderer.

A `_` arm was rejected on primary evidence: the comment immediately above that match records a
deliberate no-wildcard decision — explicit arms are preferred 'so a new payload cannot slip
through unrendered and print "No results"'. A wildcard would disable that protection for every
future payload to record one decision. The empty named arm satisfies I4 ('add nothing that
pretends to handle the variant') and keeps the exhaustiveness property.

The consequence is that AC1 as written is unachievable without weakening the match. AC1 was
**not** rewritten to make the empty arm count as success; this record is the deviation report.

## 5. WP3 was not produced, and the plan's premise for it was wrong

Plan §6/§10 require a test that `lsp_read` still returns a `SignatureHelp` payload 'for a server
that provides one (the fake-LSP harness already serves this operation)'. That parenthetical is
false. Verified:

- `crates/egglsp-test-server/src/main.rs` is a four-line shim calling
  `egglsp::test_support::run_or_exit()`.
- `crates/egglsp/src/test_support.rs` answers only `textDocument/publishDiagnostics`; it has no
  `signatureHelp` handling.
- No test in `tests/lsp_test_support/` or `tests/ide_protocols/` drives `signatureHelp` as a
  payload; the existing `lsp`-tool tests cover only the schema enum member and the
  file/line/column precondition.

Teaching the fake server to serve the operation is an `egglsp` change, and plan §5 puts `egglsp`
out of scope. The two instructions conflict, and the scope exclusion wins: this milestone
therefore rests on the structural evidence in §3 plus the unchanged handler, not on a live
payload test. A future milestone that owns `egglsp` test support can produce WP3.

## 6. Verification

**Pending.** This record is written before the integration gate runs; the parent session owns
`scripts/verify.sh quick`. The verification commands the plan names, and their results, are to be
recorded here when the gate is green. No result is claimed in this section yet, and hosted CI was
not run for this worktree — so even a green local gate is local evidence.

## 7. Dead-code check (plan WP2)

`lsp.selected_index` is **not** dead: nine other render sites in
`crates/codegg-tui/src/components/editor.rs` read it (lines 1717, 1737, 1749, 1795, 1812, 1837,
1863, 1920, 1951), and `crates/codegg-tui/src/commands/editor.rs` uses it for diagnostic
stepping and code-action selection. Nothing was deleted. `truncate_chars` likewise keeps eight
other users in the editor component.
