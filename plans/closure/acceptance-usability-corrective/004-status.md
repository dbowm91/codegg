# Acceptance and usability corrective A004 — Closure Status

Status: **conditionally closed**

Source implementation plan:

- `plans/implementation/acceptance-usability-corrective/004-connection-surface-truthfulness.md`

Source subsystem roadmap:

- `plans/subsystems/acceptance-usability-corrective-addendum.md#5-milestones`

Repository baseline reviewed: `88e3a79ba2c82ca1c560ab108477b360be5a53bb`
(branch `feat/auto-20261128-eff72923`)

Implementation commits or pull requests: none — the change set is uncommitted
on this tree. The gate results in §4 were measured on the tree that carries
this record.

## 1. Executive finding

The connection surface tells the truth. The `/connect` notice paints its
endpoint once with no escape debris, `/models` says which connection its list
belongs to, and a refusal names the connection instead of a UUID.

D1 was taken as recommended: the prose link is its visible text with the theme's
link style, and no terminal hyperlink is written into the cell buffer. The
premise the plan asked the implementer to confirm before choosing the repair is
now measured rather than assumed, and the measurement is in §4: with the
pre-repair builder restored, the buffer-level test fails painting
`See ]8;;https://example.invalid/linkhttp`, so the `ESC` is dropped by the cell
buffer and the OSC parameters become characters — and because the wrapper
survives into the wrap logic, the URL is also repeated and broken mid-word.
That one failure is the reported symptom and both of the defects behind it.

Criterion 4 is **partial**, and this record states it rather than rounding it
up: a disabled and a moved connection are refused by display name, and a
**missing** connection is refused by id because there is no row left to read a
name from. §10 records what closing it would cost, and that gap is why the
status is conditional rather than closed.

The lane that produced this milestone's frames also exposed a defect that is
**not** part of this milestone: two consecutive turns render the second answer
with the first answer's text in front of it. It is recorded in §10, it is
outside §5's scope, and it is not attributable to this change set.

## 2. Requirement-to-evidence matrix

| WP / criterion | Requirement | Evidence | Result |
|---|---|---|---|
| A | The escape is gone from the rendered buffer | `crates/codegg-tui/src/components/messages.rs::link_span` builds a styled span from the visible label only; `wrap_osc8` is deleted and all four call sites use `link_span`. | pass |
| A | A URL appears exactly once, whole, with no `]8;;` | `assistant_prose_link_uses_visible_text_in_the_rendered_buffer` renders into a real `ratatui::buffer::Buffer` and asserts no `ESC`, no `]8;;`, exactly one row containing the URL, that row containing it once, and `visible_rows.join(" ") == body`. | pass |
| A | The wrap-atomicity property is kept, on visible text | The third and fourth assertions above are that property: the whole URL in one row and the prose intact across the wrap. The escape-survival assertion it replaces was protecting a defect. | pass |
| A | The test is able to fail against the unfixed tree | §4: restored the pre-repair builder, the test failed with the exact debris. This is the plan's own WP-A acceptance evidence. | pass |
| B | Two same-kind connections render two distinguishable headers | `model_header` reads the registration key (`KIND · NAME`); `bound_model_offers_every_active_connection_of_its_kind` and `unbound_model_rows_list_every_connection_and_start_on_the_focused_one` assert both `opencode_go · alpha` and `opencode_go · beta` in one rendered box. | pass |
| B | Each row commits the connection drawn above it | `same_kind_connection_rows_commit_their_own_address`: row 0 commits `opencode_go:alpha/model`, row 1 `opencode_go:beta/model`. | pass |
| B | One connection of a kind keeps the bare address | `a_kinds_only_connection_keeps_the_bare_address`. | pass |
| B | A row no model string can address keeps the bare key | The `is_grammar_safe_name` guard in the address builder; a row under an unparseable name keeps the key rather than emitting an unparseable string. | pass |
| B | No new wire field | The header and the sessionless list read `SessionSelectionDto`, `ProviderConnectionSummaryDto` and the existing `ProviderConnectionList` response. | pass |
| C | A disabled connection is refused by display name | `pinned_connection_state_message`; test `a_disabled_pin_is_refused_by_the_connection_name`. | pass |
| C | A moved revision is refused by display name | `SelectionUpdateOutcome::StaleRevision::current_connection_name`; test `a_moved_revision_is_refused_by_the_connection_name`. | pass |
| C | A missing connection is refused | `pinned_connection_missing_message`; test `a_missing_pin_says_the_row_is_absent`. The sentence says the row is absent and carries the id, because no name exists to read. | **partial** |
| C | No refusal is only a UUID | Two of the three classifications name the connection; the third has no name available. `a_pin_with_no_name_is_refused_by_the_id_once` covers the empty-name case in the naming path. | **partial** |
| D | A `/connect` notice frame at 150x45 and 240x45 | `a4-connect-alpha-150x45.png`, `a4-connect-beta-240x45.png`, and the four notice assertions in the receipt. | pass |
| D | A `/models` frame with two same-kind connections distinguished by name | `a4-models-150x45.png` and the assertion `the picker names both at 240x45`. | pass |
| 1 | A rendered assistant message shows the URL once and no `]8;;` | WP A; measured both ways in §4. | pass |
| 2 | The notice proves it at 150x45 and 240x45 | Lane assertions `the notice paints no escape debris`, `the notice paints its endpoint once`, `each notice keeps one endpoint at 240x45`. | pass |
| 3 | Two active connections of one kind render two distinguishable `/models` headers | WP B. | pass |
| 4 | A disabled, moved or missing connection is refused by display name | Disabled and moved by name; missing by id. | **partial** |
| 5 | `scripts/verify.sh full` is green on the closing tree | §14. | pass |

## 3. Production implementation evidence

**The prose link** (`crates/codegg-tui/src/components/messages.rs`). `wrap_osc8`
returned `\x1b]8;;<url>\x07<text>\x1b]8;;\x07` and its four call sites handed that
string to the renderer. It is replaced by `link_span(text, theme)`, which builds
a styled span from the visible label. Paths, file references and the tool-output
link treatment are untouched: only the builder changed, not the call sites.

**The picker** (`crates/codegg-tui/src/components/dialogs/model.rs`). The header
reads `KIND · NAME`. `build_model_rows` offers one row per active connection of
a kind in every state; `row_is_current` decides the single row that carries the
tick (committed address first, then the id with the bound connection);
`row_rank` orders the cursor (current, then bound, then focused, then position);
and `initialize_selection` takes `min_by_key((row_rank, position))`.

**The sessionless picker load**
(`crates/codegg-tui/src/commands/session_selection.rs`,
`crates/codegg-tui/src/app/mod.rs`). A `/models` opened with no session asks the
daemon for `ProviderConnectionList` directly — connection identity is not a
session fact — through `start_model_dialog_connections`,
`ModelDialogConnectionsLoad`/`Loaded` and `apply_model_dialog_connections`.

**Two defects the live lane found, repaired here.** Both are the same
false-surface class this milestone owns, and both were invisible to the unit
tests as written:

1. A successful selection write completed with
   `SessionSelectionLoaded { connections: Vec::new(), models: Vec::new() }`. That
   completion is applied by `set_connection_context`, so a write against a kind
   of two connections **emptied the picker's connection list**: the two rows
   collapsed to one, both lost their qualified address, and the next turn
   resolved the bare ambiguous id. It now completes with
   `TuiCommand::SessionSelectionLoad`, so a write's receipt is the write and the
   dialog's next state is the authoritative load. Test:
   `a_successful_selection_update_reloads_the_connection_catalog`.
2. `App::apply_model_select_persisted` reloaded the authoritative context only
   on **error**, so `bound_connection_id` stayed stale after a successful
   commit and the tick followed the old connection. It now reloads on success
   too.

**The sentences** (`src/core/session_selection.rs`,
`src/core/daemon_turns.rs`). `pinned_connection_state_message` and
`pinned_connection_missing_message` are the one owner of the pin refusals, and
`SelectionUpdateOutcome::StaleRevision` carries the connection's display name, so
the `selection_revision_conflict` sentence names it with the id as a
parenthetical detail. A `DurableModelSelection::RevisionMoved` classification
still does not refuse a turn — it falls through with the submitted model string
— and that is deliberate: changing it would change a turn, which is outside
this milestone's presentation-only scope.

## 4. Verification executed

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib -- assistant_prose_link_uses_visible_text_in_the_rendered_buffer
python3 scripts/codegg_a2a3a4_lane.py
```

### Results

- `scripts/verify.sh quick`: **145 guards passed, 0 failed** in 77.9 s, then
  `Quick verification passed.`
- The live lane: **29 assertions, 0 failed**, 9 frames, at 150x45 and 240x45.

### The unfixed-tree measurement, run for this record

`link_span` was temporarily restored to the pre-repair builder (a raw span
carrying `ESC ]8;;<url> BEL`), the test was run, and the file was restored
byte-identically (SHA-256 `e8cddeac379e…` before and after; `cargo fmt --check`
clean afterwards). The run:

```text
test components::messages::tests::assistant_prose_link_uses_visible_text_in_the_rendered_buffer ... FAILED
rendered rows must not contain OSC-8 parameters:
  ["See ]8;;https://example.invalid/linkhttp", "details; then continue with more text",
   "beyond this line.", "", "", "", "", ""]
test result: FAILED. 0 passed; 1 failed
```

Three facts are in that output: the `ESC` is gone (the buffer dropped it), the
parameters are painted as characters, and the visible text is both repeated and
broken mid-word (`linkhttp`). On the restored tree the same test passes, and the
`codegg-tui` library target reports 3734 tests.

The closing full gate is recorded in §14 as a dated amendment, measured on the
tree that carries this record.

## 5. Invariant review

- **The visible URL text is never truncated or repeated by the link markup.**
  Asserted directly: one row contains the URL, once, and the joined visible rows
  equal the body.
- **A wrap never splits a link's visible text in a way that loses characters.**
  The same two assertions are that property.
- **No new escape sequence is written into the cell buffer.** `link_span` emits
  no `ESC`, and the test asserts the rendered rows carry none.
- **The connection name is the label; the UUID is a detail.** True for the pin
  state and the revision conflict; the missing-row sentence is the named
  exception, recorded in §10.
- **No `#[allow]`, no weakened guard, no removed test without a same-property
  replacement.** The one test removed is `assistant_prose_keeps_an_osc8_auto_link_whole_across_a_wrap`,
  whose property is re-asserted on visible text by its replacement.

## 6. Failure and recovery review

Presentation only: nothing here changes a stored selection, a turn or a
credential. A notice for a failed connect is unchanged. A restart repaints from
the same fields. The one behavioural repair in this milestone is the selection
completion, and its failure mode is the safe one: a completion that cannot load
the catalog leaves the dialog as it was rather than emptying it.

## 7. Migration and compatibility review

No wire, storage or config change. A URL that previously carried a terminal
hyperlink no longer does; that is the deliberate consequence of D1 and is
recorded in `architecture/tui.md`, so the contract and the code agree.

## 8. Security review

Removing the escape emission also removes a class of output that could carry
terminal control sequences derived from model output into the cell buffer: a URL
in assistant prose can no longer contribute an `ESC` byte to the screen. No
secret is printed by any sentence here. The lane ran in an isolated `HOME`,
`XDG_*`, `TMPDIR` and `CODEGG_DAEMON_HOME` under `/private/tmp` against a loopback
stub with no provider credential present.

## 9. Documentation and operations

- `architecture/tui.md` — no OSC-8 in the cell buffer, the link affordance, and
  the dated `## Source verification` note.
- `architecture/provider.md` — refusals name the connection.
- `docs/providers.md` — what a name looks like on the surface.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Criterion 4 is met for a disabled and a moved connection and **not** for a missing one: `pinned_connection_missing_message` says the row is absent and carries the id, because the session row stores only the id and the connection row is gone. | An operator whose pin points at a deleted row reads an id they cannot act on, which is exactly the complaint A004 answers elsewhere. The sentence does say what happened, so it is not misleading — only unnamed. | Closing it needs the connection's display name cached on the session row (a schema change) or read from a durable record that survives deletion. Both are outside A004 §9, which excludes wire and storage change; it needs its own plan. |
| low | The picker lists every active connection of a kind with the model list of the connection whose catalog was loaded, and the daemon refuses a model a connection does not publish at the write. | A row can name a model the chosen connection will refuse. | None: A002 §5/§6 ask for both connections to be listed and A004 §6 forbids a per-connection catalog field. The refusal is by name and comes from the authority. |
| **high, carried — outside this milestone's scope** | **The live transcript accumulates assistant text across turns.** Two consecutive prompts render as `LANE_OK_p1` then `LANE_OK_p1LANE_OK_p2`; a third renders all three. The **durable** rows are correct — the lane's session holds four assistant messages, each with one part and its own marker — so the defect is in the live transcript, not in storage. | Every answer after the first shows the previous answers glued in front of it. A reader cannot tell which turn produced which text, and the text grows without bound across a session. | Its own corrective plan. Recorded here because this milestone's lane observed it; no A002–A004 criterion covers it, and §5's scope does not reach the transcript surface. |

No critical, high or medium finding remains.

## 11. Roadmap disposition

Milestone **conditionally closed**. The condition is criterion 4's naming gap for
a **missing** connection: it is a low-severity, structurally bounded gap whose
remedy is a schema change this milestone excludes by its own §9, and it is named
rather than carried silently. Closing it needs one owner decision — allow the
durable name (a storage addition with its own plan), or accept the id for a row
that no longer exists and amend the criterion.

The high-severity transcript finding in §10 is **not** this milestone's
condition: it belongs to the main transcript surface, predates this change set,
and is carried for its own corrective plan.

## 12. Registry updates

- `plans/registry.md`: the `Acceptance and usability corrective` row for A004
  moves from **ready** to **conditionally closed**, naming the condition, the
  frames, the buffer measurement and the carried transcript finding.
- `plans/subsystems/acceptance-usability-corrective-addendum.md` §8 records the
  same status in its milestone table.
- No other row changes: nothing registered depends on A004 as a hard edge.

## 13. Source verification

2026-12-09 — the four work packages, the buffer measurement, the picker, the two
lane-found repairs and the three sentences were checked on this tree. The plan is
`plans/implementation/acceptance-usability-corrective/004-connection-surface-truthfulness.md`,
the contract is `architecture/tui.md` and `architecture/provider.md`, and the
lane's receipt is named in §2 WP D.

## 14. Closing gate — 2026-12-09

`scripts/verify.sh full` was run on the tree that carries this record and ended
with `Full verification passed.` and `FULL_EXIT=0`; the log is
`/tmp/a234-full2.log`.

| Stage | Result |
|---|---|
| Guards, tier `all` (145 plain + 117 self-tests) | **262 passed, 0 failed** in 331.2 s |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo nextest run --workspace --locked --profile ci` | **18,591 tests run: 18,591 passed, 12 skipped** in 429.407 s |
| Bounded feature pass, library selector | 107 tests run: 107 passed, 5,357 skipped |
| Bounded feature pass, two binaries | 137 tests run: 137 passed |

The first full run on this tree **failed**, and this record keeps that rather
than reporting only the green re-run: `cargo clippy -D warnings` rejected
`clippy::type_complexity` on the four-element row tuple in the A003 re-point
test (`src/core/eggpool.rs`). The repair is a type alias plus a one-line
description, not an `#[allow]`. `scripts/verify.sh quick` was also green on this
tree: **145 guards passed, 0 failed** in 77.9 s.

These closure-record and registry edits do not change code; the gate measured
the production and test tree described above.
