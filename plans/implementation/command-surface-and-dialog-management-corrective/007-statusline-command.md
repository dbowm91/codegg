# Command Surface and Dialog Management M007 — /statusline

Status: closed (after M006)
Repository baseline: `0dd6274e0` (2026-12-01)

Source roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M007

Long-term requirements:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership), §4.6
  (Progressive disclosure).
- `plans/001-terminology-and-domain-model.md` `### Command`.

Applicable ADRs: none. The preference is a global frontend display setting, not
a checkout-scoped or principal-scoped one, so ADR-0079 does not apply and M005
is not a dependency.

Primary class: **capability**, with an invariant (one producer of footer facts)
and a polish component (space-efficient labels).

## 1. Objective

`/statusline` opens a box that lists every element the bottom status line can
show, with the elements currently shown ticked, a live preview of the line, and
the ability to add, remove and reorder. The selection is saved globally and
restored on the next launch. Each element renders in a compact form — the active
agent reads `build`, not `agent:build`; the reasoning level reads `minimal`, not
`reasoning:minimal` — and the status bar stops being the place where the meaning
of a chip is decided.

## 2. Why this milestone is ready

- Every fact the footer shows is already computed in one function:
  `build_status_summary` (`crates/codegg-tui/src/app/render.rs:3145-3315`)
  produces a `TuiStatusSummary` whose `activity` vector is the whole chip chain.
- A global key/value store already exists and is already used for exactly this
  kind of choice: `user_preferences`
  (`crates/codegg-core/src/storage/preferences.rs:1-63`) holds
  `theme.active` and `model.last_used`, and the TUI writes it directly
  (`app/mod.rs:3088-3131`) with a fire-and-forget task and a synchronous
  `block_in_place` read at startup (`:3152-3171`, called at `:3066`, `:3072`).
- The reorder gesture already exists in the application: uppercase `J`/`K` is
  the reorder pair in `TaskViewDialog`
  (`components/dialogs/task_view.rs:316-317`, `TuiMsg::TaskViewReorder`) and in
  `TaskScheduleDialog` (`:286`).
- The filter grammar is M006's `ListFilter`, so the box does not invent a third
  one.
- The add path is mechanical: `command_catalog.rs` identity, `command.rs` row,
  a `BuiltinSlashAction` arm, and one dispatch line
  (`app/mod.rs:5873` shows the shape: `B::Themes =>
  appearance::dispatch_themes(self, argument)`).

## 3. Current implementation evidence

- **The bar is the producer of its own labels.** `StatusBarWidget`
  (`crates/codegg-tui/src/components/status_bar.rs:1-320`) holds thirteen
  public fields (`status`, `project_context`, `token_str`, `thinking`,
  `thinking_label`, `loading`, `loading_label`, `subagent_count`,
  `undo_message`, `goal_str`, `lsp_status`, `policy_status`, `activity_chips`)
  and renders each with its own label map: `"● working"`, `"✗ error"`,
  `"◈ permission"` (`:180-198`), the `"  "` separators (`:243-292`), and the
  overflow policy that clears the middle then the right (`:295-305`).
- **`apply_summary` parses its own input back out.**
  `TuiStatusSummary` carries chip *strings*, and the widget splits them on
  `subagents:`, `goal:` and `lsp:` to recover typed fields (`:131-160`). A
  display string is therefore an interface between two halves of one widget.
- **There is no selection and no persistence.** Nothing reads or writes a
  status-line preference; the only footer keys in the store are the theme and
  the last model (`storage/preferences.rs:14`, `:18`).
- **The labels are the verbose ones.** `build_status_summary` pushes
  `format!("agent:{agent_name}")` (`render.rs:3183`),
  `format!("reasoning:{}", self.ui_state.reasoning_mode.detail())` (`:3194-3197`),
  `format!("mem:{memory_tasks}")` (`:3237`),
  `format!("tasks:{active_tasks}")` (`:3242`),
  `format!("shell:{}", ...)` (`:3246`), `format!("programs:{n}")` (`:3257`),
  `format!("agent-runs:{n}")` (`:3270`), `format!("attention:{n}")` (`:3278`),
  `format!("diff:{n}")` (`:3294`). The colon is the separator *and* the
  prefix, which is what the owner objects to.
- **Three facts the footer does not show, and can.** The active model is
  `agent_state.current_model` (`app/state/agent.rs:16`) and every caller that
  wants a short form already splits on `/` (`app/mod.rs:12259-12263`). The git
  branch is cached with its dirty and ahead/behind counts in
  `session_state.git_sidebar` (`app/state/session.rs:166-200`, field at `:174`,
  refreshed by `commands::git_sidebar::start_refresh_git_sidebar`,
  `app/mod.rs:2818`, `:9999`). A cost estimate is one call:
  `estimate_cost(&token_in, &token_out, &model)` (`app/mod.rs:14180`).
- **The reasoning chip is guarded, and the guard is narrow on purpose.**
  `scripts/check_tui_reasoning_surface.py` requires that
  `build_status_summary` contains a literal `reasoning:` push with no
  `if`/`match`/`while` on the reasoning state in that body, and that
  `components/status_bar.rs` never mentions the reasoning state at all
  (`STATUS_BAR`, `check_indicator_is_unconditional_content`).
- **The footer is one row, and its height is fixed.**
  `LayoutConfig::footer_height` (`crates/codegg-tui/src/layout.rs:135`) is 1, and
  `StatusBarWidget` takes a border-less early path at that height
  (`status_bar.rs:308-312`); `architecture/tui.md:8510-8514` records why.
  `render_footer` (`app/render.rs:3112-3143`) is the whole writer.
- **The catalog has a version and a count.** `catalog_version` is 18
  (`crates/codegg-core/src/command_catalog.rs:303-310`), bumped whenever the
  contents change; `/themes` is the `FrontendEffect` precedent for a box with
  no daemon effect (`:503-517`).

## 4. Invariants that must not regress

- **I1 one producer of footer facts.** The App computes facts; the widget places
  segments. The bar must not decide what a chip means.
- **I2 the reasoning fact stays unconditional.** `build_status_summary` still
  pushes the reasoning chip on every build, with no condition on the selection.
  The user may hide the segment (D9, decided 2026-12-02); hiding it is a
  preference over the footer, never a condition on the state.
- **I3 a row is the selection, not a second surface.** The box edits the
  preference and the preview; it does not own a second copy of any fact and does
  not compute anything the bar would otherwise get wrong.
- **I4 the footer stays one row and keeps its overflow order.** When the
  selected segments do not fit, the middle drops before the right, exactly as
  today (`status_bar.rs:295-305`). No segment may add a row.
- **I5 an unknown id never renders.** A stored id this build does not know is
  skipped on read, not rendered as raw text and not treated as a filter.
- **I6 `footer_height` stays 1.** A selection is not a request for more rows.

## 5. Scope

**In:** a new `components/status_segments.rs`; `components/status_bar.rs`
(render only); `app/render.rs::build_status_summary` and `render_footer`;
`app/state/ui.rs` (the cached selection); a new
`components/dialogs/status_line.rs`; `components/list_filter.rs` reuse; the
`Dialog`/`DialogType` registration; `commands/appearance.rs`; `command.rs`;
`command_catalog.rs`; the startup read and the commit write;
`scripts/check_tui_reasoning_surface.py` (one added check); tests and docs.

**Out:** hiding the `status` segment or the undo notice (§16); a
user-authored status line (a template string or an MCP-provided line — Codex's
experimental path, and a scripting surface this milestone will not create); the
`/status` dialog; `footer_height`; any daemon-side formatting change; the
checkout-scoped preference store (ADR-0079, M005).

## 6. Required production changes

**One typed fact set.** `TuiStatusSummary` is replaced by `StatusFacts`, whose
fields are the facts rather than the strings:

```rust
pub struct StatusFacts {
    pub status: StatusKind,          // Idle | Working | Error | PermissionPending
                                     // | QuestionPending | SecurityReview
                                     // | ShellRunning | Background(usize)
                                     // | Degraded(String)
    pub project: Option<String>,
    pub cwd: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub reasoning: String,           // always present; never Option
    pub policy: Option<String>,
    pub lsp: Option<String>,
    pub branch: Option<String>,
    pub tokens: String,
    pub context_pct: Option<String>,
    pub cost: Option<String>,
    pub goal: Option<String>,
    pub subagents: usize,
    pub tasks: usize,
    pub mem: usize,
    pub activity: Vec<String>,       // the transient chips, unchanged
    pub undo: Option<String>,
    pub thinking: Option<String>,
    pub loading: Option<String>,
}
```

`build_status_summary` keeps its **name** and gains the typed return. The guard
locates the producer by that exact signature (`_function_body(source, "fn
build_status_summary")`), so a rename would be a guard edit with no behavioural
reward. The `activity.push(format!("reasoning:{}", ...))` line stays exactly
where it is and stays unconditional, so the existing check keeps passing.

**One segment table.** `components/status_segments.rs` owns:

```rust
pub enum Slot { Left, Middle, Right }
pub enum Emphasis { Normal, Accent, Warn, Error, Muted }
pub struct RenderedSegment { pub text: String, pub slot: Slot, pub emphasis: Emphasis }
pub struct SegmentSpec { pub id: &'static str, pub label: &'static str,
                         pub slot: Slot, pub default_on: bool, pub pinned: bool }
```

plus `SPECS: &[SegmentSpec]`, `parse_chip(&str) -> (&str, &str)`, and
`compose(&StatusFacts, &[SegmentId]) -> Vec<RenderedSegment>`.

`compose` walks the selection in stored order, skips a segment whose fact is
absent, and returns rendered segments in three slots. The label compaction lives
here, which is why the bar holds no vocabulary.

**The bar renders, and nothing else.** `StatusBarWidget` keeps `theme`, drops the
thirteen fields and `apply_summary`, and takes
`set_segments(Vec<RenderedSegment>)`. Its render walks the three slots, maps
`Emphasis` to a theme colour, and keeps the existing width budget and the
middle-then-right drop. `components/status_bar.rs` then contains no `status`
string match, no `"subagents:"` split, and no mention of any fact by name —
which is stronger than the guard requires and keeps it passing for free.

**The segment set, with the compact form and the default.** Ids are the
persisted keys and are kebab-case.

| id | slot | renders | default |
|---|---|---|---|
| `status` | left | `idle`, `working`, `error`, `perm`, `question`, `security`, `shell 2`, `bg 3`, `degraded` | **pinned** |
| `undo` | left | `deleted — U` (the notice, compacted) | **pinned** |
| `project` | left | the project name only | on |
| `cwd` | left | the path only, middle-truncated at 48 | off |
| `agent` | middle | `build` (the agent name, no prefix) | on |
| `model` | middle | the id after the last `/`: `big-pickle` | off |
| `reasoning` | middle | `minimal`, `low`, `high`, `off`, `budget 2048` | on |
| `policy` | middle | `yolo · workspace-write` | on |
| `lsp` | middle | `lsp ready` | on |
| `branch` | middle | `main*`, `main ↑2`, `main* ↓1` | off |
| `goal` | middle | the goal line, compacted | on |
| `subagents` | middle | `sub 3` | on |
| `tasks` | middle | `tasks 3` | on |
| `mem` | middle | `mem 2` | on |
| `activity` | middle | the remaining transient chips: `importing`, `research`, `messages`, `mutating`, `template`, `reloading`, `security`, `programs 2`, `agent-runs 1`, `attention 1`, `diff 3`, `control` | on |
| `tokens` | right | `↓10 ↑5 75%` | on |
| `context` | right | `75%` only | off |
| `cost` | right | `$0.42` via `estimate_cost` | off |

Defaults reproduce today's footer. `activity` is one segment rather than twelve
because the twelve are transient states, not elements a user chooses between;
`reasoning` is drawn from `activity`'s chip so the guard's line is untouched.

The `status` segment renders `shell 2`, not `shell`: the count travels with
the word. See §17.1. The `activity` segment's chips are the ones **no segment
is currently speaking**, so `security` appears in it only when the status is
not a security review — the row never says a word twice. See §17.2.

**The `policy` compaction is one producer, not two.** The long form
`approval:yolo sandbox:workspace-write` is produced by
`PolicyUiState::status_line` (`commands/policy.rs:77`) for `/policy` as well.
The compact form replaces it in that formatter, so both surfaces change together
and there is no second formatter. The visible delta to `/policy` is recorded in
§16.

**Persistence.** A new key `statusline.segments` in
`crates/codegg-core/src/storage/preferences.rs` next to `KEY_THEME_ACTIVE`
(`:14`). The value is a comma-separated list of ids, bounded:
`MAX_SEGMENTS = 32`, `MAX_VALUE_LEN = 512`, ids match
`[a-z][a-z0-9-]*`. Read: split, trim, drop empty, drop unknown, drop duplicates
keeping the first. An **absent key means the defaults**; an **empty value means
only the pinned segments**. The read happens once at startup through the same
`block_in_place` path that resolves the theme (`app/mod.rs:3152-3171`, called at
`:3066`), and the result is cached in `UiState`. The write is fire-and-forget on
commit, exactly like `persist_theme_selection` (`:3088-3105`) — a failed write
logs and does not block the dialog.

**The dialog.** `components/dialogs/status_line.rs`, a `Component`:

- a preview block at the top: the composed line, wrapped at the box width, so
  the user sees the result before saving;
- three section headers (`LEFT`, `MIDDLE`, `RIGHT`) and one row per segment:
  `▸ [x] label      value`, where `value` is the live fact, or a dimmed sample
  when it is absent;
- `space` toggles the highlighted row; a pinned row shows `·` and ignores the
  key;
- `J`/`K` move the highlighted row within its slot (the app's reorder pair);
- `enter` commits and closes; `esc` cancels and restores the previous selection;
- `i`/`a` enter the filter (M006's `ListFilter`), which narrows by id and label.

Sizing: height `min(Section::owned_height(rows + 5), 90% of available)` through
`dialog_size::preferred_rows`, which keeps the legacy 60% width, so D7 is
respected; the box is new, so it sets its own height rather than inheriting the
60×50 default.

**Registration.** `DialogType::StatusLine` and `Dialog::StatusLine` are added to
`components/component.rs` (both `From` impls, `:95-180`), to the open path in
`app/modal.rs` (the `Dialog::Theme` arm at `:386-399` is the template), to the
seven production arms in `app/mod.rs` (`:4892`, `:4950`, `:5049`, `:6799`,
`:6812`, `:6837`, `:7145`), and to `app/input.rs`'s message handling. Enumerate
with `grep -rn 'Dialog::Theme' crates/codegg-tui/src` — nine further mentions in
`components/component/focus.rs:287-384` are test stubs and need no change.

**Catalog and command wiring.** `command_catalog.rs` gains
`command_id: "statusline"`, `name: "/statusline"`, no aliases,
`kind: FrontendEffect`, one bare form with `argument_required: false`; the
catalog `version` becomes 19. `command.rs` gains
`Command::new("/statusline", CommandCategory::System,
CommandAction::Builtin(BuiltinSlashAction::StatusLine))` beside `/themes`
(`:525-527`). `app/mod.rs:5873`'s match gains
`B::StatusLine => appearance::dispatch_statusline(self)`, and
`commands/appearance.rs` gains the two-line dispatch that opens
`Dialog::StatusLine`. `/status` is untouched and keeps its dialog.

**The guard is extended, and D9 is why.** `scripts/check_tui_reasoning_surface.py`
applies its existing `CONDITIONAL_ON_REASONING` regex to
`components/status_segments.rs` as well as to `build_status_summary`: the new
module may hold the `reasoning` id as **data** and may read the selection, but it
may not branch on the reasoning **value** to omit the segment. `--self-test`
gains a case that injects `if mode == ReasoningMode::Off { return None }` into
that module and proves the guard rejects it. This is the D9 consequence in
mechanical form: the fact stays unconditional, and the only thing that can hide
the segment is the persisted selection.

## 7. Ordered work packages

**WP1 — facts without behaviour change.** Intent: separate the data from the
labels before adding any option. Acceptance: the footer is **byte-identical** at
120×1 for a fixed fixture — a golden test written against the current rendering
before the code moves, and kept green.

**WP2 — the bar renders segments.** Intent: the bar loses its vocabulary.
Acceptance: `components/status_bar.rs` contains no `match` on a status string,
no `strip_prefix("subagents:")`-style parse, and the reasoning guard still
passes; the golden test is updated **deliberately** to the compact labels, and
the diff is exactly the label list in §6.

**WP3 — the table and the selection.** Intent: one registry of ids, slots and
defaults, and a `compose` that honours a selection. Acceptance: `compose` with
the default selection reproduces WP2's line; with an empty selection it returns
only the pinned segments.

**WP4 — persistence.** Intent: the choice survives a restart and never renders
garbage. Acceptance: round-trip tests for absent, empty, unknown, duplicate and
over-long values; a hostile value (`"../etc", "REASONING", 4 KiB`) yields the
defaults.

**WP5 — the dialog.** Intent: a user can add, remove and reorder without reading
the docs. Acceptance: `space`/`J`/`K`/`enter`/`esc` behave as specified; the
preview updates on every toggle; `esc` restores the previous selection; a pinned
row cannot be toggled.

**WP6 — the command and the registration.** Intent: `/statusline` opens the box
and the catalog agrees. Acceptance: the catalog guard is clean; a completion for
`/status` no longer ambiguously prefixes; `scripts/check_command_catalog_ownership.py`
exits 0.

**WP7 — docs, guard, closeout.** Intent: the contract and the tree agree.
Acceptance: the architecture section names the segment set and the pinned
segments; the guard's new check has a self-test; `verify.sh quick` exits 0.

## 8. Failure, cancellation, restart, contention semantics

- A failed preference write logs and leaves the in-memory selection live; the
  next launch reverts to the stored one. The dialog does not roll back, because
  the display already changed and a rollback would contradict the preview.
- A concurrent write from a second session in the same daemon is last-write-wins
  by key, which is the semantics `user_preferences` already has. There is no
  revision and none is added: the value is display-only, and a lost write costs
  a re-toggle, not a correctness defect.
- `esc` restores the selection captured when the dialog opened, which is the same
  rule the theme picker uses for its preview (`components/dialogs/theme.rs:24-30`).

## 9. Compatibility and migration

Additive. An older snapshot has no `statusline.segments` row, so it reads as the
defaults; no migration and no `STORAGE_LAYOUT_VERSION` bump, because the table
already exists and the key namespace is open. One catalog version bump (18→19)
and one new top-level identity.

## 10. Required tests

- `the_footer_is_byte_identical_after_the_refactor` (WP1) and its compact
  successor (WP2), each asserting on a rendered buffer, not on helper returns.
- `compose` with the default selection equals today's fact set; with an empty
  selection equals the pinned set only.
- `an_absent_key_reads_as_the_defaults`, `an_empty_value_reads_as_pinned_only`,
  `an_unknown_id_is_skipped`, `a_duplicate_keeps_the_first`,
  `an_over_long_value_is_rejected_whole`.
- `overflow_drops_the_middle_before_the_right`: at a width too narrow for the
  selection, the middle segments vanish and the right survives.
- `a_pinned_segment_cannot_be_toggled`.
- `every_reasoning_mode_yields_a_fact`: for each `ReasoningMode` variant the
  composed footer carries the segment when it is selected — the behavioural half
  of the guard.
- `unticking_reasoning_hides_it_while_the_fact_is_still_produced`: with
  `reasoning` absent from the selection the segment disappears, and the chip is
  still pushed by `build_status_summary`.
- `the_guard_rejects_a_conditional_reasoning_segment`: the guard's `--self-test`,
  invoked from `§11`, not re-implemented in Rust.
- `the_catalog_version_moved` does not exist as a test; the catalog guard is the
  check, and it reads the version.

## 11. Required verification commands

```bash
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_tui_reasoning_surface.py
python3 scripts/check_tui_reasoning_surface.py --self-test
python3 scripts/check_frontend_action_set.py
python3 scripts/check_no_hardcoded_models.py
python3 scripts/check_test_assertion_quality.py
cargo test -p codegg-tui --lib -- components::status components::dialogs::status_line
cargo test -p codegg-core --lib -- storage::preferences
cargo test -p codegg-tui --test tui_render
cargo clippy -p codegg-tui --lib --tests -- -D warnings
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md`: the footer section gains the segment set, the default
  selection, the pinned segments, the overflow order, and the reason the bar no
  longer names a fact. The reasoning-indicator section keeps its three
  properties and amends one sentence: the fact is unconditional, while its
  visibility is a user preference (D9, decided 2026-12-02).
- `architecture/command.md`: the command inventory gains `/statusline`; the
  composition census is re-measured by whichever of M003 and M007 lands second
  (`plans/implementation/command-hierarchy-and-completion/005-top-level-budget.md`
  §41-48 records the current numbers and must not be edited by guesswork).
- `architecture/storage.md`: `docs`-visible key list gains `statusline.segments`
  (`:290` lists `KEY_THEME_ACTIVE` in the same table).
- `docs/tui.md`: a `/statusline` entry beside `/themes`.
- `docs/comment-budget.toml`: re-bank if the additions exceed a ceiling.

## 13. Acceptance criteria (externally observable)

1. `/statusline` opens a box listing every element, with the current ones ticked
   and a live preview of the line.
2. Unticking an element removes it from the footer on save; ticking adds it.
3. `J`/`K` reorder within a slot and the footer follows the order.
4. The compact labels are the ones in §6: `build`, not `agent:build`; `minimal`,
   not `reasoning:minimal`; `tasks 3`, not `tasks:3`.
5. The selection survives a restart.
6. A narrow terminal still drops the middle before the right, and the footer is
   still one row.
7. `status` and the undo notice cannot be removed.
8. The reasoning level **can** be removed, and is shown on first launch.

## 14. Stop conditions

- **If the byte-identical WP1 test cannot be made green, stop.** That test is the
  only evidence that the refactor preserved behaviour; without it, every
  subsequent label change is indistinguishable from a regression.
- **If making `reasoning` hideable needs the guard to be weakened rather than
  extended, stop.** D9 is decided, but it authorises a preference, not a weaker
  check: if the extension cannot be written so the guard still fails on a
  state-conditioned omission, the design is wrong and the owner is told rather
  than the check removed.
- **If the `policy` compaction changes `/policy` in a way that loses the field
  names a reader needs, stop** and keep the long form for the segment instead.
  A compact footer is not worth a misleading diagnostics surface.
- **If a segment cannot produce its fact without a new daemon round-trip, drop
  that segment from this milestone** rather than reading storage on a render
  path. `branch` and `cost` are in because both are already cached or computed;
  a segment that is not is a new requirement, not a display option.
- **If the persisted value cannot be bounded to one line of text, stop.** A
  structured value would be a schema decision and needs its own record.

## 15. Closure evidence required

A 120×10 receipt before and after with the same facts, showing the compact
labels; a receipt of the dialog with two segments reordered and the preview
following; the persisted row read back from `user_preferences`; the guard output
including its `--self-test`; the catalog guard's output with version 19;
`verify.sh quick` exit 0.

## 16. Handoff notes

- **`/status` is not this command.** `/status` keeps its identity and its box
  (`crates/codegg-tui/src/command.rs:512`). `/statusline` configures the bottom
  row; a completion listing that shows both is expected and is not a
  duplicate-command defect — M003's rule is one identity per name, not one name
  per prefix.
- **The two pinned segments are a decision, not an oversight.** A footer whose
  every element is removable can be emptied, and an empty row then says nothing
  about whether the turn is running. `status` is the surface's identity and the
  undo notice is the only remaining handle on a destructive action; neither is
  offered as an option.
- **`policy` shortens `/policy` too, deliberately.** `approval:yolo
  sandbox:workspace-write` becomes `yolo · workspace-write` in the one formatter
  both surfaces read (`commands/policy.rs:77`). The alternative was a second
  formatter, which is the defect this corrective exists to remove.
- **D9 is decided: `reasoning` is selectable and on by default.** The owner
  answered on 2026-12-02, against the recommendation to pin it, on the ground
  that a footer element the user cannot remove is an exception they did not ask
  for and `/statusline`'s premise is that the line is theirs. Three edits carry
  it: `pinned: false` in the table, the amended sentence in
  `architecture/tui.md` (the fact is unconditional; its visibility is a
  preference), and the guard extension in §6. The pinned set is therefore
  `status` and `undo` alone, and an emptied footer still says whether the turn is
  running and whether a delete can be undone.
- **Codex's set is a reference, not a target.** Codex 0.171.0 exposes 33
  `StatusLineItem` variants (`codex-rs/tui/src/bottom_pane/status_line_setup.rs`,
  tag `rust-v0.171.0`), stored as `tui.status_line` in `config.toml`, with a
  `Use theme colors` toggle, `space` to toggle, left/right to reorder and a live
  preview. This milestone adopts the four items CodeGG can fill from data it
  already has (`model`, `branch`, `context`, `cost`) and does **not** adopt
  `five-hour-limit`, `weekly-limit`, `thread-credits`, `estimated-thread-cost`
  (no quota or billing source in this product), `hostname` (no probe on the
  render path), `version` (the TUI crate's `CARGO_PKG_VERSION` is not the
  product version, and no product version is threaded into the frontend),
  `thread-id`/`thread-name`/`thread-title` (session identity is `/sessions`),
  `pull-request-number`/`branch-changes` (a remote query, not a cached fact),
  or `raw-output`/`daybreak`/`fast-mode`/`workspace-headline` (no such feature).
  The `Use theme colors` toggle does not exist here because the bar is already
  entirely themed; adding a toggle would offer an unthemed rendering the widget
  cannot produce.
- **No second spinner, no second cadence.** The `activity` segment and the
  `thinking`/`loading` facts render as text in a row the one 100 ms frame table
  already redraws; a segment may not start a timer.

## 17. Amendment (landed 2026-12-02)

Three things moved after this plan was written. Each is recorded here, and each
is a change of the plan rather than a claim that the plan was right.

### 17.1 The status segment carries the shell count

The table in §6 says the `status` segment renders `shell`. It renders
**`shell 2`** — the count travels with the word.

The reason is the chip. Before M007 the bar rendered its chips verbatim, so
the running-shell count was visible as `shell:2` in the activity chain. The
segment table has no `shell` element, so the count had exactly one home: the
activity chain. When the status segment began to speak `shell` for a running
shell, the chip and the segment would have said it twice, and the obvious
repair — suppress the chip whenever the status is `shell` — would have made the
count **invisible** rather than duplicated. `StatusKind::ShellRunning`
therefore carries the count (`StatusKind::ShellRunning(usize)`) and the
segment renders `shell 2`, the same shape `bg 3` already used. Nothing is
lost, and the count is said once.

This is the one place the plan's table was wrong, and it was wrong in the
direction of **losing** information rather than gaining it.

### 17.2 Chip ownership is derived, never listed

The plan says the row must not say the same fact twice and gives the activity
segment the chips the other segments do not own. It does not say **how** a
segment knows what it owns, and that omission is where the implementation went
wrong first.

The first implementation kept a hand-written list of the tags the activity
segment must not render (`OWNED_CHIP_TAGS`). The list omitted `agent`, so the
footer rendered `build` (the agent segment) **and** `agent build` (the raw
`agent:build` chip leaking through). The unit tests could not see it, because
their fixture carried no `agent:` chip to leak — only a live terminal run showed
it.

The rule is now **derived**, and there is no list to keep:

- a segment owns the ids the `SPECS` table lists — so `agent`, `reasoning`,
  `subagents`, `tasks`, `mem`, `policy`, `lsp` and the rest are always their
  own segment's, and the activity chain never speaks them; and
- the status owns the word it is **currently speaking** — so a running shell
  reads `shell 2` and the chip `shell 2` is suppressed, and a security review
  reads `security` and the chip `security` is suppressed, while the chip
  `security` still appears when the status is something else.

`chip_is_owned(tag, facts)` is the whole rule and `status_word(facts)` is the
first token of the rendered status. A new segment therefore cannot silently
double a word that is already on the row, and removing a segment cannot orphan
a chip that was only suppressed because a hand-written list said so.

### 17.3 The selection is mirrored into the global config

The plan says the selection is written to `statusline.segments` in
`user_preferences` and read once at startup, and it does not say what happens
in **socket mode**. The answer is that socket mode has no preference store:
`crates/codegg-cli/src/main.rs` passes `user_prefs = None` when it attaches to
a daemon socket, and `App::set_preferences` ignores the store in
`AppMode::RemoteCore`. A commit there wrote nothing, and the selection was lost
on the next launch — the defect the live receipt found.

The fix follows the **theme**, which solves the same problem the same way: the
selection is also written to the **global config** (`statusline.segments` in
the config file), and the config seeds the selection when the preference store
has no row. The SQLite row still wins when it is present, so an existing
`user_preferences` row is not overridden by a stale config file.

There is still **no daemon request, no protocol change and no authorization
surface**: this is a global frontend display setting, and the config file is
the same kind of store the theme already used for exactly this reason.