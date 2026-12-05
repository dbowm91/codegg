# Session Panel Milestone P001 — Panel vitals and truthful metrics

Status: conditionally closed; closure record `plans/closure/session-panel-information-and-snippet/001-status.md` names the unmet condition.
Repository baseline: `7ea5d47b7`

Source roadmap: `plans/subsystems/session-panel-information-and-snippet-addendum.md` §7 P001
Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`

Applicable ADRs:

- ADR-0053 — the projection is the daemon's published read model; this milestone reads it and adds no wire field.
- ADR-0049 — the reasoning vocabulary; the block reports the session's mode with the existing vocabulary and invents no label.
- ADR-0042 — Normal-mode key ownership; this milestone adds no key, so nothing here may move the composer's.
- ADR-0079 — a durable preference write is daemon-owned and carries a revision; this milestone's selection is a display preference and is deliberately global (§10 D3 of the roadmap).

Primary class: capability

## 1. Objective

Give the Session panel a bounded vitals block at the top — status, last-turn age, session identity, model/provider/thinking, a context meter, a cache readout and a speed readout — and a persisted section selection that decides which blocks the panel paints, with every number traceable to a field and every unmeasured fact absent.

The owner answered D1 on 2026-12-04: whole-turn throughput is acceptable, so the speed row is labelled `SPEED (turn)`; an unlabelled rate stays refused.

## 2. Why this milestone is ready

No hard dependency is open. The interfaces it consumes are stable and already shipped:

- `SidebarWidget` owns the line model, the focus model, the collapse state and the render path (`crates/codegg-tui/src/components/sidebar.rs`); this milestone adds a block to `content_lines` and one field for the selection, and changes nothing about focus or activation.
- `App::build_status_summary` already produces the footer's facts from the same sources; the panel reuses it so the two surfaces cannot disagree.
- `preferences`, `KEY_STATUSLINE_SEGMENTS` and `[statusline]` are the shipped precedent for a persisted display selection (`crates/codegg-core/src/storage/preferences.rs`, `crates/codegg-config/src/schema.rs`, `crates/codegg-tui/src/commands/appearance.rs`).
- The projection already carries `input_tokens`, `output_tokens`, `cached_tokens`, `reasoning_tokens` and `context_limit` on `TurnProjection`, and `recent_turns` is bounded and ordered newest-first (`crates/codegg-protocol/src/projection/dto.rs`, `projection/snapshot.rs`).

ADR-0081 is **not** an interface dependency: this milestone stores no snippet.

## 3. Current implementation evidence

- `crates/codegg-tui/src/panels/session.rs` renders `SidebarWidget::render_with_title` with `PanelChrome`; the panel is stateless and has no input mode.
- `SidebarWidget::content_lines` appends every section into one `Vec<Line>` in a fixed order and returns it; `render_with_title` builds it once and uses the same length for the paragraph, the scroll clamp and the scrollbar.
- The session block at the top of `content_lines` prints the title, `id: <8>` and an optional share URL; there is no status, model, context, speed or cache row anywhere in the panel.
- `SessionState` carries `token_in`, `token_out`, `cached_tokens`, `context_tokens` and `context_limit` (`crates/codegg-tui/src/app/state/session.rs`), assigned from turn events (`runtime/app_events.rs`) and reset on a session switch (`app/mod.rs`).
- `build_status_summary` produces the footer's `StatusFacts`; the footer has a byte-identical render test (`components/status_bar.rs`, `the_footer_is_byte_identical_after_the_refactor`) that pins its current output.
- `apply_persisted_preferences` performs the synchronous startup reads for the theme, the model and the statusline before the first frame (`app/mod.rs`); `restore_status_line` is the closest precedent and lives in `commands/appearance.rs`.
- `panels/mod.rs` defines `SidePanelId::Session` / `SidePanelId::Sessions` as two different surfaces; the new block belongs to `Session` only.

## 4. Invariants that must not regress

1. **One line model.** The panel paints one `Paragraph` per frame, from one `content_lines` build. No second painter, no second scrollbar.
2. **One arithmetic site.** The context percentage is computed in exactly one function, called by both the footer and the panel. A test asserts they agree for the same inputs.
3. **Absence is absence.** No percentage without a resolved `context_limit`; no hit rate without a positive input count; no sparkline without at least two samples; no em dash standing in for a measured zero.
4. **An unknown section id never renders.** The stored grammar drops it; a re-save does not reintroduce it.
5. **The footer does not move.** Its rendered row stays byte-identical; the existing test stays green and is not edited.
6. **No key changes.** This milestone adds no key binding; `e` belongs to P003.
7. **The panel still scrolls.** The block does not implement height-dependent truncation; the existing scroll and scrollbar carry a long column.

## 5. Scope

In:

- a `components/session_sections.rs` registry, selection and stored grammar;
- a `SessionVitals` type, its builder, and its painter;
- the context percentage extraction to one site;
- `[session_panel] sections` in `codegg-config`, its catalog registration and the annotated example;
- `KEY_SESSION_PANEL_SECTIONS` and the startup read;
- the block's own tests and one live receipt.

Out:

- the MCP, Skills and Snippets sections (P002, P004);
- the `e` editor and its box (P003);
- any new projection field, request or migration;
- any change to the footer's vocabulary, order or defaults;
- theme work, and any change to `PanelChrome` or the panel's border.

## 6. Required production changes

**Frontend (`crates/codegg-tui`).**

- `components/session_sections.rs` — `SectionSpec { id, label, required, default_on }`, `SPECS`, `SectionId::parse`, `SessionPanelSelection` with order preservation, `stored` / `from_stored`, and `MAX_SESSION_PANEL_SECTIONS` / `MAX_SESSION_PANEL_VALUE_LEN` bounds. Same grammar as `status_segments::selection_from_stored` and a separate vocabulary.
- `components/session_vitals.rs` — the typed facts and the painter. The painter takes facts, the theme, the selection and the width; it returns lines and never reads `App`.
- `app` — `build_session_vitals` next to `build_status_summary`, reading `session_state`, the projection snapshot and `agent_state`.
- `components/status_segments.rs` or `app` — one context-percentage helper, used by both surfaces; the footer's string must not change.
- `components/sidebar.rs` — a `sections` field, `set_sections`, and the block emitted before the existing session/Git rows. The section filter applies to the section list, not to the vitals block.
- `commands/appearance.rs` or a sibling — `commit_session_panel_sections` / `restore_session_panel_sections`, mirroring the statusline pair; `apply_persisted_preferences` calls the restore.
- `app/state/` — no new state beyond the selection on the widget, unless the implementer proves a second owner is needed; if so, stop and report (§14).

**Config (`crates/codegg-config`).**

- `SessionPanelConfig { sections: Option<Vec<String>> }` beside `StatusLineConfig`; `Config.session_panel`; the catalog registration beside `statusline`.

**Core storage (`crates/codegg-core`).**

- `KEY_SESSION_PANEL_SECTIONS` and `parse_session_panel_sections` beside the statusline pair, with the same total grammar and its own caps. Do not reuse `parse_statusline_segments`: its ids are the footer's vocabulary.

**Docs and example.** As §12.

## 7. Ordered work packages

### A. Registry and selection

Intent: the vocabulary and its persistence grammar, testable without a painter.

Changes: `components/session_sections.rs`; unit tests for parse, order, duplicate drop, unknown drop, length cap and required rows.

Acceptance: `cargo test -p codegg-tui --lib session_sections`; a test that `from_stored("vitals,nonsense,todos")` yields exactly `["vitals","todos"]`; a test that a required row cannot be removed; a test that the stored form round-trips the order.

### B. Facts and the absence rules

Intent: every number the block can print is a field, and every absent fact has a named behaviour.

Changes: `SessionVitals` + `App::build_session_vitals`; unit tests for the rules in §4.

Acceptance: a fixture with no session produces no rows (or a single "no session" line, per `content_lines`'s existing absence rule); a fixture with `context_limit = None` produces no percentage and no denominator; a fixture with `cached_tokens = None` produces no hit rate; a fixture with one completed turn produces no sparkline.

### C. One arithmetic site

Intent: the footer and the panel cannot report different percentages for the same numbers.

Changes: extract the percentage computation; call it from both. Do not change the footer's rendered string.

Acceptance: `the_footer_is_byte_identical_after_the_refactor` stays green **unedited**; a new test asserts `panel_percentage(used, limit) == footer_percentage(used, limit)` for a table of inputs, including `limit = 0` and `used > limit`.

### D. The painter

Intent: the block the owner asked for, within a bounded row budget, at 40 and 60 columns.

Changes: label/value rows with the value right-aligned and truncated from the left when it does not fit; an uppercase muted label row per group; one meter row (block glyphs) for context; one sparkline row over at most 24 cells; hairline rules between blocks.

Acceptance: a render test at 100, 60 and 40 columns; a test that the row budget constant equals the number of lines the default selection emits; a test that a 20-row frame still paints the block's first two rows and that the scrollbar extent equals the content length.

### E. Persistence

Intent: the selection survives a restart and a failed read never blocks a launch.

Changes: config type and catalog; the preference key and parser; the restore in `apply_persisted_preferences`; the commit path (no UI yet — the config file is the first surface).

Acceptance: a round-trip test that writes, rebuilds the app and reads the same selection; a test that a missing row keeps the configured seed; a test that a corrupt value keeps the seed and logs; a test that an unknown id in the seed is dropped at paint.

### F. Docs and receipt

Intent: the block's measurement basis is written down where a user and an implementer will look.

Changes: `architecture/tui.md` (the block contract, one row per fact with its source and its absence rule), `docs/tui.md` (what the block shows), `codegg.example.jsonc` (`[session_panel]`), and the receipt.

Acceptance: `cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc` exits zero; the receipt exists with two frames.

## 8. Failure, cancellation, restart and contention semantics

- A missing or unreadable preference row keeps the configured seed. A read error logs and keeps the seed; a display preference never fails a launch.
- A corrupt stored value parses to its known ids; unknown ids are dropped.
- A failed write leaves the live selection changed, matching `commit_status_line`: a rollback would contradict what the user sees.
- A session switch does not clear the selection: it is a display preference, not session state.
- The block never reorders itself by height. A short frame scrolls.
- No contention: one writer (`App`), one key.

## 9. Compatibility and migration

- The config key is additive with a serde default. Verify that a config containing `[session_panel]` does not make an older build reject the file, and record the answer; `[statusline]` answered the same question and is the precedent.
- The preference key is new; an absent row is the default.
- No wire change, no migration, no reinterpretation of stored data.
- The footer's stored selection is untouched; the panel's parser refuses a footer id by construction.

## 10. Required tests

Focused:

- `components/session_sections.rs`: every grammar rule above.
- `components/session_vitals.rs`: the four absence rules, the width rules, the row budget.
- `app`: the builder's source selection for each fact, including the case where the projection snapshot is absent.

Integration:

- a restart round-trip for the selection;
- a config-file round-trip through `Config::load` and `save_global`.

Render:

- a new `tui_render` member `session_panel` painting the block at 100, 60 and 40 columns, and a 20-row frame;
- the footer's byte-identical test, unchanged.

Non-regression:

- `cargo test -p codegg-tui --lib status_segments` and the `status_line` tests unchanged;
- the sidebar's focus, activation and scroll tests unchanged.

## 11. Required verification commands

    cargo test -p codegg-tui --lib session_sections
    cargo test -p codegg-tui --lib session_vitals
    cargo test -p codegg-tui --lib status_segments
    cargo test -p codegg-tui --test tui_render -- session_panel
    cargo test -p codegg-config
    cargo test -p codegg-core --lib preferences
    cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `architecture/tui.md` — the panel's block contract: the fact table from the roadmap §4, the absence rule per row, and the one-arithmetic-site rule.
- `docs/tui.md` — what the Session panel shows and, for each readout, what it measures.
- `docs/cli.md` — no change (this milestone adds no command).
- `codegg.example.jsonc` — `[session_panel]` with its ordered ids.

## 13. Acceptance criteria

1. With a session and a completed turn, the panel's top block shows status, last-turn age, session id, model with provider and thinking level, a context meter with used and limit, a cache hit rate with read and new counts, and a speed readout labelled as whole-turn throughput.
2. With no resolved context limit, no percentage and no denominator appear.
3. With no cached count, no hit rate appears.
4. With fewer than two completed turns, no sparkline appears.
5. With the selection set to a subset in the config file, only those blocks paint, in that order, after a restart.
6. A stored id this build does not know never paints.
7. The footer's rendered row is unchanged, proven by its existing test running unedited.
8. The panel still scrolls to the last line of a long column, and its scrollbar extent equals the content length.
9. `codegg.example.jsonc` validates.

## 14. Stop conditions

Report rather than proceed if:

- `StatusFacts` cannot gain the typed numbers without changing the footer's rendered output. Stop, quote the byte-identical test, and propose the helper extraction instead of rewriting the footer.
- the selection cannot live on `SidebarWidget` without a second owner for the same value. Stop and name the two owners.
- the block cannot be painted inside one `content_lines` build without a second `Paragraph` or a second scrollbar.
- a required fact turns out to be absent from every source in §3. Do not derive it; report the gap and the field that would be needed.
- the config catalog rejects an unknown top-level key in an older build. Record it and stop before shipping the example.

## 15. Closure evidence required

- the test names and their results for §10, with the exact commands from §11;
- two stored frames at 150x45 and 240x45 from an isolated daemon home, under `plans/closure/session-panel-information-and-snippet/receipts/`, one with a session and one at first launch;
- the answer to the older-build config question (§9);
- the row-budget constant and the test that pins it;
- a closure record at `plans/closure/session-panel-information-and-snippet/001-status.md` listing every criterion above as met or not met.

## 16. Handoff notes

- Read `components/sidebar.rs`'s `content_lines` and `render_with_title` before editing. The line model is built once per frame on purpose; a second build is a measured regression the file already counts.
- The session block is currently the first thing `content_lines` pushes. Insert the vitals block above it rather than rewriting the existing rows; the existing tests address those rows.
- `build_status_summary` is the single builder the footer uses; read it before adding a second derivation of the same fact.
- Do not add a key, a box or a `Dialog` variant here. P003 owns the gesture; this milestone ships a preference with the config file as its first surface.
- The panel's absence rule already exists (`no session`); do not invent a second one for the block.
- A field named in §3 that turns out to be unassigned is a finding to report, not a gap to fill with a default. `session_state.mcp_servers` is the roadmap's example of exactly that.
