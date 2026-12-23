# TUI Surface Correctness and Usability Roadmap

Status: conditionally closed — M005 and M006 closed; M001, M002, M004, M007 and M008 conditionally closed with the missing evidence named in their records; M003 conditionally closed on the §14 daemon-side stop

Long-term references:

- `plans/000-long-term-specification.md` §4.4 — frontends render projections; a frontend owns its own input model, and a frontend action is not a command.
- `plans/000-long-term-specification.md` §4.6 — progressive disclosure.
- `plans/000-long-term-specification.md` §4.7 — correctness before transparent magic.
- `plans/000-long-term-specification.md` §13 — the TUI is a projection of daemon state.
- `plans/000-long-term-specification.md` §25 — TUI target behavior.
- `plans/000-long-term-specification.md` §26 — reliability and recovery.
- `plans/000-long-term-specification.md` §27 — security requirements.

Related ADRs: none required. This line changes no ownership boundary, no wire type, no storage schema and no authorization rule. Every milestone is a correction inside the existing frontend boundary; the one security-relevant change restores a containment rule the frontend already claims to hold rather than introducing a new one.

## 1. Purpose and ownership boundary

This line closes the defect classes a read-only audit of the TUI crate (`crates/codegg-tui`) recorded at repository baseline `06c339673`. The audit's subject was the crate as a whole: the dialog surfaces, the transcript and its click and search paths, the command handlers' async discipline, the text and layout geometry, the narrow-terminal behaviour of the shipped binary, and the crate's dead-code surface.

The line's ownership boundary is the frontend crate. It owns what the user can reach, what the user is told, and what the user sees. It does not own the daemon's effect, the command catalog, the provider layer or the persistence layer.

Two boundaries are stated explicitly because a milestone inside them can look like a scope creep:

- **The input surface.** §4.4 makes the frontend's keymap, focus model and action set frontend-local. This line therefore fixes *which* key a surface claims and *what* that key does; it never moves an effect across the frontend/daemon boundary.
- **The daemon projection.** §13 makes the TUI a projection of daemon state. A milestone may add a request, a staleness check or a completion message; it may not let the TUI answer a daemon question on the daemon's behalf. The one place this line touches is M003, where a frontend-local file read is brought back inside the workspace root the projection already names.

## 2. Work classification

### Invariants

- A key a surface advertises performs the effect it advertises, and a key it does not advertise performs none.
- A refusal a user cannot see is not a refusal.
- A frontend-local filesystem read stays inside the workspace root the projection names.
- Geometry is measured in display columns, never in bytes.
- A completion that lands after its request is stale is dropped, not applied.

### Capabilities

- A box that shows an input row accepts typed input, and the typed value reaches the box.
- A transcript click resolves the row under the pointer, and a transcript search lands on and highlights the match it names.
- A command that cannot run for want of a daemon, a session or a workspace says which one.

### Infrastructure

- The frontend async task lifecycle: a registered spawn, a request-scoped `finish`/`fail`, and a route-and-generation staleness check before a completion mutates state.

### Polish

- Column budgets at narrow terminal widths, empty-state copy, footer composition and hint notation.

## 3. Non-goals

- No new command, keybinding, panel, dialog or surface. Every milestone corrects one that already exists.
- No change to the command catalog, its version, the core protocol, the storage schema or the daemon.
- No change to the editor's Helix keymap contract, the composer's claim table, or the panel host's gesture family.
- No visual redesign. The palette, the chrome and the layout are unchanged; what changes is that a row fits, a key does what it says, and a box can be used.
- No guard is weakened, narrowed or removed to make a milestone pass. A guard whose surface disappears is retired with the vanished surface named.
- No new `#[allow]` annotation is added anywhere in this line.

## 4. Current state

The audit was read-only: no `cargo` build, test, clippy or fmt ran, and every finding below is source-reasoned. A live pass drove the installed release binary through the `tui-test` CLI in an isolated lane, at 80x24, 150x45 and 240x45, and left the owner's daemon untouched.

The findings fall into seven classes, named here by their owning symbol so the milestone plans can point at them:

1. **Unusable or lying surfaces.** `components::dialogs::goto::GotoDialog::handle_key` answers only `Esc` and `Enter` while its input methods are unreachable; `components::dialogs::review::ReviewDialog`'s diff mode scrolls a field the renderer never reads; `components::dialogs::tree::TreeDialogState::flatten_nodes_to_flat` drops every row's depth.
2. **Transcript row and search arithmetic.** `components::messages::layout::MessageLayoutCache::find_part_at_line` can resolve a row that belongs to no part; `components::messages::MessagesWidget::scroll_to_current_search_match` adds a logical-line count to a wrapped-row offset.
3. **Silent failure.** `commands::goals`, `commands::tasks` and `commands::session_selection` return without telling the user; `app::input` and `commands::plugins` spawn outside the task registry; `commands::change_review` opens without a request-scoped staleness check; `commands::research` builds a service from the ambient workspace root; `file_diff::compute_diff_stats` reads an event-supplied path with no containment check.
4. **Width and column measurement.** `wrap::elide_marked` breaks its own width budget; `text_geometry::move_vertical` treats a byte offset as a display column; `file_icons::tree_indent` measures a name in characters.
5. **Narrow-terminal and empty-state surfaces.** The shipped binary's own column budgets crush a description column to a two-character stub at 80x24; three surfaces render as an empty bordered box; two render nothing at all.
6. **The crate's dead-code surface.** `#[allow(dead_code)]` annotations keep unreachable items alive across the dialog, command and state modules; the project's own rule is that dead code is deleted rather than annotated.
7. **One confirmed severity note.** The approval dialog's letter arms match on the key code alone, so a modified letter can commit an approval.

### 4.1 Findings deliberately not planned

- **The image viewer's stub visibility flag.** Without the image feature the stub reports that a viewer is visible while it renders nothing and both of its loaders error. No caller consults the flag today, so there is no user-visible defect to fix; it is recorded here so its absence is a decision rather than a gap.
- **The argument-count allowances.** These are load-bearing on functions that mirror a completion's shape, and removing them is a refactor rather than a hygiene fix. M006 records them as out of scope.
- **The model-selection early return.** Documented intent rather than a defect: the choice is recorded on the tab and applied when a session binds.
- **The audit's unreached surfaces.** Named in each milestone's §3, so the next milestone does not mistake silence for absence.

The audit could not cover `architecture/tui.md` in full (it is a long contract read by targeted section), could not run the workspace test suite, and could not reach every dialog's key and hint pairing. Each milestone states its own coverage limit in its §3.

## 5. Target architecture

One rule per surface class, each of which a milestone makes mechanically checkable:

- **A box's input row means the box takes input.** The input path and the render path read the same buffer.
- **A hint names only implemented keys**, and a footer that does not fit drops a whole verb rather than half of one.
- **A row owns its click.** Row resolution and row painting derive from one row model.
- **A width is a display column.** Every measurement path that crosses a text boundary uses the same width function.
- **An effect is registered and request-scoped.** A completion that is not about the request the user is looking at is dropped.
- **A refusal is visible.** Every early return that answers a gesture names the reason.

## 6. Dependency graph

```text
        M001 dead keys and unusable boxes ─┐
        M002 transcript click and search ──┤
        M003 silent failure and async ─────┼──> M006 dead code and allow hygiene
        M004 width and geometry ───────────┤
        M005 narrow terminal and empty ────┘
        M007 editor history and modal lines ──> after M004
        M008 persisted and projected state ──> independent
```

- M001 through M005 have **no hard dependency** on one another. Each owns a disjoint set of files.
- M006 has a **hard dependency** on M001 through M005 having landed: those plans delete, rewrite or make live several of the items the hygiene pass would otherwise classify as dead, and a hygiene pass run against a moving tree produces two contradictory diffs.
- M001 and M004 both touch `components::dialogs` chrome; they must not be in flight at the same time against the same dialog module.
- M002 and M003 both touch `crates/codegg-tui/src/app` wiring; M002's transcript work and M003's completion-guard work are separate files and may proceed in either order.
- **M007 must not be in flight with M004**: both edit the editor's command module.
- **M008 is independent of the whole line.** It owns the frontend's state modules and touches nothing another milestone owns.

## 7. Milestones

### Milestone M001 — Dead keys and unusable boxes

- **Class:** invariant + capability.
- **Objective:** every box a user can open is usable, and every key it advertises does what it says.
- **Dependencies:** none.
- **Deliverable boundary:** the dialog modules whose input path, hint path or list geometry is wrong. No new dialog, no new key, no new command.
- **Exit conditions:** the goto box accepts typed digits and reports an invalid entry; the review diff view scrolls in both directions; the tree renders its depth; the status line's footer matches the mode it is in; the share box's cursor moves something the user can see; the approval dialog's letters require the modifier they claim.

### Milestone M002 — Transcript click and search correctness

- **Class:** invariant + capability.
- **Objective:** a click resolves the row under the pointer, and a search lands on and highlights the match it names.
- **Dependencies:** none.
- **Deliverable boundary:** `components/messages.rs`, `components/messages/layout.rs` and the click path in `app/mod.rs` that consumes them.
- **Exit conditions:** a row that belongs to no expandable part resolves to no part; a search match on a wrapped or later line scrolls to its rendered row and is highlighted there; the viewport's search chrome does not shift the rows the click path resolves.

### Milestone M003 — Silent failure, async discipline and path containment

- **Class:** capability + invariant.
- **Objective:** no gesture disappears without a reason, no completion lands outside its request, and no frontend read escapes the workspace.
- **Dependencies:** none.
- **Deliverable boundary:** the command handlers that return early, the two unregistered spawns, the open-without-a-guard path, the ambient-root research service and the sidebar diff reader.
- **Exit conditions:** every early return that answers a gesture reports the reason; the run-detail and plugin paths are registered and request-scoped; a stale review open is dropped; the research commands resolve their project the way their neighbours do; the diff reader refuses a path outside the workspace root.

### Milestone M004 — Width, contrast and geometry correctness

- **Class:** invariant + polish.
- **Objective:** a measurement is in display columns, an elision fits its budget, and no surface hardcodes a colour the theme owns.
- **Dependencies:** none.
- **Deliverable boundary:** the wrap, text-geometry, theme, file-icon and layout helpers, plus the two search paths whose per-keystroke cost grows with document or transcript size.
- **Exit conditions:** `elide_marked` returns a string within its budget; vertical motion preserves the display column across wide text; a file name is measured in columns; the toast and the completion popup take their colours from the theme; the editor's search line does not rescan the whole document per keystroke.

### Milestone M005 — Narrow-terminal and empty-state surfaces

- **Class:** capability + polish.
- **Objective:** the shipped binary stays usable at 80x24, and a surface with nothing to show says so.
- **Dependencies:** none; must not be in flight with M001 against the same dialog module.
- **Deliverable boundary:** the column budgets of the list surfaces, the empty-state copy of the three silent boxes, the two commands that answer nothing, the floating banner's placement and the footers that clip.
- **Exit conditions:** at 80x24 a description column is either absent or readable, and a footer drops a whole verb rather than half; the three boxes say what they have and what to do; the two commands answer; the banner no longer splices into the text beneath it.

### Milestone M006 — Dead code and allow hygiene

- **Class:** polish.
- **Objective:** the crate's dead code is gone rather than annotated.
- **Dependencies:** M001 through M005 landed.
- **Deliverable boundary:** the `#[allow(dead_code)]` sites whose items have no caller anywhere in the workspace, and the redundant `#[allow(unused_imports)]` annotations that suppress a signal for no reason.
- **Exit conditions:** each deleted item is recorded with the search that proved it dead; no annotation remains that hides a live import; the legibility baseline is re-banked downward, never upward.

### Milestone M007 — Editor history and modal-line fidelity

- **Class:** invariant + polish.
- **Objective:** a redo lands the cursor where the edit left it, and the colon line and the command palette accept the same printable-key spellings the search line and the insert table accept.
- **Dependencies:** none; must not be in flight with M004, which edits the same module.
- **Deliverable boundary:** the history node's recorded position and selection set, and the two modal lines' printable-character arms.
- **Exit conditions:** a redo leaves the caret at the end of the edited text and resurrects no selection; an uppercase letter typed into the colon line and into the palette appears in the line.

### Milestone M008 — Persisted and projected state truthfulness

- **Class:** invariant + polish.
- **Objective:** the manifest records the preference the application had, a per-tab projection cursor does not outlive its tab, and a tab summary is never another tab's summary.
- **Dependencies:** none.
- **Deliverable boundary:** the snapshot builder's preference value, the projection client's cursor bound, and the tab-summary refresh's no-match case.
- **Exit conditions:** a hidden sidebar survives a restart; the cursor map stays at its bound; a refresh that matches no stream leaves the summary alone and reports it.

## 8. Cross-cutting requirements

### Storage and migration

None. No milestone writes a table, a preference or a manifest field.

### Protocol and compatibility

No wire type changes. M003 adds a request identifier to two internal `TuiCommand` payloads, which are crate-internal and not serialised.

### Security and authorization

Two items are security-relevant and neither changes an authorization rule:

- M001 gates the approval dialog's letter arms on the modifier they claim, so a chord meant for the host cannot commit an approval.
- M003 restores workspace containment in the frontend's own diff reader.

### Concurrency, cancellation, and recovery

M003 is the concurrency milestone. Every effect it touches becomes a registered task with a request-scoped completion. A cancellation must leave no pending task and no half-applied state; a completion that arrives after its request is stale is dropped rather than applied.

### Observability and audit

A refusal the user cannot see becomes a visible refusal. M003 replaces log-only error handling with the toast or status row the surrounding code already uses. No new metric, trace or audit record is introduced.

### Performance and resource use

M004 bounds two per-keystroke paths that grow with the size of the thing being searched: the editor's search line recompiles and rescans its window per character, and the transcript's search clones and lowercases every part of the transcript per character.

### Documentation and operations

A milestone that changes a user-visible key, a hint or a documented gesture updates `docs/tui.md`. A milestone that restates a contract updates `architecture/tui.md` and the paired skill at `.opencode/skills/tui/SKILL.md` in the same change, as the documentation rule requires. A new guard is wired into `scripts/verify.sh`'s `run_guards()` and carries a `--self-test`.

## 9. Verification strategy

Each milestone states its own commands. The line's shared requirements are:

- `scripts/verify.sh quick` exits 0 before handoff, and the focused crate tests named by the milestone pass.
- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` are clean, because the previous line's work introduced clippy regressions that `quick` does not catch.
- A live receipt through `tui-test` in an isolated lane at 80x24 and 150x45, and at 240x45 where the defect is width-dependent. The lane recipe is recorded at `plans/closure/legibility-and-agent-context/receipts.md` §1; a lane never contacts the owner's daemon.
- A new guard carries a `--self-test` that injects the defect and proves rejection, and is wired into `run_guards()`.
- `python3 scripts/audit_legibility.py --check` stays green. A milestone that lowers a measured value re-banks with `--bank`, which tightens the ceiling; the ceiling is never raised to make a milestone pass.

## 10. Risks and decision points

- **D1 — empty-state copy.** The wording for the three boxes that render nothing is a product copy decision, not a code decision. The milestone plan asks before fixing the words.
- **D2 — narrow-width description policy.** At 80x24 the agents roster's description column is unreadable. Dropping the column, eliding it to a readable minimum, or stacking the row are three different surfaces. The plan proposes one and asks.
- **D3 — the transcript search model.** Fixing the search means either indexing the rendered rows or re-deriving a rendered offset per match. The first is a cache change and the second is arithmetic; the plan asks before choosing, because the choice decides whether the highlight can ever disagree with the painted row.
- **D4 — the approval letters.** Whether the letter arms accept `SHIFT` or require no modifier at all is a one-line decision with a user-visible consequence.
- **D5 — the `OpenDiff` chord.** The advertised key produces a fabricated diff. Either it gets a real source or the binding and its hint are retired. Both are a product decision.

## 11. Completion definition

The line is complete when every milestone in §12 is closed with a closure record, every guard added here is wired and self-testing, the live receipts exist at the sizes named by their plans, and no item in §10 remains undecided. A milestone that lands its code but cannot produce its live receipt is closed as `conditionally closed` with the missing evidence named — the same rule the previous line applied.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 dead keys and unusable boxes | conditionally closed | `plans/implementation/tui-surface-correctness-and-usability/001-dead-keys-and-unusable-boxes.md` | `plans/closure/tui-surface-correctness-and-usability/001-status.md` | none — the evidence gap is named in the record |
| M002 transcript click and search correctness | conditionally closed | `plans/implementation/tui-surface-correctness-and-usability/002-transcript-click-and-search-correctness.md` | `plans/closure/tui-surface-correctness-and-usability/002-status.md` | none — the evidence gap is named in the record |
| M003 silent failure, async discipline and path containment | conditionally closed | `plans/implementation/tui-surface-correctness-and-usability/003-silent-failure-async-discipline-and-containment.md` | `plans/closure/tui-surface-correctness-and-usability/003-status.md` | the research read needs a protocol variant §13 forbids; §14 stops there |
| M004 width, contrast and geometry correctness | conditionally closed | `plans/implementation/tui-surface-correctness-and-usability/004-width-contrast-and-geometry-correctness.md` | `plans/closure/tui-surface-correctness-and-usability/004-status.md` | none — the evidence gap is named in the record |
| M005 narrow-terminal and empty-state surfaces | closed | `plans/implementation/tui-surface-correctness-and-usability/005-narrow-terminal-and-empty-state-surfaces.md` | `plans/closure/tui-surface-correctness-and-usability/005-status.md` | none |
| M006 dead code and allow hygiene | closed | `plans/implementation/tui-surface-correctness-and-usability/006-dead-code-and-allow-hygiene.md` | `plans/closure/tui-surface-correctness-and-usability/006-status.md` | none — M001–M005 landed |
| M007 editor history and modal-line fidelity | conditionally closed | `plans/implementation/tui-surface-correctness-and-usability/007-editor-history-and-modal-line-fidelity.md` | `plans/closure/tui-surface-correctness-and-usability/007-status.md` | none — the evidence gap is named in the record |
| M008 persisted and projected state truthfulness | conditionally closed | `plans/implementation/tui-surface-correctness-and-usability/008-persisted-and-projected-state-truthfulness.md` | `plans/closure/tui-surface-correctness-and-usability/008-status.md` | none — the evidence gap is named in the record |

## Source verification

Verified 2026-12-03 against `06c339673`. The findings were read from the working tree at that commit; the live captures were taken with the installed release binary built from the same commit, in an isolated lane under `/tmp`, and the owner's daemon socket was recorded before and after the run and was unchanged. The long-term references in the header were read in `plans/000-long-term-specification.md` and are quoted by section, not paraphrased. The guard wiring and the legibility ratchet semantics were read from `scripts/verify.sh` and `scripts/audit_legibility.py`. Re-verify every symbol named here before relying on it; this roadmap states no count that `architecture/overview.md` owns.

Re-verified the same day for this table: each status was read back against the `Status:` line of the
closure record the row cites, in `plans/closure/tui-surface-correctness-and-usability/`. Every
milestone but M003 records its implementation as landed; M003's record names the one §13 criterion it
cannot meet and the §14 rule that stops it. The blocker column states the condition itself rather than
its history, so a discharged condition is visible as discharged.

Added the same day: M007 and M008, after a coverage check found five verified findings with no owning milestone — the editor's redo position, the editor's two modal-line key arms, the manifest's persisted sidebar preference, the projection client's unpruned per-tab cursors and its tab-summary fallback. M007's second item is recorded by source reading alone and is marked as not re-read, as §4.1 records the findings the line deliberately does not plan.
