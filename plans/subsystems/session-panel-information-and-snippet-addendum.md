# Session panel information architecture and snippets (corrective addendum)

Status: active — five milestones: P002 and P005 closed; P001, P003 and P004 conditionally closed on the conditions their records name. P004's two live defects — the pointer activation and the unproven delete confirmation — are fixed and reproduced at both widths; what remains is that four of its gates are test-evidenced only.

Long-term references:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`

Related ADRs:

- ADR-0081 (accepted 2026-12-04, revision 3) — the snippet store, its identity, and the one shared format type. P004 no longer waits on it; P005's upstream member in `eggstack/snip-it` is published as `snip-format 0.1.0` and consumed here as a revision pin.
- ADR-0053 (accepted) — the projection this panel reads is daemon-published; the panel adds no second read model.
- ADR-0049 (accepted) — the reasoning vocabulary the vitals block reports.
- ADR-0042 (accepted) — Normal-mode key ownership. The `e` editor is opened from a focused panel, which must keep consuming every key.
- ADR-0079 (accepted) — a durable preference write is daemon-owned and carries a revision. §10 D3 records why the panel's own selection is nevertheless global.

Supersedes, in the narrow part named here:

- Work package E of `plans/implementation/tui-absence-and-box-behaviour-corrective/001-truthful-absence-and-first-paint.md` owns "the session panel's live sections are legible when idle". P001 is a strict superset of that legibility work for the top of the panel, so it sequences after B001 and does not re-do it: B001 keeps acceptance criterion 7 for the section bodies.

## 1. Purpose and ownership boundary

Owns: what the Session panel shows above and between its live sections, in what order, and with what measurement basis; the section set and its persistence; the one command that fills the panel and the composer with user text.

Specifically:

1. a vitals block — status, turns, last-turn age, session identity, model/provider/thinking, a context meter, speed, cache;
2. MCP, Skills and Snippets sections beside the existing todos, subagents and jobs;
3. a section registry with a persisted selection, edited on the panel with `e` and adopting the `/statusline` mechanism;
4. `/snippet` — one box that lists, adds, edits, deletes and inserts, plus snippet rows on the panel that insert into the composer.

Does not own: `SidebarWidget`'s focus, collapse and activation model; the projection's contents beyond the named additions a milestone requires; MCP configuration or connection control; the composer's editor semantics; the footer's segment registry; theme palettes; `/tasks`, `/sessions` or the panel manager.

The owner's request, verbatim (2026-12-04): "the whole upper right with how it displays session, model/thinking, context, speed, cache are good to adopt with the screenshot as reference"; "we should add mcp, skills and prompts section to session panel as in the screenshot"; "we have a similar build in our session panel for todos and jobs (though these can be made to look more in line with these screenshot references)"; "lets adopt this same mechanism for the session panel ... with the 'e' key used to edit"; and the `/snippet` specification, including "selecting the title and enter should insert the full snippet into the composer" and "this should work the same way with the session panel".

## 2. Work classification

### Invariants

- A number states what it measures. An unmeasured fact is absent, not zero.
- A section id this build does not know never renders and never survives a re-selection.
- A snippet is content: it paints sanitised, inserts literally, and never becomes a command, a path or an authority.
- One writer per store: the panel selection has one owner (`App`) and the snippet corpus has one owner (the daemon).
- The panel keeps `SidebarWidget`'s row model. The new surfaces add lines and one activation; they do not fork the focus model.

### Capabilities

- the vitals block; MCP, Skills and Snippets sections; the `e` editor; `/snippet` with add, edit, delete and insert from both surfaces.

### Infrastructure

- `PanelSection` registry and selection; `SessionVitals` facts; the snippet store, its migration and its three requests; `ArgumentSource::SnippetTitles`.

### Polish

- the label/value column, the meter, the sparkline, hairline separators, the block spacing.

## 3. Non-goals

- Merging the Session panel with `/tasks` or `/sessions`. `SidePanelId::Session` is the projection panel; `/tasks` is the project WorkOrder view; `/sessions` is the switcher. The owner confirmed the todo checklist is the "tasks" they meant, and `App::set_todos` already mirrors it.
- Rebuilding the panel's focus, collapse or activation set. The new sections are lines in the existing model, and §6 constrains where they may sit.
- A per-project snippet scope, snippets with placeholders or arguments, snippet import, export or sharing.
- Any change to `/statusline`'s box, keys or preference key. The panel reuses the mechanism, not the surface.
- New wire fields beyond the ones §4 names as absent, unless a milestone's exit conditions require one; a milestone that needs one says which and why.
- Theme work. The screenshots' palette is not adopted; the block structure is.

## 4. Current state

**The panel.** `panels/session.rs` renders `SidebarWidget::render_with_title`, which draws `PanelChrome` and then one `Paragraph` built by `content_lines(area.width)`, with a scrollbar and a hover tooltip. The order is fixed inside that function: session title and `id: <8>`, then `Git`, `Config`, `Goal`, `Plan`, `Todos (n)`, `Subagents (n)`, `Jobs (n)`, `MCP Servers`, then the changed-file, tool-program and agent-run sections, then `Convergences (n)`. There is no right-aligned value column, no meter, no sparkline, and no separator beyond a blank line. `Session` is the panel's title (`SidePanelId::label`); `Sessions` labels the separate `/sessions` switcher.

**MCP is structurally present and permanently empty.** The widget has `set_mcp_servers(Vec<(String, String)>)`, a `McpServer(usize)` focus target, a hover tooltip and a render arm that prints `MCP Servers` with a status glyph. `app/render.rs` calls `set_mcp_servers(self.session_state.mcp_servers.clone())` every frame. In this tree `session_state.mcp_servers` is only ever constructed empty (two `Vec::new()` initialisers in `app/mod.rs`); no event path assigns, pushes to or extends it, and `/mcp` builds its rows from the same field (`app/modal.rs`). The section is therefore present in the code and absent in every state this build can produce. P002's first task is to establish whether a daemon path exists; it must not invent one.

**Skills exist; a loaded set does not.** `agent_state.snapshot.skills` is the `AssetRegistry` (`src/skills/registry.rs`): `effective: Vec<EffectiveSkill>` with `name`, `description`, `source_kind`, `precedence_rank`, `workspace_depth` and `shadowed_alternatives`, plus `diagnostics`. `commands/skills.rs` reads exactly that. No loaded-set field or event exists — `loaded_skills` has no match in `src/` — so the screenshot's "0 Loaded" has no source here. The section can list what is available and must not print a loaded count.

**Snippets do not exist.** `commands/prompt.rs` is session-create continuation, `assets/prompts/` are generated agent prompts, and `components/editor.rs`'s "snippet" is an LSP completion reason.

**What the metrics can and cannot say.**

| Fact | Source today | Verdict |
|---|---|---|
| status | `build_status_summary` to `StatusKind` | available |
| turns | — | absent: `recent_turns` is a bounded window (at most 32), not a total |
| last-turn age | `TurnProjection.updated_at`, `Session.time_updated_at` | available |
| session id | `Session.id`; the panel already shortens to 8 | available |
| model, provider | `agent_state.current_model` as `provider/model` | available |
| thinking | the session's reasoning mode | available |
| context used and limit | `session_state.context_tokens` and `context_limit`; `TurnProjection.input_tokens` and `context_limit` | available |
| cache read and hit rate | `cached_tokens` on the session and on `TurnUsage` and `TurnProjection` | available; the rate needs `input_tokens > 0` |
| cache write | — | absent: no cache-creation field on `TurnUsage`, `TurnProjection` or `CoreEvent::TurnCompleted` |
| speed | `output_tokens` and `started_at` / `updated_at` per completed turn | numeric but wall-clock, not decode |
| sparkline series | `recent_turns`, newest first, bounded to 32 by `MAX_PROJECTION_RECENT_TOOLS` | available over the window only |

**The `/statusline` mechanism this line copies.**

- `components/status_segments.rs`: `SPECS` (id, label, slot, `default_on`, `pinned`), `SegmentId::parse` (an unknown id cannot become a segment), a selection that preserves order, and `compose(facts, selection)`.
- `components/dialogs/status_line.rs`: the box. Space toggles, `J`/`K` reorder within a slot, `Enter` commits, `Esc` returns the opened selection, `i`/`a` enter the shared filter, and every gesture repaints a preview of the composed line.
- `commands/appearance.rs`: `dispatch_statusline` mounts it from the live facts; `commit_status_line` adopts the selection and writes `KEY_STATUSLINE_SEGMENTS` plus a `[statusline] segments` config mirror; `revert_status_line` restores; `restore_status_line` reads at startup; a failed write leaves the display changed, deliberately.
- `components/list_filter.rs`: NOR/INS, `j`/`k`, arrows, `PageUp`/`PageDown`, `i`/`a`, a three-rung Esc ladder and a 48-character cap. It does **not** bind `Ctrl+U` or `Ctrl+D`, and `h`/`l` are not list keys anywhere — they are left and right in boxes that have a horizontal axis (`files`, `diff`, `run_detail`, `connection_selection`).
- Ephemeral-only mode: `App::set_preferences` is refused in `AppMode::RemoteCore`, so in socket mode the config mirror is the durable half of any selection.

## 5. Target architecture

- **Two blocks, one line model.** The panel keeps one `Vec<Line>` painter. The vitals block is a bounded sequence of rows at the top; the sections follow, separated by a hairline rule rather than a blank line. Nothing below the vitals changes what the existing sections paint.
- **Facts are typed and built once.** `SessionVitals` is built by `App` from the same sources `build_status_summary` already reads. The percentage is computed in one place and consumed by both the footer and the panel, so the two cannot disagree. The painter formats; it never derives.
- **A section registry, modelled on the footer's.** `components/session_sections.rs` holds `SPECS` (id, label, required, `default_on`), a `SessionPanelSelection` that preserves order and refuses an unknown id, and the same `stored`/`from_stored` grammar as the footer's selection — but a separate vocabulary, so a stored footer id can never land in the panel.
- **The vitals block is itself a section** (`vitals`), and so is each existing block (`goal`, `plan`, `todos`, `subagents`, `jobs`, `mcp`, `skills`, `snippets`, `files`, `programs`, `runs`, `convergences`). A section id names a block the painter already knows how to draw; the registry decides presence and order, not content.
- **The editor is a box, and it applies live.** `e` on a focused Session panel opens a box built on the same `ListFilter`, with the same four gestures. Two differences from `/statusline`, both deliberate: a toggle changes the live selection immediately (the owner's "this should occur immediately on the session panel"), and the box renders a preview in the panel's own order, so the result is visible while the panel itself is covered. `Enter` persists; `Esc` restores the selection the box opened with. The alternative — an in-place edit mode on the panel — was rejected because `panels/session.rs` states the panel has no input mode of its own, and a box is already the app's mechanism for a list of toggles.
- **Insertion is one intent.** A snippet insertion is one `TuiMsg` that writes the body into the composer's `ComposerText` at the caret. The box and the panel row both return it, so there is one insertion path and neither surface owns a copy of the text.

## 6. Dependency graph

    ADR-0081 (snippet store)
            |
            v
    P001 vitals and section registry ----> P004 snippets: store, /snippet, panel rows
       |                                        ^
       +--> P002 MCP and Skills sections        |
       |         (hard: the registry)           |
       +--> P003 the section editor on e -------+
                 (hard: edits the registry;
                  interface: a section set worth editing)

P001 is a hard gate for P002, P003 and P004, because all three add sections or edit the selection. P004 additionally needs ADR-0081 accepted; it can be written before that and not handed off.

## 7. Milestones

### P001 — The vitals block measures what it reports

Class: capability.

Objective: the top of the Session panel reports status, last-turn age, session identity, model/provider/thinking, a context meter, a cache readout and a speed readout, each traceable to a field, with an absent fact absent.

Dependencies: none.

Deliverable boundary: a new `components/session_sections.rs` (registry, selection, stored grammar), a `SessionVitals` type and `App::build_session_vitals`, the painter (a new `components/session_vitals.rs` or a documented block inside `sidebar.rs`), `[session_panel]` in `codegg-config` with its catalog registration, `KEY_SESSION_PANEL_SECTIONS`, and the startup read beside `restore_status_line`.

User value: the panel answers "where am I, what is running, how much room is left, what did it cost" without opening a box.

Exit conditions: a render test at 40 and at 60 columns; an unresolved `context_limit` renders no percentage and no denominator; absent `cached_tokens` renders no hit rate; zero completed turns renders an em dash and no sparkline; an unknown stored id is dropped; the selection round-trips through a restart; one arithmetic site is asserted by a test that the footer and the panel agree; a live receipt at 150x45 and 240x45 stored under `plans/closure/session-panel-information-and-snippet/receipts/`.

Deferred: MCP, Skills and Snippets rows; the `e` editor; any turn total on the wire.

### P002 — MCP and Skills sections state what is true

Class: capability.

Objective: the panel lists MCP servers with a state and a count that matches its rows, and lists effective skills with their source, bounded, without inventing a loaded count.

Dependencies: P001 (hard).

Deliverable boundary: the MCP source, established first and then wired, because `session_state.mcp_servers` has no writer in this tree; the skills read from `agent_state.snapshot.skills`; both painted through the P001 registry, both bounded with an honest total.

Exit conditions: a test that the MCP header's count equals its rows by state; a test that a missing or failed MCP read renders a sentence rather than `0 Enabled` or an empty list; a test that the skills section is bounded and reports its total; a test that no loaded count is printed; a live receipt with one MCP server configured and one directory without.

Deferred: connect, disconnect or any MCP action; skill content preview; a loaded-skill source.

### P003 — The section editor on `e`

Class: capability.

Objective: `e` on a focused Session panel opens the section box; space toggles, `J`/`K` reorder, `Enter` persists, `Esc` restores, and the panel reflects every gesture before `Enter`.

Dependencies: P001 (hard); P002 (interface: a section set worth editing).

Deliverable boundary: `commands/session_panel.rs`, `components/dialogs/session_panel_sections.rs`, a `DialogType` and `Dialog` variant, two `TuiMsg` variants, the panel's `handle_key` arm and a `composer_hints` entry, and two additions to the shared filter — `Ctrl+U`/`Ctrl+D` as `KeyOutcome::Page` for every list box, and `h`/`l` as page movement in this box only, read before the filter in Normal mode.

Exit conditions: gesture tests mirroring `status_line`'s (toggle, required-row refusal, `J`/`K` move within a block, `Enter` carries the ids, `Esc` returns the opened ids); a test that `e` is consumed by the panel and never reaches the composer; a test that the live selection already equals the committed one on `Enter`; a test that `h`/`l` are text in Insert mode; the hint row names `e`.

Deferred: reordering live rows inside a section; per-section options.

### P004 — Snippets: one store, one box, one insertion path

Class: capability.

Objective: `/snippet` lists, adds, edits and deletes titled snippets; a selected title inserts its body into the composer; a Snippets section on the panel does the same from a row.

Dependencies: ADR-0081 accepted 2026-12-04 (hard, satisfied); P001 (interface: the registry its section rides).

Deliverable boundary: the `user_snippets` migration and store; `SnippetList`, `SnippetUpsert` and `SnippetDelete`; `ArgumentSource::SnippetTitles`; the `/snippet` catalog descriptor with its forms; the box (title list, `a`/`e`/`d`, a title and body editor, NOR/INS filter, `h`/`j`/`k`/`l`, `Ctrl+U`/`Ctrl+D`); one composer-insertion intent; the panel's `snippets` section with an insert activation.

Exit conditions, as the owner specified: `/snippet` opens the box with the standard grammar; `a` adds with a title; `e` edits; `d` deletes; `/snippet ` lists `add`, `delete`, `edit` and the titles; `/snippet add` opens the add box; `/snippet edit ` exposes the titles for filtering; `/snippet <title>` inserts the body; a panel row inserts the body; a title that matches more than one record refuses with the count and the ids rather than picking one; an over-bound body is refused, never truncated; the store survives a daemon restart; an older daemon's unknown-request refusal renders "snippets unavailable".

Deferred: per-project scope, placeholder expansion, and the snip-it TOML codec with its import and export surface (P005).

### P005 — snip-it interop: one shared type, import and export

Class: capability, compatibility. Cross-repository.

Objective: make the record one definition compiled into both products, and move a corpus between `snp` and this daemon without losing a field.

Dependencies: ADR-0081 accepted 2026-12-04 (hard, satisfied); the upstream `snip-format` member (hard, `eggstack/snip-it`, satisfied at `0e44178`); P004 (the store the import writes to).

Deliverable boundary, upstream first: add the `snip-format` workspace member to `eggstack/snip-it` — `Snippet`, `Snippets` and the serde alias table, `serde` as its only dependency, `edition = "2021"`, `rust-version = "1.89"`, no I/O, no TOML call, no id repair — and have snip-it's `src/library/model.rs` re-export the types so its own call sites do not move. Then, in this repository: the pinned git dependency in `codegg-core`; an import entry point and an export entry point; the `/snippet` surface that reaches them; a report that names every refused record and the field that refused it. No subprocess call to `snp` (ADR-0081 Options F and H3).

Exit conditions: the upstream member builds under 1.89 and carries only `serde`; snip-it's own suite still passes with the re-export; a library written by `snp 1.3.2` and one written by main both import; every one of the eleven fields is preserved; an unknown key is ignored rather than fatal; imported ids are unchanged; duplicate descriptions are accepted; a duplicate id is refused with the id; a file mixing `[[Snippets]]` and `[[snippets]]` is refused with a sentence where `snp 1.3.2` fails silently; an over-bound record is refused by name while its siblings import; export re-imports to an identical record set, not to byte-identical output, because the two repositories are a TOML major apart.

Fallback if the owner declines the upstream change: codegg owns the codec, with pinned fixtures and the field-parity test as the drift guard (ADR-0081 Decision 14), so the milestone is never hostage to a second repository.

State, 2026-12-04 (later the same day): the upstream member is committed and pushed to `eggstack/snip-it` `main` at `0e44178188be61984a288298ecc092bbc94bbdde` — "Share the snippet record through a snip-format crate" — and `git ls-remote origin refs/heads/main` reports that same revision, so this repository has a revision to pin: `snip-format = { git = "https://github.com/eggstack/snip-it.git", rev = "0e44178188be61984a288298ecc092bbc94bbdde" }`. Verified from a clean consumer outside both workspaces: `cargo check` exits 0 and `cargo tree --edges normal` resolves `snip-format v0.1.0` with `serde` as its only dependency. Green in snip-it on the pinned 1.94 toolchain: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test -p snip-format` (11 passed) and `cargo test -p snip-it --lib` (1248 passed, 8 ignored). Two claims remain unproven and are not written as done: the 1.89 floor of the crate is declared only, because no 1.89 toolchain is installed here, and the crate was published to crates.io as `snip-format 0.1.0` on 2026-12-04, after which `cargo package -p snip-it --list` exits 0 and a clean consumer resolves `snip-format = "0.1"` — so the bootstrap rule `RELEASING.md` records is satisfied. codegg still consumes the revision pin per Decision 13, and on 2026-12-04, after the publication, the owner was offered a version dependency and kept the pin, so Decision 13 stands unsuperseded. P005 no longer waits on the ADR, which the owner accepted on 2026-12-04, and the upstream member is pushed; it now waits on P004 alone.

Deferred: sync, encryption, `snip-proto`, and library registry management. CI must not require `snp`: the fixtures are pinned files, and a live `snp` receipt is a manual, isolated-HOME observation. The shared crate must be publishable: `snip-it` depends on it by version and path, so the next `snip-it` release publishes it first and `release-check.sh verify` cannot pass until it exists on crates.io. codegg itself consumes a git pin and never waits on that publication.

## 8. Cross-cutting requirements

**Storage and migration.** One new table, one migration and one layout-version bump (ADR-0081). The panel selection is a preference, not a migration: a new `user_preferences` key plus a config mirror, in the shape `KEY_STATUSLINE_SEGMENTS` already uses.

**Protocol and compatibility.** Three additive request variants and one additive `ArgumentSource` variant. A frontend that does not implement the source degrades to typing (ADR-0077 rule 3). A frontend must render an unknown-request refusal as a sentence, not as an empty corpus.

**Security and authorization.** No new authority: an insertion is text, a section toggle is display state, and the snippet store is user content with no execution path. Every snippet field is bounded, and every painted field is sanitised. The `e` editor adds no key that can act on the daemon.

**Concurrency, cancellation and recovery.** Snippet writes are compare-and-set; a conflict re-lists and tells the user. A failed preference write leaves the display changed and toasts, matching `commit_status_line`. A failed snippet list leaves the section absent with a sentence, never an empty list.

**Observability.** A refused snippet write names its bound. A section set read from a hand-edited config with an unknown id is dropped with a log line, not a boot failure.

**Performance.** The panel already counts its line builds (`render_cost::count_sidebar_line_build`); the vitals block must not cause a second content build per frame, and the sparkline is at most 24 cells over at most 32 samples.

**Documentation and operations.** `architecture/tui.md` gains the panel's block contract and the measurement basis of each number; `docs/tui.md` gains the `e` gesture and the panel's sections; the command list in `docs/cli.md` gains `/snippet`; `codegg.example.jsonc` gains `[session_panel]` and stays valid.

## 9. Verification strategy

- Unit: the registry (unknown id, order, required rows), the stored grammar's bounds, and each vitals rule — no percentage without a limit, no rate without a base, no sparkline under two samples.
- Render: the block at 40, 60 and 100 columns; a 24-row frame; a section set with everything on and everything but the required rows off.
- Integration: a restart for the selection; a daemon restart for the snippet store; a compare-and-set conflict.
- Live: `tui-test` lanes in an isolated daemon home at 150x45 and 240x45, receipts under `plans/closure/session-panel-information-and-snippet/receipts/`, plus one lane with an MCP server configured.
- Negative: a title collision; an over-bound body; an unknown request; a hand-edited config with an unknown section id; a stored footer id offered to the panel parser.
- Non-regression: the footer's own tests (`status_segments`, `status_line`) stay green and unchanged; `sidebar_distinguishes_loading_failure_and_absence` stays green; the panel's focus and activation tests are unchanged.

## 10. Risks and decision points

- **D1 — what "SPEED" measures.** Only `output_tokens` and a wall-clock span are available, and a turn that ran a build would report a rate with nothing to do with decoding. Options: (a) show whole-turn throughput and label the row `SPEED (turn)`, with average and peak over the window; (b) omit the row until a provider-reported decode metric exists; (c) show it unlabelled, which this line refuses. **Answered 2026-12-04: the owner accepted (a)** — whole-turn throughput, labelled `SPEED (turn)`. The row is settled; (c) stays refused.
- **D2 — where snippets live, and in what shape.** ADR-0081 revision 2 (proposed) selects a daemon-owned store whose columns are snip-it's record; its Option E records the workspace-file alternative and Option G the snip-it-owned file. The owner instructed on 2026-12-04 that the store adopt snip-it's established semantics rather than a codegg-specific shape, and that 2026-12-04 instruction is what revision 2 implements. P004 cannot be handed off until the owner accepts the revision.
- **D3 — the selection's scope.** Global, like `/statusline`, not checkout-scoped: a display preference is about the person, and ADR-0079's checkout scope exists for a value the next turn runs with. Adopted; reversible.
- **D4 — the editor's shape.** A box with live application, not an in-place mode on the panel. Adopted because the panel declares no input mode of its own; a panel that becomes the editor is a different milestone and a different key contract.
- **D5 — the turns count.** No total exists on the wire. The plan omits the count rather than printing a window length as a total; a projection field would be a separate, additive change if the owner wants the number.
- **D6 — the upstream change, and what happens without it.** P005 needs a types-only `snip-format` member in `eggstack/snip-it` (ADR-0081 Option H2), consumed here as a git dependency pinned to a revision, beside the eight eggstack pins already carried. codegg writing its own codec was revision 2's decision and is now the recorded fallback (Decision 14): two readings of one file format drift silently, while a shared type cannot. This is the owner's call across two repositories, and P004 does not depend on it.
- **Risk — the cache write column.** The reference shows a write count; nothing in this tree can measure it. A zero would be a lie, and an omitted column is visible. The block omits the column and the documentation states why.
- **Risk — a second line model.** The panel is one `Paragraph`; adding a second painter beside it for the vitals would double the per-frame cost and desynchronise the scrollbar. P001 keeps one model and asserts it.
- **Risk — a dashboard at 40 columns.** Every row added is a row the live sections lose. The registry's defaults keep the block within a stated row budget, and the render tests pin the width at which a right-aligned value stops fitting.

## 11. Completion definition

Closed when: a focused Session panel shows the vitals block with every number traceable to a field and every absent fact absent; the MCP and Skills sections state what the daemon actually offers; `e` edits the section set on the panel and the selection survives a restart; `/snippet` implements the owner's whole interaction, from both the box and a panel row, against a store that survives a daemon restart; and each of those has a stored receipt at 150x45 and 240x45.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Condition |
|---|---|---|---|---|
| P001 vitals and registry | conditionally closed | `plans/implementation/session-panel-information-and-snippet/001-panel-vitals-and-truthful-metrics.md` | `plans/closure/session-panel-information-and-snippet/001-status.md` | criterion 1's live half: the captured frames still lack the optional rows, and the record's 2026-12-05 evidence note names the late-attach snapshot as the cause |
| P002 MCP and Skills sections | closed | `plans/implementation/session-panel-information-and-snippet/002-mcp-and-skills-sections.md` | `plans/closure/session-panel-information-and-snippet/002-status.md` | none |
| P003 the section editor | conditionally closed | `plans/implementation/session-panel-information-and-snippet/003-section-editor-on-e.md` | `plans/closure/session-panel-information-and-snippet/003-status.md` | the selected-block assumption: the restart path seeds SQLite directly and the registry exposes no block metadata |
| P004 snippets | conditionally closed | `plans/implementation/session-panel-information-and-snippet/004-snippet-store-and-box.md` | `plans/closure/session-panel-information-and-snippet/004-status.md` | the pointer activation and the delete confirmation are fixed and observed at both widths; the unknown state, older-daemon refusal, compare-and-set conflict and Tab round trip are test-evidenced only, and the ambiguous notice's second id is not legible in either frame |
| P005 snip-it interop | closed | `plans/implementation/session-panel-information-and-snippet/005-snip-it-interop.md` | `plans/closure/session-panel-information-and-snippet/005-status.md` | none |

## Source verification

2026-12-04 — read against `feat-auto-20261128-eff72923` at `7ea5d47b7`. Read directly: `panels/session.rs`, `components/sidebar.rs` (`content_lines`, `set_mcp_servers`, the MCP render arm), `app/render.rs`, `app/modal.rs`, `app/state/session.rs`, `app/mod.rs` (`set_preferences` and the persisted-preference reads), `commands/appearance.rs`, `components/status_segments.rs`, `components/dialogs/status_line.rs`, `components/list_filter.rs`, `crates/codegg-protocol/src/projection/dto.rs` (`TurnProjection`), `projection/snapshot.rs`, `projection/reducer.rs`, `projection/limits.rs`, `crates/codegg-protocol/src/core.rs` (`TurnUsage`), `crates/codegg-core/src/storage/preferences.rs` and `crates/codegg-config/src/schema.rs` (`StatusLineConfig`). The screenshot mapping in §4 was measured by reading those fields, not by running the reference product. Read for the snippet record: `eggstack/snip-it` at `9a8f9ee` (`src/library/model.rs`, `docs/IDENTITY_CONTRACT.md`, `docs/PUBLIC_API.md`, `docs/PET_COMPATIBILITY.md`, `docs/MCP.md`, `architecture/mcp.md`), and the installed `snp 1.3.2` run in an isolated HOME. The upstream member D6 describes was costed against snip-it's `edition 2024` / `rust-version 1.94` / `toml 1.1` and codegg's `edition 2021` / `rust-version 1.89` / `toml 0.8`, plus the eight pinned eggstack git dependencies in `Cargo.toml`.
