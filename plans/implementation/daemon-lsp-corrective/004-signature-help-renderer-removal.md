# Daemon LSP Milestone 004 — Remove the Producer-Less SignatureHelp Renderer

Status: ready for handoff
Repository baseline: `cf2edc632` (2026-11-29)

Source roadmap: `plans/subsystems/daemon-lsp-corrective-addendum.md` §7 M004 (including the recorded D4 disposition)

Long-term requirements:

- `plans/000-long-term-specification.md` — the LSP operation-ownership clause.
- `plans/001-terminology-and-domain-model.md` — `### LSP`.

Applicable ADRs:

- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md` (accepted).

Primary class: **polish**.

## 1. Objective

Delete the TUI's `SignatureHelp` renderer. `Declaration`, `DocumentHighlight` and `SignatureHelp`
are model-only by owner decision (D4, recorded 2026-11-28): the daemon serves them, the `lsp_read`
tool reaches them, and no TUI gesture exists for any of the three. A renderer with no producer is
a claim about a capability rather than the capability, so it goes.

## 2. Why this milestone is ready

- The disposition is recorded and needs no further decision.
- The removal is bounded: two sites, both read, neither of them a producer.
- The protocol variant and the daemon's handling **stay**, so nothing the model depends on
  changes.

## 3. Current implementation evidence

`LspReadPayloadDto::SignatureHelp` appears exactly twice in the whole TUI tree, and both are
consumers:

| Site | Role |
|---|---|
| `crates/codegg-tui/src/components/editor.rs` | the renderer: formats up to eight signatures, marks the active one, honours `self.lsp.selected_index`, prints 'No signature at this position' when empty |
| `crates/codegg-tui/src/commands/editor.rs` (`lsp_result_count`) | a counter: `signatures.len()` for the result-count line |

Neither requests the payload. Nothing in the TUI constructs a `SignatureHelp` read, so the
renderer's arms are unreachable in a running TUI, and the result count can only ever be zero for
that variant.

## 4. Invariants that must not regress

- **I1 the protocol variant stays.** `LspReadPayloadDto::SignatureHelp` is part of the model-facing
  surface; removing it would remove a capability the model uses.
- **I2 the daemon keeps serving it.** `lsp_read` still answers `SignatureHelp` for a position
  that has one.
- **I3 no keybinding is added.** D4 says no TUI gesture for the three operations; adding one
  here would contradict a recorded decision.
- **I4 the TUI keeps compiling exhaustively.** If the match arms are removed and the match has no
  wildcard, add nothing that pretends to handle the variant.

## 5. Scope

**In:** the two sites; any helper that becomes dead as a result; the roadmap's M004 status and
its closure record.

**Out:** the protocol, the daemon, `egglsp`, the `lsp_read` tool, and any TUI keybinding.

## 6. Required production changes

**`crates/codegg-tui/src/components/editor.rs`.** Remove the `Some(LspReadPayloadDto::
SignatureHelp { .. })` arm. If the enclosing match is exhaustive over the payload enum, the
remaining arms plus the existing `None`/wildcard handling must still compile; do not add an arm
that renders an empty signature block.

**`crates/codegg-tui/src/commands/editor.rs`.** Remove the `SignatureHelp` arm from
`lsp_result_count`. The match already ends in `_ => 0`, so a payload of that variant counts zero
— which is the truthful answer once nothing renders it.

**Dead helpers.** The renderer may have left a selection index (`self.lsp.selected_index`) used
only by that arm. Check before deleting: the LSP panel's selection may be shared with other
payload kinds. Remove only what becomes unreachable, and let the compiler's dead-code warnings
find it rather than a grep.

## 7. Ordered work packages

**WP1 — remove the two arms.** Acceptance: neither file mentions `SignatureHelp`; the TUI builds.

**WP2 — sweep the leftovers.** Acceptance: no unused field or helper remains; `clippy -D warnings`
is clean, which is the check that catches an orphaned field an `#[allow]` would hide.

**WP3 — prove the model path.** Acceptance: a test that `lsp_read` still returns a
`SignatureHelp` payload for a server that provides one (the fake-LSP harness already serves
this operation), so the removal provably touched only the renderer.

**WP4 — record.** Acceptance: the roadmap's §7 M004 status moves to closed on its closure record.

## 8. Failure, cancellation, restart, and contention semantics

None. No runtime path is added or altered; the removed code was unreachable.

## 9. Compatibility and migration

None. The wire shape, the tool surface and the protocol are unchanged; a client that never
received this payload still never receives it.

## 10. Required tests

- The daemon/tool test from WP3, using the existing fake-LSP harness.
- `cargo test -p codegg-tui` — the editor component and command families, which is where a
  broken match would surface.
- No new test asserts the *absence* of a renderer: absence is proven by the compiler and by the
  grep in WP1, and a test that greps source is a guard in the wrong place.

## 11. Required verification commands

```bash
cargo test -p codegg-tui
cargo test -p codegg --lib tool::
cargo test -p egglsp
cargo fmt --all -- --check
scripts/verify.sh quick
```

## 12. Documentation updates

The LSP addendum §7 M004 and §12 — the disposition stays as written; add that the renderer
removal landed. `docs/tui.md` if it mentions a signature popup. The registry row.

## 13. Acceptance criteria

1. `SignatureHelp` appears nowhere in `crates/codegg-tui/src`.
2. The protocol variant and the daemon's handler are unchanged, and the tool still returns the
   payload.
3. No keybinding was added for any of the three model-only operations.
4. `scripts/verify.sh quick` exits 0.

## 14. Stop conditions

- **S1.** A third occurrence appears — a producer that constructs a `SignatureHelp` read in the
  TUI. Stop: the disposition assumed there is none, and a producer changes the answer from
  'remove the renderer' to 'wire the producer'.
- **S2.** Removing the arm breaks a match that has no wildcard, so the variant must be named
  somewhere. Report it; the honest fix is a `_` arm or restructuring the match, not a stub
  renderer.
- **S3.** A test asserts the signature text renders. That test is testing a capability the
  project decided not to have; delete the test with the renderer and record it, rather than
  keeping the renderer to keep the test green.

## 15. Closure evidence required

`plans/closure/daemon-lsp-corrective/004-status.md`: the two removed sites with their diffs; the
grep proving zero remaining references; the WP3 payload test; the confirmation that protocol,
daemon and tool are untouched; `verify.sh quick` labelled local. `conditionally closed` without
hosted CI.

## 16. Handoff notes

This is the smallest plan in the workstream and the easiest to over-execute. The temptation is to
'finish' D4 by adding the three keybindings the disposition declined; do not. The decision is
that the terminal has no render surface for these results, and the renderer's removal is what
makes the tree agree with the decision.
