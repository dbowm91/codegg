# Harness Usability and Provider Resilience Milestone 008 — Model display and picker

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/008-status.md`

Implementation commits: `36ac6bef7` — feat(model): truthful model display and global /models favorites (M008); `1ccb5bdcd` — fix(model): use legacy-safe Ctrl+p for picker model cycling.

Implementation deviation (2026-12-16): the cycle-all-models chord ships as `Ctrl+p` rather than the `Ctrl+m` wording below, because bare `Ctrl+m` is byte `0x0D` (Enter) in legacy terminal encoding under `architecture/tui.md`'s chord contract. The original requirement text is preserved as drafted.

Repository baseline: `work/workorder2-20261215` at `7d6ecfe39`

Source roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#13-multi-project-and-multi-session-tui`
- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- None required (favorites are an additive daemon-owned global preference; no auth/scheduler change).

Primary class: capability

## 1. Objective

Ensure the session panel and status surfaces display the model actually selected/used for the
session rather than a stale or suffix-matched catalog entry, and add /models favorites, provider
grouping/collapse and ctrl+f/r/m navigation persisted in global user preferences.

## 2. Why this milestone is ready

The session projector/model selection persistence and /models dialog already exist with focused
tests and convergence/reasoning guards. The daemon preference store provides a revisioned
preference boundary. No provider protocol change is required.

## 3. Current implementation evidence

- `crates/codegg-tui/src/app/mod.rs` `reconcile_durable_selection_model` repairs prior UI/runtime
  divergence from `SessionSelectionLoaded` but returns false and logs "leaving the displayed model
  alone" when the runtime model is absent from the catalog; it matches the first catalog entry by
  suffix without provider/connection identity. The session panel gets
  `agent_state.current_model` and the sidebar paints the final path component, so a stale/mismatched
  model (e.g., glm-5.3 while deepseek flash 4.1 is used) can be shown.
- /models dialog in `crates/codegg-tui/src/components/dialogs/model.rs` tracks durable
  connection/model IDs, groups rows by provider/connection, supports filter/paging/reasoning
  left-right, and Enter emits `TuiMsg::SelectModel`. No favorites, provider collapse, or
  ctrl+f/r/m cycling exists. Selection persistence flows through the daemon-owned selection request.
- Global preference boundary: `RuntimePreferenceStore` is principal-scoped revisioned; the
  worktree preference store only allowlists advisor keys and is not general global preferences.
- Status/model surfaces: `components/status_segments.rs` and session panel/sidebar render model;
  `components/dialogs/connection_selection.rs` handles connection choice.
- Guards: `check_model_select_convergence.py`, `check_tui_reasoning_surface.py`; tests in
  `components/dialogs/model.rs` and `tui_model_selection_persist.inc`.

## 4. Invariants that must not regress

- The displayed model is the effective runtime selection (connection + model id); never a stale
  model or first suffix match when the catalog lacks it — display it truthfully using runtime
  identity.
- Model/reasoning selection remains daemon-owned, revision-gated and persisted; UI updates follow
  daemon responses, not optimistic guesses.
- Favorites are global user preferences, persist across sessions/projects/restarts, and include the
  provider/connection name so identical model IDs from different providers are distinguishable.
- Enter activation, filter/paging, reasoning cycling and existing key ownership guards stay valid.

## 5. Scope

### In scope

- Truthful runtime-model display and reconciliation by connection identity/model id; unknown model
  display fallback without drift.
- Global durable favorites store/protocol and /models UI: f toggle, favorites section at top,
  provider grouping and Enter collapse, ctrl+f/ctrl+r/ctrl+m cycling.
- Tests, docs, guards.

### Explicitly out of scope

- Changing provider model catalogs or reasoning capability authority.
- Per-project/per-session favorite scopes (owner chose global user preferences).
- Reordering model selection persistence beyond bug fixes.

## 6. Required production changes

### Core/domain

- Replace suffix-only reconciliation with identity-aware reconciliation using connection id +
  model id from runtime selection/projection; if runtime model is not in the catalog, display the
  runtime model/connection truthfully (do not silently keep a previous model). Ensure the session
  panel and status line read the runtime/effective model for the live or last turn consistently.
- Define favorite key as (connection id, model id, reasoning label/option) and a revisioned global
  preference payload; favorites survive connection catalog refresh and handle missing models
  gracefully (show unavailable favorite or skip per contract, documented).

### Storage and migrations

- Persist favorites in the daemon-owned global user preference store (principal-scoped global, not
  worktree-scoped). Add an additive preference row/key or table migration if no generic global
  preference exists; storage isolated-pool tests and layout-version update only if required by
  existing conventions.

### Protocol and DTOs

- Add revision-gated requests to get/update favorites (or extend existing preference request
  additively), with typed conflict/stale revision responses. Include provider/connection display
  name in rendered favorites (resolved from catalog/connection projection, not a second copy in
  storage if avoidable).

### Runtime and concurrency

- Handle concurrent favorite toggles via revision compare-and-set; UI reflects daemon response and
  reconciles on conflict. Model selection convergence runs on session selection changes, catalog
  refresh and turn start so display cannot drift.

### Frontend or operator surface

- /models dialog: favorite rows/section always at top with provider name; toggle f on selected
  model/reasoning combo adds/removes; provider group headers collapsible with Enter toggling
  collapse/expand; ctrl+f cycles favorite model/reasoning combos, ctrl+r cycles reasoning for current
  model, ctrl+m cycles all models; preserve filter/paging behavior and show key help. Ensure key
  handling is correct in the dialog's input mode and does not conflict with filter typing (guards).
- Session panel/status model display updates to truthful runtime model.

### Documentation and static guards

- Update `architecture/tui.md`, `architecture/protocol.md` if new request shape,
  `architecture/config.md` if preference keys documented, `docs/tui.md`, `docs/models?` if
  present; add/update model convergence/reasoning guards.

## 7. Ordered work packages

### Work package A — Truthful model display reconciliation

Intent: eliminate stale/suffix-matched model display.

Acceptance evidence: tests reproducing selected deepseek flash while stale glm display, unknown
catalog model display, connection-identity matching, turn start/session switch convergence.

### Work package B — Global favorites persistence and protocol

Intent: daemon-owned global favorites with revision safety.

Acceptance evidence: storage/daemon tests for set/remove/get, persistence across restart,
conflict handling, missing model handling.

### Work package C — /models favorites, grouping and cycling keys

Intent: complete keyboard interaction and rendering.

Acceptance evidence: component tests for f toggle, favorites top with provider name, Enter
provider collapse, ctrl+f/r/m cycling, filter/paging; tui-test receipt.

## 8. Failure, cancellation, restart, and contention semantics

Favorites persist across restart; concurrent updates conflict via revision and UI re-reads state.
Selection of a favorite whose model is absent from the catalog reports unavailability without
crashing or substituting another model. Filtering/paging keeps the selected row valid; collapse
state is session-local and does not delete favorites. Cycling wraps deterministically; empty
favorites makes ctrl+f a no-op with feedback.

## 9. Compatibility and migration

Existing model selection requests stay compatible; favorites payload is additive and defaults empty
for existing users. Any preference storage addition is additive migration with isolated-pool tests.
Unknown/removed connections in favorites are tolerated and reported as unavailable.

## 10. Required tests

### Focused unit tests

- Reconciliation by connection + model identity, unknown catalog model display, no stale fallback.
- Favorite key/store revision conflict, add/remove, persistence.
- Dialog keys f/Enter/ctrl+f/r/m and provider grouping/collapse/filter interactions.

### Integration tests

- Daemon preference get/set/conflict and restart persistence.
- TUI model select persist + favorites flow; session panel shows runtime model.

### Restart and recovery tests

- Favorites survive daemon/TUI restart; unavailable favorite model handled.

### Contention and cancellation tests

- Concurrent toggles via stale revision return conflict and converge.

### Security and negative tests

- No provider secrets leaked into favorites DTOs; invalid/stale keys refused; unauthorized preference
  mutation refused per existing authority.

### Migration and compatibility tests

- Existing preference/selection data loads with empty favorites; old requests parse.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- model
cargo test -p codegg-tui --test tui_render -- tui_render
cargo test -p codegg --lib -- preference
python3 scripts/check_model_select_convergence.py
python3 scripts/check_tui_reasoning_surface.py
scripts/verify.sh quick
```

## 12. Documentation updates

- `architecture/tui.md` — model display truthfulness, /models keys, grouping/favorites.
- `architecture/protocol.md` / storage doc if preference request or store layout changes.
- `docs/tui.md` — user-facing favorites and key bindings; `docs/configuration.md` if needed.

## 13. Acceptance criteria

- The session panel/status shows the model actually used (e.g., deepseek flash 4.1) and never a
  stale model; runtime models absent from the catalog display truthfully.
- In /models, f toggles favorite for the selected model/reasoning combo; favorites always appear at
  top and indicate provider name; f removes when already favorite; favorites persist globally.
- Models are grouped under provider and Enter on a provider collapses/expands all its models.
- ctrl+f cycles favorite model/reasoning combos, ctrl+r cycles reasoning for the current model, and
  ctrl+m cycles all models.

## 14. Stop conditions

- If no daemon-owned global preference storage can be added without a storage layout break beyond
  additive migration, stop and report.
- If key bindings conflict with an accepted input-mode/guard contract that cannot be resolved
  within the dialog, stop and report.

## 15. Closure evidence required

Reconciliation/dialog/preference test output, guard results, docs update, restart persistence
evidence, tui-test receipt if feasible, closure record.

## 16. Handoff notes

Use the isolated `RuntimePreferenceStore`/storage pattern for global preferences and never store
credentials there. The default shell cwd is another worktree; use absolute candidate paths.
