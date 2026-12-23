# Harness Usability and Provider Resilience Milestone 008 — Closure Status

Status: closed 2026-12-16

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/008-model-display-and-picker.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Repository baseline reviewed: `work/workorder2-20261215` at `7d6ecfe39`.
Implementation commits: `36ac6bef7` — feat(model): truthful model display and global /models favorites (M008); `1ccb5bdcd` — fix(model): use legacy-safe Ctrl+p for picker model cycling.
Live receipt performed on the clean tree at `1ccb5bdcd`.

## 1. Executive finding

Milestone 008 is closed. The model displayed by the session panel and status surfaces is the
session's effective durable runtime selection rather than a stale or suffix-matched catalog entry:
`DurableModelSelection` carries connection identity, `resolve_durable_catalog_entry` matches
connection + model id, an absent catalog model falls back to `runtime_identity_label` (qualifying
the provider only when several active connections of that kind exist), and reconciliation runs on
`SessionSelectionLoaded`, catalog refresh, `TurnStarted` and session switch without letting a reply
for another session overwrite the active display.

Global favorites are daemon-owned, principal-scoped, revision-gated user preferences in the
additive migration v105 `model_favorites` table (`ModelFavoriteStore` with `BEGIN IMMEDIATE`
compare-and-set; `CoreRequest::ModelFavoritesGet`/`ModelFavoritesSet`; `CoreResponse::ModelFavorites`;
`ModelFavoriteDto`). The `/models` picker paints a pinned `★ Favorites (N)` block above provider
groups, resolves provider/connection identity from the live connection projection, marks missing
favorites `(unavailable)`, toggles favorites only from daemon-confirmed responses (a stale revision
shows `Favorites not saved: …` and reloads; load failure shows `Favorites unavailable: …`; no
optimistic edit and no toast site), collapses/expands a provider group with `Enter`, and owns
`Ctrl+f` favorite cycling, `Ctrl+r` reasoning cycling and model cycling as chords in both Normal
and Insert modes without typing into the filter.

The exact-head `tui-test` receipt at `1ccb5bdcd` proves model refresh, truthful current-row
display, `Ctrl+p` cycle-all-models, daemon-confirmed favorite add/remove at revisions 0 → 1 → 1 → 2,
pinned provider-labeled favorites, provider collapse/expand, Insert-mode chord isolation, and
persistence across a fresh daemon and TUI restart, using a credential-free loopback catalog
(`openai/alpha-one`, `openai/alpha-two`). During receipt development, pressing the planned
`Ctrl+m` binding selected the highlighted model and closed the box: bare `Ctrl+M` is byte `0x0D`
(`Enter`) in legacy terminals, which the codebase's chord contract forbids. The cycle-all-models
chord was corrected to legacy-safe `Ctrl+p` (matching the app's model-cycle chord) in
`1ccb5bdcd`, with guard rules and self-tests preventing `Ctrl+m` from returning; docs and tests
were updated together. Focused tests, the extended convergence guard (21 self-test cases), the
reasoning/storage/dialog guards and `scripts/verify.sh quick` passed. Live OpenScale acceptance
and agentfindings iterations remain Milestone 009's responsibility and are not claimed here.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Display the effective runtime model; reconcile by connection identity; never keep a stale or suffix-matched model when the catalog lacks the runtime model | `crates/codegg-tui/src/app/state/agent.rs::DurableModelSelection`; `crates/codegg-tui/src/components/dialogs/model.rs::{resolve_durable_catalog_entry,runtime_identity_label}`; `crates/codegg-tui/src/app/mod.rs::{reconcile_durable_selection,reconcile_stored_durable_selection,clear_durable_selection_for_session}`; tests `the_durable_selection_overrides_a_diverging_displayed_model`, `a_durable_selection_absent_from_the_catalog_displays_its_runtime_identity`, `durable_selection_resolves_the_bound_connection_not_a_same_kind_sibling`, `switching_sessions_drops_the_previous_sessions_durable_selection`, `session_vitals_follow_the_reconciled_runtime_model` | pass | Catalog refresh, `TurnStarted` and session switch converge; another session's reply cannot overwrite the active display via `SessionSelectionLoaded` active-session guard |
| Model/reasoning selection stays daemon-owned, revision-gated and persisted; UI updates follow daemon responses | `tui_model_selection_persist` tests `committing_a_model_in_the_dialog_persists_it_to_the_daemon`, `a_refused_selection_is_reported_rather_than_shown_as_accepted`, `restoring_a_session_with_its_own_selection_does_not_overwrite_it`, `a_fresh_session_adopts_a_model_chosen_before_it_existed`; `commands::session_selection::tests::*favorites*`; guard `check_model_select_convergence.py` | pass | Existing selection convergence preserved; favorites add new revision-gated requests |
| Favorites are global user preferences persisted in the daemon store, survive sessions/projects/restarts, distinguish provider/connection identity, and mark absent catalog models unavailable without substituting | `crates/codegg-core/src/approval.rs::{ModelFavoriteStore,MODEL_FAVORITE_SCHEMA_STATEMENTS}` (migration v105 `model_favorites`); `crates/codegg-protocol/src/core.rs::{ModelFavoriteDto,CoreRequest::ModelFavoritesGet,CoreRequest::ModelFavoritesSet,CoreResponse::ModelFavorites}`; `src/core/daemon_ops.rs` favorites arms; `crates/codegg-tui/src/app/mod.rs::{toggle_model_favorite,apply_model_favorites_loaded,apply_model_favorites_set_finished,sync_model_favorites_to_dialogs}`; `components/dialogs/model.rs::{favorite_section,favorite_row_display,favorite_provider_label,cycle_favorite}`; tests `model_favorites_round_trip_with_compare_and_set`, `model_favorites_are_principal_scoped`, `model_favorites_survive_restart_and_corrupt_rows_degrade_to_empty`, `model_favorites_round_trip_conflicts_and_survive_daemon_restart`, `favorites_toggle_persists_removes_and_survives_a_picker_restart`, `favorites_render_at_the_top_with_provider_identity_and_unavailable_marks`, `ctrl_f_cycles_favorites_with_wrap_and_reports_empty_and_unavailable`; receipt 03/05/06/08/09/10 and `db/model-favorites-{initial,after-add,after-restart,after-remove}.txt` | pass | `local-owner` row revisions 0 initial/no row → 1 `openai/alpha-two` → 1 after restart → 2 `[]` after removal |
| `f` toggles the selected model/reasoning combo as a favorite; favorites appear at the top with provider name; `f` removes an existing favorite | `components/dialogs/model.rs::{toggle_selected_favorite,handle_key,hint_line}`; tests `f_in_normal_emits_the_selected_model_and_reasoning_combo`, `f_in_insert_types_the_filter_and_never_toggles`, `f_on_a_provider_header_explains_that_a_model_must_be_selected`, `hints_advertise_the_favorites_and_cycling_keys`; receipt text `03-favorite-added.txt` (`★ Favorites (1)` before `✓ alpha-one`, `★ openai/alpha-two · default`), `09-favorite-removed.txt` | pass | Receipt proves `Ctrl+p` selected alpha-two before `f`, favorites block precedes models, and removal leaves both model rows |
| Models grouped by provider; `Enter` on a provider header collapses/expands its models; collapse is session-local and never deletes favorites | `components/dialogs/model.rs::{header_cursor,toggle_header_collapse,display_rows,select_up,select_down}`; tests `enter_on_a_provider_header_collapses_and_expands_its_models`, `filtering_keeps_the_cursor_valid_when_the_matching_group_is_collapsed`, `ctrl_f_expands_a_collapsed_group_of_the_selected_favorite`; receipt `05-provider-collapsed.txt` (`▸ openai (collapsed)`, favorite retained, model rows hidden) and `06-provider-expanded.txt` | pass | Collapse state is a per-dialog set, not persisted |
| `Ctrl+f` cycles favorite combos, `Ctrl+r` cycles reasoning for the highlighted model, and the cycle-all-models chord cycles filtered models; chords own their keys in Normal and Insert | `components/dialogs/model.rs::handle_key` control block calls `cycle_favorite`, `cycle_reasoning_shortcut`, `cycle_all_models` before mode dispatch, with `Ctrl+p` for model cycling; tests `ctrl_f_cycles_favorites_with_wrap_and_reports_empty_and_unavailable`, `ctrl_f_in_insert_cycles_instead_of_typing_f`, `ctrl_f_expands_a_collapsed_group_of_the_selected_favorite`, `ctrl_r_cycles_the_reasoning_of_the_highlighted_model`, `ctrl_p_cycles_all_filtered_models_and_wraps`, `control_chords_do_not_enter_text_into_the_add_model_form`; receipt `02-empty-favorite-notice.txt`, `03-favorite-added.txt`, `04-insert-chords-no-filter.txt` (INS, filter placeholder intact), `08-restart-persisted.txt`, `10-empty-favorite-after-remove.txt`; guard rule + self-test | pass | Deviation recorded: bare `Ctrl+m` is `0x0D`/Enter in legacy terminals; shipped as `Ctrl+p` in `1ccb5bdcd`. Filter/paging behavior preserved |
| Filter/paging and key ownership guards stay valid; existing reasoning surface and dialog contracts do not regress | `scripts/check_model_select_convergence.py` (pass; 21 self-test cases), `scripts/check_tui_reasoning_surface.py` (5/5 + self-test), `scripts/check_dialog_frame_conformance.py` (49 modules, 1 exception), `scripts/check_tui_dialog_input_reachability.py` (PASS), `scripts/check_storage_catalog.py` (127/127) | pass | Guard count unchanged; convergence guard extended rather than adding a script |
| Security and negative contracts: no provider secrets in favorites DTO/store; principal-scoped; invalid/duplicate keys refused; stale revision conflict reloads; corrupt rows degrade to empty; unauthorized mutation refused | `crates/codegg-core/src/approval.rs` validation bounds (`MAX_MODEL_FAVORITES` 64, 64 KiB payload, duplicate/empty refusal), tests `model_favorites_refuse_invalid_and_duplicate_keys`, `concurrent_model_favorite_writes_produce_one_winner_and_one_conflict`, `model_favorites_survive_restart_and_corrupt_rows_degrade_to_empty`; `src/core/daemon.rs` tests `model_favorites_refuse_poolless_writes_and_unregistered_remote_principals`, `model_favorites_round_trip_conflicts_and_survive_daemon_restart`; protocol compatibility test `model_favorites_requests_round_trip_and_tolerate_an_older_payload`; TUI tests `favorite_conflict_surfaces_a_notice_and_reloads_the_daemons_list`, `favorites_load_failure_preserves_the_previous_list_and_reports_a_dialog_notice`, `favorites_toggle_while_loading_requests_a_reload_and_signals_the_operator`; authorization descriptors `model_favorites_get`/`model_favorites_set` | pass | Store contains only connection id, model id and reasoning override; no secret fields. Toast disposition unchanged (dialog notice instead) |
| Compatibility and migration: additive v105 table, existing selection requests unchanged, older payloads parse, storage catalog regenerated | `crates/codegg-core/src/approval.rs::MODEL_FAVORITE_SCHEMA_STATEMENTS` appended by migration v105; `architecture/session.md`, `architecture/storage-catalog.md`, `docs/storage-table-owners.toml`; `scripts/check_storage_catalog.py` 127 tables / 227 indexes, layout 105; `model_favorites_requests_round_trip_and_tolerate_an_older_payload` | pass | Additive table keyed by `principal_id`; existing users load with empty favorites |

## 3. Production implementation evidence

- **Work package A — truthful model display.** `crates/codegg-tui/src/app/state/agent.rs`:
  `DurableModelSelection`. `crates/codegg-tui/src/components/dialogs/model.rs`:
  `resolve_durable_catalog_entry`, `runtime_identity_label`. `crates/codegg-tui/src/app/mod.rs`:
  `reconcile_durable_selection`, `reconcile_durable_selection_model`,
  `reconcile_stored_durable_selection`, `clear_durable_selection_for_session`, and convergence
  wiring on catalog refresh, `TurnStarted` and session switch. `crates/codegg-tui/src/runtime/command_dispatch.rs`:
  `SessionSelectionLoaded` updates only the active session (other-session replies can clear a
  stored selection but never overwrite the active display).
- **Work package B — global favorites persistence and protocol.**
  `crates/codegg-core/src/approval.rs`: `ModelFavorite`, `ModelFavoriteState`,
  `ModelFavoriteStore::{get,set}` (principal-scoped, `BEGIN IMMEDIATE` compare-and-set on
  `revision`, typed `PreferenceError::Conflict`, payload bounds, corrupt-row degradation) and
  `MODEL_FAVORITE_SCHEMA_STATEMENTS` (migration v105 `model_favorites`).
  `crates/codegg-protocol/src/core.rs`: `ModelFavoriteDto`,
  `CoreRequest::ModelFavoritesGet`/`ModelFavoritesSet`, `CoreResponse::ModelFavorites`.
  Authorization: Global descriptors `model_favorites_get`/`model_favorites_set` (audit
  uninstrumented, matching preference reads/writes). `src/core/daemon_ops.rs`: request routing,
  `model_favorite_to_dto`/`model_favorite_from_dto`, `preference_conflict` and
  `invalid_model_favorites` refusals.
- **Work package C — `/models` favorites, grouping and cycling.**
  `crates/codegg-tui/src/components/dialogs/model.rs`: `FavoriteSection` pinned block,
  `favorite_provider_label`, `favorite_row_display` with `(unavailable)` suffix and overflow,
  `favorite_section`/`select_model_extras` painted before the model list, Normal-mode `f` toggle
  emitting `TuiMsg::ToggleModelFavorite` (Insert keeps literal typing), provider header
  `header_cursor` + `toggle_header_collapse` with `▸ {label} (collapsed)`, `cycle_favorite`
  (wrap, expand collapsed target, empty/unavailable notices), `cycle_reasoning_shortcut`,
  `cycle_all_models` bound to `Ctrl+p`, and footer hints. `crates/codegg-tui/src/app/mod.rs`:
  `toggle_model_favorite` sends only the last confirmed revision, never mutates
  `ui_state.model_favorites` optimistically; `apply_model_favorites_loaded` applies the daemon
  list to both dialog copies or shows `Favorites unavailable: …`; `apply_model_favorites_set_finished`
  applies confirmed state or shows `Favorites not saved: …` and reloads on conflict.
  `crates/codegg-tui/src/runtime/command_dispatch.rs`: `ModelFavoritesLoad`/`Loaded`/`Set`
  command completions.
- **Guard extension.** `scripts/check_model_select_convergence.py`: M008 rules for
  connection-identity reconciliation and runtime-identity qualification, active-session guard,
  favorites daemon/CAS/no-optimistic/conflict-reload, dialog keys/order, and the legacy-safe
  `Ctrl+p` chord with a rejection of bare `Ctrl+m`; self-test expanded to 21 cases and passing.
- **Documentation.** `architecture/tui.md` (truthful display, `/models` key table, favorites,
  collapse, chords incl. the `Ctrl+m`→`Ctrl+p` rationale), `architecture/protocol.md`
  (Model request/response additions and M008 implementation note), `architecture/session.md`
  (v105 `model_favorites`), `architecture/provider.md` (model favorites), `architecture/overview.md`
  (`Verified counts` and count reconciliation), `docs/tui.md` (picker table/behavior), and
  `docs/providers.md` (favorites and grouping).

## 4. Verification executed

### Commands run at `1ccb5bdcd`

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib --locked -- model_favorite
CARGO_BUILD_JOBS=2 cargo test -p codegg-protocol --lib --locked -- model_favorites
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- preference
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib --locked -- model_favorites
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- model
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- favorites
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked -- favorite
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked -- tui_model_selection_persist
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked -- tui_render
CARGO_BUILD_JOBS=2 cargo build -p codegg-cli --bin codegg --locked
python3 scripts/check_model_select_convergence.py
python3 scripts/check_model_select_convergence.py --self-test
python3 scripts/check_tui_reasoning_surface.py
python3 scripts/check_storage_catalog.py
python3 scripts/check_dialog_frame_conformance.py
python3 scripts/check_tui_dialog_input_reachability.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
scripts/verify.sh quick
```

### Results

- `codegg-core -- model_favorite`: 5 passed, 0 failed.
- `codegg-protocol -- model_favorites`: 2 passed, 0 failed.
- `codegg -- preference`: 5 passed, 0 failed.
- `codegg -- model_favorites`: 2 passed, 0 failed.
- `codegg-tui --lib -- model`: 119 passed, 0 failed.
- `codegg-tui --lib -- favorites`: 13 passed, 0 failed.
- `codegg-tui --test tui_render -- favorite`: 2 passed, 0 failed.
- `codegg-tui --test tui_render -- tui_model_selection_persist`: 8 passed, 0 failed.
- `codegg-tui --test tui_render -- tui_render`: 125 passed, 0 failed.
- Guards: `check_model_select_convergence` pass, self-test ok (21 cases);
  `check_tui_reasoning_surface` 5/5 pass; `check_storage_catalog` 127/127 (127 tables,
  227 indexes, layout 105); `check_dialog_frame_conformance` ok (49 modules, 1 recorded
  exception); `check_tui_dialog_input_reachability` PASS; comment budget and test portfolio
  guards pass (19,537 test functions, banked 2026-12-16).
- `scripts/verify.sh quick`: exited 0 (`==> Quick verification passed.`).
- `cargo fmt` ran after the Ctrl+p change; `git diff --check` was clean before commit.

### Exact-head live TUI receipt

Receipt root: `/Users/davidbowman/projects/screenshots/workorder2/receipts/008-model-picker/`.

- `provenance.txt`: HEAD `1ccb5bdcdcf74bff942d29f1bedf9f793f9a33a9`; clean status and diff
  sha256 `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`; binary sha256
  `20e90617434e642882c316a36ed23ed094c5f32d3b451cf9a3fc79e942507870`; `tui-test 0.1.1`.
- `verdict.txt`: `repo_clean_at_run=true`, `git_head=1ccb5bdcdcf74bff942d29f1bedf9f793f9a33a9`,
  `models_grouped_by_provider=true`, `ctrl_f_empty_feedback=true`,
  `favorite_toggle_add_confirmed=true`, `favorite_pinned_top_with_provider_identity=true`,
  `provider_collapse_expand=true`, `ctrl_p_cycles_models=true`,
  `insert_ctrl_chords_do_not_type=true`, `favorite_persists_across_restart=true`,
  `favorite_toggle_remove_confirmed=true`, `favorites_revision_sequence=0,1,1,2`,
  `provider_catalog_only=true`.
- Driver flow (`driver.log`): TUI launched against a loopback synthetic catalog
  (`openai/alpha-one`, `openai/alpha-two`); `/models` shows both under `openai` with
  `✓ alpha-one` current and footer `Ctrl+p model`; `Ctrl+f` with no favorites reports
  `No favorites yet — press f on a model to add one` without typing; `Ctrl+p` moves selection
  to `alpha-two` and `f` adds `★ openai/alpha-two · default` under `★ Favorites (1)` before the
  provider models; Insert-mode `i` + `Ctrl+f`/`Ctrl+r`/`Ctrl+p` keeps the filter placeholder
  and `INS` badge; `k` + `Enter` paints `▸ openai (collapsed)` hiding both model rows while
  retaining the favorite, and `Enter` expands again; `Esc` closes the picker; after stopping the
  TUI and daemon and launching a fresh pair on the same isolated HOME, `/models` shows the
  favorite at revision 1; `Ctrl+f` selects it and `f` removes it at revision 2; `Ctrl+f` again
  reports empty favorites.
- `db/model-favorites-initial.txt` (no row before add), `db/model-favorites-schema.txt`,
  `db/model-favorites-after-add.txt` (revision 1, `openai/alpha-two`),
  `db/model-favorites-after-restart.txt` (revision 1, same row),
  `db/model-favorites-after-remove.txt` (revision 2, `[]`).
- `provider-requests.txt`: only `GET /v1/models` (3 requests); `provider-events.txt` has no
  `unexpected_post` and no chat/inference request. Mock provider binds `127.0.0.1` IPv4 loopback
  only and uses dummy token `s008-local-dummy-token`; no real credentials or owner state were read
  or written.
- Captures: `screens/{01-models-open,02-empty-favorite-notice,03-favorite-added,04-insert-chords-no-filter,05-provider-collapsed,06-provider-expanded,07-dialog-closed,08-restart-persisted,09-favorite-removed,10-empty-favorite-after-remove}.png`
  with matching `text/*.txt` and SHA-256 entries in `captures.log`.
- **Receipt-discovered defect fixed before closure:** the first receipt attempt pressed the
  planned `Ctrl+m` chord and the picker selected the highlighted model and closed instead of
  cycling, because bare `Ctrl+M` is byte `0x0D` (`Enter`) in legacy terminal encoding; the chord
  contract in `architecture/tui.md` forbids bare control-letter collisions. `1ccb5bdcd` rebinds
  cycle-all-models to `Ctrl+p`, updates footer/docs/tests, and adds a guard rule plus self-test
  rejecting bare `Ctrl+m`. The final clean receipt above was captured after the fix.

## 5. Invariant review

- The displayed model is the effective runtime selection: connection + model id reconciliation is
  authoritative; an unknown catalog model displays the runtime identity rather than a previous
  model or a first suffix match; another session's `SessionSelectionLoaded` never overwrites the
  active display.
- Model/reasoning selection and favorites remain daemon-owned: the TUI sends revision-gated
  requests and updates only on daemon responses; there is no optimistic favorites mutation.
- Favorites are global, principal-scoped, additive and secret-free; the key includes connection id,
  model id and reasoning override. Identical model ids from different connections remain distinct,
  and unavailable favorites are marked rather than substituted.
- Collapse state is session-local and never changes stored favorites; filtering re-parks the
  cursor on a visible or collapsed-header row.
- Key ownership: `f` toggles only in Normal; `Ctrl+f`/`Ctrl+r`/`Ctrl+p` are consumed before mode
  dispatch in Insert and Normal and never type their letters; `Ctrl+p` is legacy-safe where bare
  `Ctrl+m` is `Enter`; guards pin the chord block and its order.

## 6. Failure and recovery review

- Favorites load failure keeps the previous list and shows `Favorites unavailable: …` in the
  dialog notice.
- Toggling while favorites are still loading signals the operator and queues a reload instead of
  guessing a list.
- A stale-revision write returns `preference_conflict`; the dialog shows `Favorites not saved: …`
  and reloads the daemon's authoritative favorites. No optimistic entry is kept.
- Corrupt or invalid stored favorites rows decode to empty rather than crashing; invalid keys,
  duplicates, over-limit count/payload and unregistered/poolless principals are refused.
- Restart recovery is proven live (daemon + TUI stop/restart; revision 1 favorite persists) and by
  storage/daemon/TUI tests. Removing a favorite at revision 2 leaves the model list intact.
- Missing favorite model in the catalog is shown `(unavailable)` and `Ctrl+f` reports
  `Favorite unavailable: …` without selecting a substitute.
- The receipt-caught `Ctrl+m` collision is recorded as a resolved finding: pressing it selected
  the model and closed the dialog, not a crash; the legacy-safe `Ctrl+p` binding replaced it and
  the guard rejects the recurrence.

## 7. Migration and compatibility review

- Migration v105 adds only `model_favorites` (`principal_id` primary key, bounded JSON,
  revision, updated_at); no existing table or request is reshaped. Storage layout version is 105
  and the generated storage catalog reports 127 tables / 227 indexes with 127/127 guard checks.
- Existing selection requests remain compatible; `ModelFavoriteDto` defaults connection id and
  reasoning for older payloads, and the protocol test covers round-tripping and an older payload.
- Existing users have no favorites row and therefore an empty revision-0 list; storage corrupt-row
  degradation returns empty.

## 8. Security and negative review

- Favorites are keyed by the authenticated principal; daemon tests refuse poolless writes and
  unregistered remote principals. Reads and writes pass the normal authorization gate at Global
  scope (`model_favorites_get`/`model_favorites_set`).
- Stored favorites contain no API key, token or provider secret field — only connection id,
  catalog model id and optional reasoning override. The dialog resolves provider labels from the
  live connection projection rather than duplicating connection data into storage.
- Payload bounds (64 favorites, 65,536 bytes), validation of model id/reasoning and duplicate-key
  refusal are enforced at the store boundary.
- The receipt used isolated HOME/daemon/workspace roots under the candidate `target/` tree with
  owner marker files, never read or modified owner runtime state, and used a loopback mock
  provider serving only synthetic model ids and a dummy token. Provider logs contain only
  `GET /v1/models`; no inference request or credential appeared.

## 9. Documentation and operations

- `architecture/tui.md`: truthful model display and convergence points, `/models` key table,
  favorites/collapse/chord contracts including the `Ctrl+m`→`Ctrl+p` rationale; re-checked
  2026-12-16.
- `architecture/protocol.md`: Model request/response additions and M008 implementation notes;
  re-checked 2026-12-16.
- `architecture/session.md`: v105 `model_favorites` storage table and ownership; re-checked
  2026-12-16.
- `architecture/provider.md`: model favorites preferences; re-checked 2026-12-16.
- `architecture/overview.md`: verified counts updated and reconciliation recorded; re-checked
  2026-12-16.
- `docs/tui.md` and `docs/providers.md`: user-facing picker keys/favorites/grouping; checked
  2026-12-16.
- `docs/comment-budget.toml` and `docs/test-portfolio.toml`: banked through their sanctioned
  scripts on 2026-12-16; `architecture/storage-catalog.md` and
  `docs/storage-table-owners.toml` regenerated with migration v105.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The exact-head receipt exercises the picker against a loopback synthetic catalog (`openai/alpha-one`, `openai/alpha-two`) rather than a live provider catalog, and performs no inference. | Model catalog parsing, provider grouping, favorites, collapse, chords and persistence are proven through the real TUI/daemon path; live provider catalog/refresh behavior under OpenScale is not separately captured here. | Milestone 009 owns live OpenScale acceptance and agentfindings iterations; this closure does not claim live provider acceptance. |
| low | Live interactive Eggpass OAuth sign-in (ChatGPT/x.ai) was not exercised in this milestone. | OAuth flow and adapters are covered by tests and earlier milestone records; a real browser/owner sign-in remains external. | Record honestly in M009/work-order reporting; do not claim live sign-in. |
| low | Pre-existing unrelated failures remain: `core::daemon::tests::turn_submit_uses_injected_runtime` fails without a trust decision in its fixture, and some `async_cmd_tests` are environment-race flaky; not touched by M008. | Full `codegg` lib suite cannot be reported green as a single run. | Recorded as pre-existing, unrelated defects; M008 focused tests, guards and quick gate are green. |

No unresolved M008 implementation defects remain; the receipt-found `Ctrl+m` defect was fixed in
`1ccb5bdcd` and is recorded in §4 and §6.

## 11. Roadmap disposition

Milestone 008 is complete and closed. Milestone 009 (Live acceptance and agentfindings) remains
ready and now has all of its dependencies (003, 005, 006, 007 and 008) closed. Live OpenScale
acceptance, exact `agentfindings.md` iterations and any corrective plans remain Milestone 009's
responsibility.

## 12. Registry updates

- Registry subsystem row updated to M001–M008 and M010 closed, M009 ready, with the closure record
  for M008 added and the current milestone advanced to M009.
- Implementation-plan table row M008 marked closed with its closure record; row M009 notes its
  dependencies are closed.
- Roadmap milestone status table row 008 marked closed with this closure record; row 009 blockers
  updated to record 003, 005 and 008 closed.

## Source verification

Verified 2026-12-16 against the tree at `1ccb5bdcd` (Milestone 008 implementation plus the
legacy-safe chord correction), the focused/integration test runs listed in §4, the extended
model-select convergence guard with its 21-case self-test, the reasoning/storage/dialog guards,
`scripts/verify.sh quick`, and the clean-tree receipt under
`/Users/davidbowman/projects/screenshots/workorder2/receipts/008-model-picker/`. The unrelated
pre-existing failures in §10 are not counted as Milestone 008 evidence.
