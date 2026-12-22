# Repos Panel Milestone 001 — Closure Status

Status: **closed** (2026-12-19)

Source implementation plan:

- `plans/implementation/repos-panel/001-local-repos-panel.md`

Source subsystem roadmap:

- `plans/subsystems/repos-panel-roadmap.md` (RP001)

Repository baseline reviewed: `d0690908a` on `feat/auto-20261217-8ab62ae2`

Implementation commits:

- `73edb1fed` — feat(repos): add daemon repos panel backend
- `47338de24` — feat(repos): wire /repos panel TUI, commands, and audit coverage
- `eee7b3c10` — fix(repos): stabilize repos dialog confirm, text entry, and session switching

Live receipt: `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp001-local-repos-panel/`

## 1. Executive finding

RP001 is complete. The daemon owns a bounded repositories-panel projection and all
panel mutations; the TUI renders a keyboard-first `/repos` panel with Pinned and
Repositories groups, session actions, pin stack and 24 quick-switch slots, a
daemon-backed directory picker for adding repositories, and a three-column
new-session box. Migration v106 is additive and preserves populated data. All eight
`13` acceptance criteria are met by production code, focused tests, `scripts/verify.sh
quick` (150 passed, 0 failed) and a clean-tree tui-test receipt (71 text captures
with PNG screenshots). Remote host sections, `[`/`]`/`\` overrides and `/ssh` remain
out of scope by plan and are tracked in RP002/RP003.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| 1. `/repos` opens panel with `Pinned` and `Repositories`, local repos named after containing folders, expandable repo rows, multiple sessions per repo | `ReposPanelSnapshotDto`/`RepoGroupDto`/`RepoRowDto` in `crates/codegg-protocol/src/dto.rs`; `components/dialogs/repos.rs` render; daemon test `repos_snapshot_pins_labels_and_unpins_back_into_repository`; receipt captures 01, 09, 32, 40 | pass | Repo label is containing directory basename (`repo_label_for_root`). Remote host group rendering reserved for RP003. |
| 2. Session keys `p` pin/unpin stack, `r` inline rename (Enter/Esc/blank), Delete/Backspace confirm delete, `a` archive confirm, `f` same-worktree fork, `Shift+F` new-worktree fork, `n` new-session box | TUI tests `session_keys_emit_their_intents`, `inline_rename_submits_changed_title_and_cancels_on_blank_or_escape`, `confirmations_capture_pending_repos_action_and_clear_on_push`, `closing_confirm_dialog_clears_pending_repos_actions`, `a_long_repository_removal_message_wraps_inside_the_confirm_dialog`; daemon/core tests `pin_stack_appends_compacts_and_preserves_archived_pins`, `fork_titles_increment_and_skip_archived_but_not_deleted_titles`, `concurrent_forks_of_one_parent_allocate_distinct_titles`; receipt 18–20, 20b–20c, 41–44, 45–50, 54–56 | pass | Confirm cancel clears pending payload before `close_dialog`; long delete/remove text wraps and grows the confirm dialog. |
| 3. Pinned sessions owned by repo, all session keys, slot labels and Normal-mode quick switch, unnumbered beyond 24 | `REPOS_PIN_LABELS` (24 labels `1..9,0,-,=,!,@,#,$,%,^,&,*,(,),_,+`); `quick_switch_label_set_is_exactly_the_24_pin_slots`, `quick_switch_matches_pinned_slot_labels_and_ignores_absent_slots`, `quick_switch_key_is_consumed_only_in_main_composer_normal_mode`; receipt 45–48, 51–53, 68 (150x70 shows 25 rows, slot 24 `+` then `·`), 69 (`=` → slot 12), 70 (`0` → slot 10) | pass | Quick switch consumed only in main composer Normal mode; absent slots no-op without typing leakage. Archived pinned row is retained hidden and labels compact over visible pins. |
| 4. Repo Delete removes listing after confirm without deleting files/workspace/worktree, archives sessions; re-add restores repo and project-removal sessions, user archives stay archived | `remove_project_for_panel`/`restore_project_for_panel` in `project_catalog.rs`; daemon test `repos_remove_and_re_register_restore_removed_sessions_only`; core tests `archive_cause_round_trips_and_normalizes_unknown_causes`, `pin_stack_appends_compacts_and_preserves_archived_pins`; project_catalog 27 tests; receipt 59–62 (files and worktrees intact, `Beta One` revived, `Beta Archived` stays archived); final DB 36 live sessions incl. soft-deleted | pass | Removal archives active sessions with `project_removal` cause; restore unarchives only that cause; pins returned in original relative order. |
| 5. `Shift+A` local/remote choice, daemon-backed picker at `~`, `d` mkdir, `a`/Enter select + confirm, remote choice visible shell | Daemon test `repos_directory_browse_and_create_return_typed_errors`; TUI tests `repository_header_actions_and_add_target_flow`, `directory_picker_navigates_mkdir_and_selects`, `directory_error_is_shown_and_keeps_picker_usable`, `created_directory_is_highlighted_and_rendered`; receipt 02–09, 61 | pass | Bounds: 500 entries, 4096-byte path, 255-byte name; typed errors; TUI performs no local filesystem access. Remote shell is a visible placeholder wired in RP003. |
| 6. New-session box: repo/worktree/branch columns, h/l/arrows/j/k/Ctrl+u/Ctrl+d, NOR/INS filters, Enter advances, `a`/last Enter starts, defaults configurable, `n` then `a` starts | TUI tests `new_session_navigates_three_options_and_starts_on_base_branch`, `new_session_filter_typing_filters_repos_and_enter_keeps_filter`, `new_session_new_branch_target_field_and_blank_fallback`, `new_session_local_and_existing_worktrees_start_without_branches`, `new_session_defaults_follow_repos_config`, `new_session_a_shortcut_on_repo_step_starts_with_defaults`, `new_session_from_pinned_row_defers_to_default_project_resolution`; daemon test `repos_new_session_options_resolve_branches_and_start_local_session`; config test `repos_config_defaults_and_fallbacks_are_stable`; receipt 10–17, 21–31, 64–67 (CFG2 local/feature, CFG3 branch feature, pinned row resolves last-worked `beta`) | pass | Unknown worktree value falls back to `new`; pinned-row `n` uses current/last-worked/config default/alphabetical resolution; existing/local branch read-only. |
| 7. Status bubbles green completed, blue partial, red error, gray open; active session single-line right-border spinner; live and resets after daemon restart | `activity_bubble_color` fixed traffic-light policy colors (dark: `#50c878`/`#78b4ff`/`#ff5050`/`#64646e`; light variants); `activity_bubbles_keep_traffic_light_colors_under_cyber_red_theme`, `activity_bubbles_use_policy_colors_and_spinner_stays_visible_when_narrow`, `active_turn_detection_covers_pinned_and_remote_rows`; `src/core/repos_activity.rs` memory-only registry; receipt 32–40 (36 active + 36b narrow spinner, 38 partial subagent), 63 restart resets all eight rows to gray `#64646e inactive` | pass | Activity is not persisted; daemon restart intentionally reports open/gray until new live events. |
| 8. All tui-test flows pass and receipted; focused tests, migration/reopen, guards, quick pass; no TUI local filesystem access | Migration v106 test `migration_v106_preserves_archived_rows_and_pins_across_reopen`; `scripts/verify.sh quick` 150/0; receipt `captures.log` 70 numbered captures plus `12b`, all pass, `provenance.txt` at clean `eee7b3c10`; `check_tui_files_no_local_fs.py` in quick; repo add/pin/directory requests go through `CoreRequest` | pass | Protocol unit filter `cargo test -p codegg-protocol -- repos` matched 0 of 380 tests; protocol DTOs are exercised indirectly by daemon integration tests (see `4). |

Additional plan requirements:

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Migration v106 additive, populated reopen preserves archived rows/pins | `migration_v106_preserves_archived_rows_and_pins_across_reopen`; `STORAGE_LAYOUT_VERSION` 106; `architecture/storage-catalog.md` updated | pass | Legacy archived rows default to user cause; pins round-trip; `session_pin` cascades on session delete. |
| Unique incrementing fork naming shared by both fork paths | `allocate_fork_title` / `fork_as`; `fork_titles_increment_and_skip_archived_but_not_deleted_titles`, `concurrent_forks_of_one_parent_allocate_distinct_titles`; receipt 54–56 | pass | Titles `<parent> <n>` from n=1 skipping non-deleted collisions; archived titles may be reused. |
| Authorization and audit | Policy descriptors and custom post-effect audit (`emit_repos_audit` / `session_create_event`); refusal/audit manifests updated via sanctioned commands; quick guards pass | pass | Generic `emit_audit_for_authorized` skips Repos mutations to avoid double entries; panel reads are read-only. |
| Bounds and stale-response fences | `MAX_REPOS_DIRECTORY_ENTRIES=500`, `MAX_REPOS_DIRECTORY_PATH_BYTES=4096`, `MAX_REPOS_DIRECTORY_NAME_BYTES=255`, `MAX_REPOS_PANEL_SESSIONS=2000`; TUI tests `stale_snapshot_generations_are_ignored`, `request_fence_drops_stale_completions_and_keeps_previous_on_error`, `options_request_is_generation_fenced_per_project`, `directory_requests_supersede_and_created_entries_are_folded_in`, `reset_accepts_a_restarted_daemon_generation` | pass | Generation fences and request slots keep previous snapshot on error. |
| Config defaults | `ReposConfig` in `crates/codegg-config/src/schema.rs` with `new_session_worktree`, `new_session_branch`, `default_repository` and accessors; `docs/configuration.md`, `architecture/config.md` updated; `repos_config_defaults_and_fallbacks_are_stable` | pass | Optional block; unknown/blank fallback safe. |
| No TUI local filesystem access | `check_tui_files_no_local_fs.py` passes in quick; all browse/mkdir/register handled by daemon RPCs | pass | Daemon handler bounded blocking work with typed errors. |

## 3. Production implementation evidence

- **Storage/domain** — migration v106 adds `session.archive_cause` (legacy default user)
  and `session_pin` (`session_id` key, stack order) with `idx_session_pin_order`;
  `SessionStore` gains `toggle_pin`, `archive_cause`, `normalize_archive_cause`,
  `allocate_fork_title`, `fork_as`/`fork_as_with_title`, `soft_delete` pin cleanup;
  `ProjectCatalog` gains `remove_project_for_panel` and `restore_project_for_panel`
  with `ProjectPanelRemoveResult`/`ProjectPanelRestoreResult`.
- **Protocol** — 7 additive `CoreRequest` variants (`ReposPanelQuery`,
  `ReposPinToggle`, `ReposProjectRemove`, `ReposDirectoryList`,
  `ReposDirectoryCreate`, `ReposNewSessionOptions`, `ReposNewSessionStart`) and
  snapshot/directory/options responses plus DTOs (`ReposPanelSnapshotDto`,
  `RepoGroupDto`, `ReposDirectoryEntryDto`, `ReposDirectoryListDto`,
  `ReposNewSessionOptionsDto`, `SessionActivityDto`, `REPOS_PIN_LABELS`).
- **Daemon** — `src/core/daemon_repos.rs` owns the bounded snapshot projection,
  directory listing/mkdir, pin toggle, remove/restore, new-session options and
  start; `src/core/repos_activity.rs` owns the memory-only activity registry
  (`observe`/`snapshot`/`revision`/`forget`) and invalidation; new-session
  options compose existing branch/worktree read paths and the existing
  launch/create/fork paths. Repos mutations emit custom audit entries.
- **Config** — `ReposConfig` plus accessors `new_session_worktree_kind`,
  `new_session_branch_name`, `default_repository_selector`.
- **TUI** — `components/dialogs/repos.rs` (`ReposDialog`, modes Browse/AddTarget/
  RemoteShell/DirectoryPicker/NewSession, hosted and dialog rendering, traffic-light
  bubbles, spinner, confirm wrap integration); `commands/repos.rs` (panel open/refresh,
  pin/remove/register/options/start/directory/activate/quick-switch, generation
  fences); `app/state/repos.rs` (`ReposState`, `ReposConfigDefaults`, snapshot
  adoption, default project resolution); `app/input.rs` message routing; `app/types.rs`
  `Dialog::Repos`; `components/component.rs` `DialogType::Repos` and
  `docks_as_viewer`; `dialog_map.rs` `Repos` → `SidePanelId::Repos`; `panels/mod.rs`
  `SidePanelId::Repos` in `ALL`; `components/dialogs/confirm.rs` wrapping height;
  `app/mod.rs` transcript clear on session switch; `commands/repos.rs` quick-switch
  Normal-mode consumption.
- **Not in RP001 (planned elsewhere)** — remote host group population, remote
  directory picker, remote sessions (RP003); `[`/`]`/`\` temporary overrides and
  persisted layout rules (RP002); archived-session/repository recovery UI; remote
  worktree/branch creation (R006/RP003).

## 4. Verification executed

### Commands run

```bash
cargo test -p codegg-core --test core_session -- repos_panel
cargo test -p codegg-core --test core_queue_catalog -- project_catalog
cargo test --test core_daemon -- repos_panel
cargo test -p codegg-config -- repos
cargo test -p codegg-protocol -- repos
cargo test -p codegg-tui --lib -- repos
cargo test -p codegg-tui --lib
cargo fmt --all -- --check
git diff --check
python3 scripts/check_comment_budget.py --bank
python3 scripts/check_first_party_skills.py --bank
python3 scripts/check_test_portfolio.py --bank --reason 'RP001 repos panel fixes added 8 focused tests (confirm wrap and cancel, transcript switch and draft, activity bubble colors, docking text-entry guard, pinned-row new session)'
scripts/verify.sh quick
bash /Users/davidbowman/projects/screenshots/workorder5/receipts/rp001-local-repos-panel/driver/run-rp001-local-repos-panel.sh
```

### Results

- `cargo test -p codegg-core --test core_session -- repos_panel` — **5 passed,
  0 failed** (30 filtered): `migration_v106_preserves_archived_rows_and_pins_across_reopen`,
  `archive_cause_round_trips_and_normalizes_unknown_causes`,
  `fork_titles_increment_and_skip_archived_but_not_deleted_titles`,
  `pin_stack_appends_compacts_and_preserves_archived_pins`,
  `concurrent_forks_of_one_parent_allocate_distinct_titles`.
- `cargo test -p codegg-core --test core_queue_catalog -- project_catalog` —
  **27 passed, 0 failed** (95 filtered).
- `cargo test --test core_daemon -- repos_panel` — **4 passed, 0 failed**
  (520 filtered): `repos_directory_browse_and_create_return_typed_errors`,
  `repos_snapshot_pins_labels_and_unpins_back_into_repository`,
  `repos_remove_and_re_register_restore_removed_sessions_only`,
  `repos_new_session_options_resolve_branches_and_start_local_session`.
- `cargo test -p codegg-config -- repos` — **1 passed, 0 failed** (182 filtered):
  `schema::session_panel_config_tests::repos_config_defaults_and_fallbacks_are_stable`.
- `cargo test -p codegg-protocol -- repos` — **0 matched, 0 failed** (380 filtered).
  No protocol unit test name contains `repos`; protocol DTO serialization and
  round-trips are covered indirectly through the daemon integration tests above.
  Recorded as an evidence gap rather than a pass.
- `cargo test -p codegg-tui --lib -- repos` — **44 passed, 0 failed** (4029
  filtered), including all `app::state::repos::tests`, `commands::repos::tests` and
  `components::dialogs::repos::tests` plus
  `components::dialogs::confirm::tests::a_long_repository_removal_message_wraps_inside_the_confirm_dialog`.
- `cargo test -p codegg-tui --lib` — **4073 tests: 4070 passed, 2 failed,
  1 ignored** in 28.55s. The two failures are the known baseline:
  `async_cmd_tests::attach_mode_with_a_remote_channel_still_uses_the_remote_input_path`
  and `async_cmd_tests::socket_daemon_mode_never_takes_the_remote_input_path`.
  No repos-panel test failed and no test was weakened.
- `cargo fmt --all -- --check` — exit 0; `git diff --check` — exit 0.
- Pre-bank `scripts/verify.sh quick` exited 1 on three manifest guards only
  (comment budget, first-party skills budget, test portfolio ceiling). Banked via
  the sanctioned commands above: comment budget `1681 files, 145038 comment lines,
  1297217 words, ratio 0.1227`; skills `28 skills, 342910 bytes`; test portfolio
  ceiling `19835` (banked 2026-12-19 at `eee7b3c106aa`). Individual guard re-runs
  passed including `check_doc_budget.py` (`AGENTS.md` 25188 bytes, budget 32768,
  skills 28/28).
- Post-bank `scripts/verify.sh quick` — **exit 0, guards 150 passed, 0 failed in
  88.7s**, `==> Quick verification passed.`
- Live tui-test receipt — driver run at clean `eee7b3c10` (git status and diff
  hashes empty at run start), binary SHA-256
  `ecb568c5e39a41485d9f768d460fcc12e0ec6dc65aac9f2ee21fe899ac1aaf7a`,
  `tui-test 0.1.1`, isolated runtime root and daemon, 71 text captures, 71 PNG
  screenshots, 21 cell JSON dumps, 8 logs, provider event/request logs. Captures
  01–70 (plus `12b` assertion) fully passed; `captures.log` records 163 text/screenshot
  entries. Receipt `receipt.md` at
  `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp001-local-repos-panel/receipt.md`
  documents each capture and the known limitations.

## 5. Invariant review

- TUI performs no local filesystem reads/mutations: directory browse/mkdir and
  repository registration are daemon `CoreRequest`s; `check_tui_files_no_local_fs.py`
  passes in quick; TUI tests assert request emission only.
- Project/session/workspace ownership, authorization, audit and transcript storage
  remain authoritative; pins are additive and removal never deletes files,
  worktrees, projects or session rows (receipt 60/log `beta-worktrees-after-remove.txt`,
  final DB 36 live sessions including soft-deleted session).
- Removing a repository archives sessions with `project_removal` cause; restore
  unarchives only that cause; individually user-archived sessions stay archived
  (core tests, daemon test, receipt 62).
- Existing archive/delete/rename/fork/launch behaviors remain compatible except the
  deliberate unique incrementing fork-title rule, covered by updated tests.
- Activity state is memory-only (`ReposActivityRegistry`); restart resets all rows to
  open/gray (receipt 63).
- Panel query/update requests are bounded and generation-fenced; stale completions
  are dropped and errors keep the previous snapshot (TUI state/command tests).
- `scripts/verify.sh full` was never run; `scripts/verify.sh quick` remained under
  the three-minute budget (88.7s guard phase; workspace type-check included in the
  same passing run).

## 6. Failure and recovery review

- **Concurrency**: concurrent forks of one parent allocate distinct titles
  (`concurrent_forks_of_one_parent_allocate_distinct_titles`); pin mutations and
  remove/restore run in store transactions through the daemon handler.
- **Cancellation/confirm races**: closing a confirm dialog clears pending
  repositories actions (`closing_confirm_dialog_clears_pending_repos_actions`);
  clarify prompt streams cancelled by the receipt provider released cleanly.
- **Daemon restart**: pins, archive causes, projects and archived state persist in
  SQLite; activity resets to open/gray; TUI generation reset accepts a restarted
  daemon generation (`reset_accepts_a_restarted_daemon_generation`); receipt 63
  proves pins and repo/session state survive restart and status rows reset.
- **Partial persistence / migration**: migration v106 is transactional and the
  populated reopen test proves legacy archived rows default to user semantics and
  pins round-trip.
- **Malformed/unauthorized input**: daemon directory tests cover invalid paths,
  missing/non-directory targets, and parent escapes returning typed errors; unknown
  project/session IDs are refused by project/session ownership checks.
- **Stale responses / bounded events**: request fences drop stale completions;
  directory listing bounds entries/path/name lengths; panel snapshot capped at
  `MAX_REPOS_PANEL_SESSIONS`; activity invalidation events coalesce refreshes.

## 7. Migration and compatibility review

- Additive migration v106 in `crates/codegg-core/src/session/schema.rs`;
  `STORAGE_LAYOUT_VERSION` = 106 and `architecture/storage-catalog.md` updated.
- Legacy archived sessions default to `user` archive cause, so project
  re-registration never unarchives them accidentally; legacy rows have no pins.
- `ProjectArchive`/`ProjectRegister` existing shapes remain; panel removal uses the
  new cause-aware path and re-registering an archived project reactivates it while
  unarchiving only `project_removal` sessions.
- Existing fork callers intentionally adopt `<parent> <n>` incrementing naming;
  affected tests updated.
- Protocol additions are additive variants/DTOs; existing fields keep serde defaults.
  `ReposConfig` block is optional with safe defaults; unknown worktree/branch values
  fall back. Rollback limitation: reverting the migration would drop the new
  `archive_cause`/`session_pin` data; no downgrade path is provided by design.
- Out-of-scope legacy path status: `/repos` command is new; no existing command was
  renamed.

## 8. Security review

- Authorization: new mutating requests have policy descriptors; ownership checks
  bind project/session operations to the requesting workspace/project scope.
- Audit: repos mutations (pin, remove, register/restore, directory create,
  new-session start) emit custom post-effect audit entries (`emit_repos_audit`,
  `session_create_event`) so the generic wrapper does not double-log; panel reads
  are unlogged read-only.
- Directory browse/mkdir is local-owner daemon scope only, validates requested
  paths and single-component names, rejects parent escapes/non-directories with
  typed errors, and never executes shell or deletes repository files.
- No secrets in panel projections, DTOs or audit; provider fixture for the receipt
  used a dummy token; no real credential was printed or stored in the receipt.
- Refusal/toast dispositions and writer manifests were updated via sanctioned
  commands; quick guards (including refusal disposition and project vocabulary)
  pass.

## 9. Documentation and operations

Updated with dated `## Source verification` (2026-12-19):

- `architecture/tui.md` — 60 Dialog variants / DialogType count, new
  `### Repositories panel (RP001, ADR-0103)` contract (projection, state, keys,
  picker, new-session box, docking guard, confirm/session-switch rules, bounds).
- `docs/tui.md` — `/repos` command row, Repositories panel user guide with key
  tables, pin slots/quick switch, add/remove/restore, status bubbles.
- `architecture/protocol.md` — `CoreRequest` 313 / `CoreResponse` 209 counts,
  Repositories Panel request/response groups and DTO names, recount note.
- `architecture/project_catalog.md` — `remove_project_for_panel` /
  `restore_project_for_panel` and archive cause semantics.
- `architecture/storage-catalog.md` — `session.archive_cause`, `session_pin`,
  `idx_session_pin_order`, layout version 106.
- `architecture/config.md` and `docs/configuration.md` — `ReposConfig` defaults,
  resolution order and example.
- `architecture/command.md` — `/repos` command row and catalog version 26.
- Skills: `.opencode/skills/tui/SKILL.md` (module map and `/repos` invariants),
  `.opencode/skills/session-storage/SKILL.md` (pins/archive-cause rule),
  `.opencode/skills/config/SKILL.md` (repos block accessors); single verification
  lines appended inline.
- Planning: plan `plans/implementation/repos-panel/001-local-repos-panel.md` status
  implemented; `plans/subsystems/repos-panel-roadmap.md` `12 RP001 closed; registry
  rows and closed table updated. Receipt `receipt.md` records reproduction steps
  and environment.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Default macOS data root could not be exercised inside the isolated runtime sandbox; receipt uses `CODEGG_DATA_HOME` with an isolated home | Live receipt does not prove the default data-root path on macOS | Existing daemon sandbox policy was not weakened; default-path behavior remains covered by existing daemon tests; revisit if a later milestone exercises default data root. |
| low | Archived pinned session retains a hidden `session_pin` row (raw 26 rows vs 25 visible pins in final DB) | Storage retains stale order row until unarchive or delete | By design: restore returns the pin to its relative position; labels compact over visible pins. |
| low | `default_repository` config selector and alphabetical fallback resolution are unit-tested only; live receipt exercises last-worked fallback (capture 66) | Live proof covers current/last-worked only | Unit test `default_project_resolution_prefers_current_then_last_worked_then_config` covers the full order. |
| low | Long worktree/branch detail and error-turn footer text can truncate at narrow widths | Cosmetic readability at small widths | Existing truncation conventions; no behavioral loss; noted in receipt `5. |
| low | No repos-specific static no-local-FS guard; coverage rests on existing `check_tui_files_no_local_fs.py` and code/tests | A future repos change could bypass the daemon invariant if the existing guard is weakened | Existing guard already scans TUI files; keep it wired in quick and add focused assertions as needed. |
| low | No protocol unit test name matches `repos` (`cargo test -p codegg-protocol -- repos` ran 0 tests) | Direct DTO round-trip unit evidence is indirect | Covered by `tests/core_daemon/repos_panel.inc` integration serialization/request handling; a named protocol DTO test can be added with the next protocol change. |
| low | Confirm wrapping changed shared `ConfirmDialog` height behavior | Long messages now wrap and grow across dialogs | Covered by `a_long_repository_removal_message_wraps_inside_the_confirm_dialog` and existing confirm tests. |
| low | Remote target selection shows a placeholder shell (`AddTarget` remote option) | Goal 3 behavior not yet reachable | Tracked as RP003/R003/R005; out of scope for RP001. |

## 11. Roadmap disposition

Milestone closed and next dependency may proceed. RP002
(`plans/implementation/repos-panel/002-panel-integration-and-focus-keymaps.md`) is
unblocked and ready for handoff; RP003 remains blocked on remote R003 and R005
closure. No roadmap revision is required.

## 12. Registry updates

- `plans/registry.md` active row `RP001` set to closed 2026-12-19 with commits,
  plan and closure record; `RP002` dependency discharged; `RP003` remains blocked on
  remote R003/R005 closure.
- `plans/registry.md` recent-closed table row added for Repos panel RP001.
- `plans/registry.md` dated planning entry appended recording implementation commits,
  verification, banking, receipt and no-push constraint.
- `plans/subsystems/repos-panel-roadmap.md` `12 updated (RP001 closed, RP002 ready,
  RP003 blocked) and `plans/implementation/repos-panel/001-local-repos-panel.md`
  status implemented.

## Source verification

Checked 2026-12-19 against commits `73edb1fed`, `47338de24` and `eee7b3c10` for
`src/core/daemon_repos.rs`, `src/core/repos_activity.rs`,
`crates/codegg-core/src/session/store.rs`,
`crates/codegg-core/src/project_catalog.rs`,
`crates/codegg-core/src/session/schema.rs`, `crates/codegg-protocol/src/core.rs`,
`crates/codegg-protocol/src/dto.rs`, `crates/codegg-config/src/schema.rs`,
`crates/codegg-tui/src/components/dialogs/repos.rs`,
`crates/codegg-tui/src/commands/repos.rs`,
`crates/codegg-tui/src/app/state/repos.rs`,
`crates/codegg-tui/src/components/dialogs/confirm.rs`,
`crates/codegg-tui/src/dialog_map.rs`, `crates/codegg-tui/src/panels/mod.rs`,
`architecture/tui.md`, `docs/tui.md`, `architecture/protocol.md`,
`architecture/project_catalog.md`, `architecture/storage-catalog.md`,
`docs/configuration.md`, `architecture/config.md` and the skills named above; and
re-ran the focused tests, guards and live receipt listed in `4.

## Record correction — 2026-12-22

Workorder 9 Goal 1 review correction: `allocate_fork_title` and its caller
`SessionStore::fork_as` reserve archived fork titles. `fork_as` reads
`title FROM session WHERE project_id = ? AND time_deleted IS NULL` and
`allocate_fork_title` skips every supplied title, so a title held by an archived
session stays reserved and a soft-deleted session's title is freed (ADR-0103 D5).
The earlier statement "archived titles may be reused" in §2's additional
requirements table is wrong; the existing tests
`fork_titles_increment_and_skip_archived_but_not_deleted_titles` and
`concurrent_forks_of_one_parent_allocate_distinct_titles` assert the reserved
behavior. No production code or test changed; the historical row is kept as
written.
