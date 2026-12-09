# Acceptance and Usability Corrective A004 — The connection surface tells the truth

Status: ready for handoff
Repository baseline: `88e3a79ba` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/acceptance-usability-corrective-addendum.md#5-milestones`
Long-term requirements:

- `plans/000-long-term-specification.md` (user-visible surfaces, no misleading output)
- `plans/001-terminology-and-domain-model.md` (provider connection identity is its name)

Discovered by: the 2026-12-09 acceptance review of `current_issues.md` item 3
("incorrect URL is shown here"). Depends on: A002 (soft — its names make the `/models` header
meaningful). The escape repair is independent and may land first.

Applicable ADRs: none new. This is a presentation repair inside the accepted TUI contract.

Primary class: capability (what the operator reads matches what happened)

## 1. Objective

Three sentences the connection surface prints become true: the `/connect` notice shows its endpoint
once with no escape debris; `/models` says which connection its list belongs to; a refusal names the
connection instead of a UUID.

## 2. Why this milestone is ready

- The notice text is already correct at the source: `connect_success_message` returns one endpoint.
- The name already travels to the client: `SessionSelectionDto::Selected` carries a
  `ProviderConnectionSummaryDto` with `display_name`, and the connection list carries it too.
- The defect is localized to how prose is turned into spans and to two labels; no wire or storage
  change is involved.

## 3. Current implementation evidence

- `crates/codegg-tui/src/components/dialogs/connect.rs::connect_success_message` builds
  `"<name> connected on <endpoint> — catalog loaded (<n> models); …"` — one endpoint, plain text.
- `crates/codegg-tui/src/runtime/command_dispatch.rs::record_completion_message` pushes that string
  as a `MessageRole::Assistant` message with a single `MsgPart::Text`, so it is rendered by the
  assistant-prose path.
- `crates/codegg-tui/src/components/messages.rs::wrap_osc8` returns
  `"\x1b]8;;<url>\x07<text>\x1b]8;;\x07"`, and the prose link builder uses it for every URL match
  and every path match.
- The screen shows the consequence: `proof-rekey-alpha-150x45.png` (2026-12-07) paints
  `[8::https://opencode.ai/zen/go/v1https://opencode.ai/zen/go/v1]8::`. The working explanation is
  that a ratatui cell buffer drops zero-width graphemes, so the `ESC` never reaches the terminal and
  the OSC parameters are painted as text; the implementer must confirm that with a buffer test
  before choosing the repair.
- The current test `assistant_prose_keeps_an_osc8_auto_link_whole_across_a_wrap`
  (`components/messages.rs`) asserts the escape survives into the rendered `Line`, so the defect is
  pinned by a test rather than merely unobserved.
- `crates/codegg-tui/src/components/dialogs/model.rs` builds its group header from the provider
  segment of `provider/model` and its rows from the model name. It never reads
  `SessionSelectionDto::Selected.connection.display_name`, and `SelectedModelDto` carries only
  `connection_id`.
- `src/core/session_selection.rs` builds the disabled/credential-missing sentences from the
  connection id, e.g. `Connection '<uuid>' … is disabled.`

## 4. Invariants that must not regress

- The visible URL text is never truncated or repeated by the link markup.
- A wrap never splits a link's visible text in a way that loses characters.
- No new escape sequence is written into the cell buffer (the renderer cannot carry one).
- The connection name is the label; the UUID is a detail, never the whole message.
- No `#[allow]`, no weakened guard, no removed test without a same-property replacement.

## 5. Scope

In: the prose link builder and the one test that pins it; the `/models` connection label; the
connection refusal sentences; the frames that prove each.

Out: A002's grammar and registry; A003's re-point; terminal-native hyperlinks (see D1); transcript
layout, wrapping policy or colour work beyond removing the escape.

## 6. Required production changes

### Decision D1 — the link affordance (recommended: style only, no terminal hyperlink)

Recommended: drop the OSC-8 emission and render a URL as its visible text with the theme's link
style. A ratatui buffer holds symbols per cell, so a zero-width `ESC` cannot survive to the
terminal; carrying a real hyperlink would need an out-of-band writer this pass does not own. If the
owner wants real terminal hyperlinks, stop and report: that is a renderer contract change and needs
its own plan.

### Frontend — prose

- Replace `wrap_osc8` with a visible-text link span. Keep the property the old test protected — a
  link's text does not break mid-token across a wrap — expressed on the visible text.
- Replace the escape-survival assertion with a buffer-level assertion: no rendered row contains
  `]8;;`, and the URL appears exactly once in the row that carries it.
- Delete no other link behaviour: paths, file references and the tool-output link treatment keep
  their current labels.

### Frontend — the model picker

- When the session is bound, the header reads the provider and the connection's display name, e.g.
  `opencode_go · alpha`. When unbound, it reads the focused connection from the loaded connection
  list. A kind with one connection reads as it does today plus that connection's name only if the
  name differs from the provider label — decide once and keep it stable.
- No new wire field: the data is already in `SessionSelectionDto` and the connection list.

### Core — refusal text

- `ConnectionNotSelectable`, `RevisionMoved` and `ConnectionMissing` sentences name the display name
  and the state, with the UUID kept as a parenthetical detail at most. The typed code is unchanged.

## 7. Ordered work packages

### A — The escape repair

Intent: no escape debris, one visible URL.
Acceptance evidence: a buffer test that renders a URL-bearing assistant message and asserts no
`]8;;`, exactly one occurrence of the URL, and the full link text across a wrap; shown failing
against the current tree before the repair.

### B — The picker label

Intent: two same-kind connections are distinguishable in `/models`.
Acceptance evidence: a widget test with two `ProviderConnectionSummaryDto` rows of one kind and two
distinct headers; a frame with both.

### C — The named refusal

Intent: an unusable connection is named.
Acceptance evidence: message tests for all three classifications asserting the display name.

### D — The live frames

Intent: the reported symptom is gone on screen.
Acceptance evidence: a `/connect` notice frame at 150x45 and 240x45 with the endpoint painted once
and no escape bytes; a `/models` frame with two same-kind connections distinguished by name.

## 8. Failure, cancellation and restart semantics

Presentation only: nothing here changes a stored selection, a turn, or a credential. A notice for a
failed connect is unchanged. A restart repaints from the same fields.

## 9. Compatibility and migration

No wire, storage or config change. A URL that previously carried a terminal hyperlink no longer
does; that is the deliberate consequence of D1 and must be stated in `architecture/tui.md`.

## 10. Required tests

The buffer escape test; the wrap-atomicity test rewritten against visible text; the picker header
test; the three refusal message tests. Every new test shown able to fail against the unfixed tree.

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
CARGO_BUILD_JOBS=2 scripts/verify.sh full
cargo test -p codegg-tui --lib
```

## 12. Documentation updates

`architecture/tui.md` (no OSC-8 in the cell buffer; the link affordance), `architecture/provider.md`
(refusals name the connection), `docs/tui.md` if it describes hyperlinks.

## 13. Acceptance criteria

1. A rendered assistant message containing a URL shows the URL exactly once and no `]8;;` bytes.
2. The `/connect` notice proves it at 150x45 and 240x45.
3. Two active connections of one kind render two distinguishable `/models` headers.
4. A disabled, moved or missing connection is refused by display name.
5. `scripts/verify.sh full` is green on the closing tree.

## 14. Stop conditions

Report rather than improvise when: the repair needs a new renderer escape path; the owner wants real
terminal hyperlinks; the picker needs a new protocol field; or a guard has to be weakened.

## 15. Closure evidence required

`plans/closure/acceptance-usability-corrective/004-status.md` with the matrix, the frames and the
registry row updated in the same commit.

## 16. Handoff notes

`components/messages.rs` is one of the largest files in the TUI and its link builder has four call
sites; change the builder, not the call sites. Re-run the wrap family, not only the new test.
