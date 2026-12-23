# Repos Panel Milestone 003 — Closure Status

Status: **closed** (2026-12-20)

Source implementation plan:

- `plans/implementation/repos-panel/003-remote-hosts-and-repos-integration.md`

Source subsystem roadmap:

- `plans/subsystems/repos-panel-roadmap.md` (RP003)

Repository baseline reviewed: `ad595b9ff` on `feat/auto-20261217-8ab62ae2`

Implementation commits:

- `27c3dbd84` — feat(remote): add /ssh host manager box with status and add/delete/connect (WP-A)
- `48cfa2eb9` — feat(repos): add remote host groups, remote add flow and remote-root sessions (WP-B)
- `98d2e3ea3` — fix(providers): record health row when probing config-materialized connections
- `8d1d29b52` — fix(node): provide PATH to the auto-started node for sandbox target resolution
- `ad595b9ff` — fix(selection): return and adopt the preference revision on session selection updates

Live receipts:

- `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-wp-a/` (WP-A local tui-test)
- `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-wp-b/` (WP-B local tui-test)
- `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-live/` (WP-C/WP-D manual live receipt at `ad595b9ff`)

## 1. Executive finding

RP003 is complete. The `/ssh` composer command opens the `SSH Hosts` manager box
(list, live status glyphs, filter/navigation, detail with fingerprint and CLI trust
hint, masked add form, force connect, immediate delete); `/repos` renders active
remote host groups with nested repositories and sessions, a host-scoped remote
directory picker with add-host handoff and registration confirmation, and a
remote-root new-session path carrying the typed R006 worktree/branch limitation.
Deleting a host stops its connection and tombstones only the connection without
archiving repositories, workspaces or sessions; adding the same endpoint revives
the host and restores them.

The manual live receipt on `sugarwookie@192.168.182.143` (deadpool) at clean
`ad595b9ff` proves CLI-only host-key trust, `/ssh` add and automatic green
connected status, `/repos` remote repository `alpha` registration, a live
OpenScale remote-root session whose bash tool executed on the remote host (remote
proof file, local disk untouched), immediate delete with the remote node absent
and the local transport gone, and same-endpoint re-add restoring the prior host
id, repository and session with a successful follow-up remote bash call. Two
local tui-test receipts cover the `/ssh` box and the local `/repos` remote paths,
including the red error glyph, filter/add/delete flows, host-scoped directory
error and retry, and add-host handoff. Focused tests, static guards, documented
source verification and `scripts/verify.sh quick` pass; no `scripts/verify.sh
full` was run and nothing was pushed. Three defects discovered during live
validation (config-materialized provider health row, auto-started node PATH and
selection-update preference revision adoption) were fixed and committed before
the final receipt.

## 2. Requirement-to-evidence matrix

Plan §13 acceptance criteria:

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| 1. `/ssh` box lists hosts with colored status icon, filter/navigation, detail, force connect, add form, delete | `crates/codegg-tui/src/components/dialogs/ssh.rs::{SshDialog,SshAddForm,status_glyph,host_detail_lines,trust_command,handle_browse_key,handle_input_key}`, `crates/codegg-tui/src/commands/ssh.rs`, `crates/codegg-tui/src/app/state/ssh.rs::{SshState,SshMutationSlot}`, `crates/codegg-tui/src/theme.rs::traffic_light`; tests `browse_navigation_filter_detail_and_actions`, `browse_paging_moves_by_a_window_and_clamps`, `add_form_navigates_cycles_validates_and_builds_request`, `add_form_success_returns_to_browse_and_error_keeps_fields`, `add_form_rejects_bad_port_and_cancel_clears_secret`, `password_is_masked_rendered_and_never_echoed_in_list`, `list_render_keeps_rows_on_error_and_shows_status_icons`, `filter_insert_typing_shows_search_and_esc_closes_after_normal`, `status_glyphs_use_traffic_light_policy_colors`, `rendered_host_glyphs_keep_traffic_light_colors_under_cyber_red_theme`, `refresh_fences_host_list_and_keeps_rows_on_error`, `add_uses_daemon_request_upserts_host_and_fences_duplicates`, `delete_and_connect_use_daemon_requests_and_keep_host_on_error`, `core_events_fold_status_fingerprints_and_removal`; command catalog test `the_catalog_version_includes_retry_repos_and_ssh`; WP-A receipt 01–16; live receipt 02, 08–09, 20–21, 23–24 | pass | Status glyphs use the fixed traffic-light palette independent of theme: red `#ff5050` error proven by WP-A cell dump (capture 05), green `#50c878` connected proven by live cell dumps (09, 24); gray disconnected covered by the traffic-light policy tests. |
| 2. Hosts persist; daemon auto-connects with bounded retry/backoff; strict host-key refusal shows unauthenticated fingerprint + CLI trust guidance and never auto-trusts; optional password fallback passwordless-preferred per ADR-0104 | R003 contracts (`plans/closure/remote-workspace/R003-status.md`), `retry_delay_doubles_from_one_second_to_a_sixty_second_cap`, `scripts/check_remote_trust_policy.py`; WP-A additive `unauthenticated_fingerprints` on `RemoteHostSummaryDto`/`RemoteHostStatusChanged` and `RemoteHostSupervisor::error_fingerprints`; test `unknown_host_key_detail_shows_fingerprint_and_cli_hint_only`; live receipt 01 (CLI `codegg remote trust` prompt, known_hosts absent before, mode 600, one ssh-ed25519 line), 09 (auto-connected green after add), 24 (auto-reconnected green after re-add) | pass | `/ssh` detail shows each unauthenticated SHA256 fingerprint plus the `codegg remote trust` command; there is no in-box trust action. Live host used key auth (`has_password=0`); password fallback is covered by R003 tests and WP-A masked-form tests, not live-exercised. |
| 3. Repos panel shows remote host groups > repos > sessions; `Shift+A` remote flow lists hosts/add-new; remote directory picker starts at remote `~/` with explore, `d` mkdir, `a`/Enter select + confirmation; registers remote repo under host id | `crates/codegg-tui/src/components/dialogs/repos.rs::{ReposDialog,ReposMode::RemoteHosts,render_remote_hosts,repo_column_lines,worktree_column_lines,branch_column_lines}`, `crates/codegg-tui/src/commands/repos.rs::{register_remote_repository,request_directory,create_directory,open_remote_directory_picker,open_add_remote_host}`, `crates/codegg-tui/src/app/state/repos.rs::{ReposState::begin_directory_request,ReposState::directory_host_id,ReposState::pending_remote_add}`, `src/core/daemon_repos.rs::repos_panel_snapshot`, `src/core/remote_hosts.rs::{panel_groups,handle_workspace_register_remote}`; tests `remote_host_picker_lists_status_and_browses_host_folders`, `empty_remote_host_picker_points_at_add_host`, `remote_directory_picker_carries_host_and_returns_to_host_list`, `remote_directory_and_registration_requests_carry_host_id`, `remote_directory_rejects_listing_for_another_host`, `directory_target_switches_clear_previous_listing_and_rejects_wrong_host`, `repos_add_host_handoff_opens_ssh_add_and_cancels_with_the_dialog`, `add_from_repos_picker_handoff_opens_remote_directory_picker`, `remote_host_events_refresh_an_open_repos_panel`; WP-B receipt 02–13; live receipt 10–15 | pass | Live flow: `/repos` `▾ deadpool ● (1)`, `Shift+A` remote host picker, remote home, `rp003-live` → `alpha`, confirmation `Add alpha on deadpool as a remote repository? Sessions start at the remote root.`, info `Added repository alpha`, DB workspace/project/binding and audit `workspace.register_remote/registered` seq 7. Remote mkdir is covered by component and daemon directory-create tests; not needed in the live flow. |
| 4. Remote repos support panel session actions and remote-root launch; live agent session using existing OpenScale test credential executes tools on remote host (remote file/path evidence), local disk untouched; R006 worktree/branch limitation clear | `remote_new_session_defaults_to_remote_root_and_shows_r006_limitation`, `remote_repository_options_and_launch_use_remote_root_without_local_paths`, `remote_repository_header_removes_and_opens_new_session`; fix commits `98d2e3ea3`, `8d1d29b52`, `ad595b9ff`; live receipt 16–19, 26–27; `db/12-final-provider-health.txt`, `db/13-final-provider-usage.txt`, `db/15-final-invariants.txt`, `remote/proof-after-tool.txt`, `local/local-untouched.txt` | pass | New-session box showed `alpha · deadpool`, `Remote root`, `Managed worktrees unavailable (R006)`, `Current branch: unavailable (R006)` and the R006 footer; session inherited `openscale-live` rev 2 / `deepseek/deepseek-v4.1-flash`; live bash exit 0 printed `/home/sugarwookie/rp003-live/alpha`, `deadpool`, `rp003-live-remote-execution-proof`; remote file 33 bytes mode 664 owner sugarwookie, sha256 `bf463d31dbddf01e03b02b28825a6f6d390c6b7aa380af3d762ddeab09a6a0ee`, mtime unchanged after restore; local find 0 and home-tree diff only TUI scratch/context cache; provider health row `openscale-live|2|healthy|catalog_revision dff162ca...`, 4 usage rows. |
| 5. Deleting host stops connection and removes it from UI without archiving/deleting repos or sessions; re-adding same endpoint revives and restores them with no extra cleanup | R003 tombstone/revival contracts (`RemoteHostStore`), `same_remote_root_on_two_hosts_registers_two_workspaces_and_survives_host_delete`, `remote_host_events_refresh_an_open_repos_panel`, WP-A delete tests; WP-A receipt 15–16 (audit `host.delete/deleted`, `host.auth_record_removed: true` for stored password, active 0/tombstoned 2, local fixture project untouched); live receipt 20–27 and `db/15-final-invariants.txt` | pass | Live delete: row gone (`No SSH hosts. Press a to add one.`), audit seq 10 `host.delete/deleted` for the same host id, remote node absent, local transport processes gone after `waited_ms=55000`, remote workspace/project/session/binding unarchived (archived counts 0), `/repos` showed only local home. Re-add same endpoint: same host id revived, active and auto-connected green, audit seq 11 `host.add/added` (2 total), one active host/workspace/session/binding, `/repos` restored `▾ deadpool ● (1)` → `▾ alpha (1)` → prior session; reopened transcript and follow-up remote bash succeeded. |
| 6. tui-test proves local UI paths; manual live receipt proves deadpool host connect, remote repo add, live agent session and delete/re-add; focused tests, guards, docs, closure and `scripts/verify.sh quick` pass; no `scripts/verify.sh full`; no push | WP-A receipt at `27c3dbd84` (16 text + 16 PNG captures, driver exit 0, secret scan 26 files); WP-B receipt at `48cfa2eb9` (15 text + 15 PNG, driver exit 0, secret scan 28 files); live receipt at `ad595b9ff` (27 text + 27 PNG, 4 cell dumps, 18 DB dumps, driver exit 0, `RECEIPT COMPLETE`, secret scan 157 files); focused tests and `scripts/verify.sh quick` (§4); docs/skills dated 2026-12-20 | pass | Manual/non-CI receipts under workorder-5; no provider turn in WP-A/WP-B; live provider call was OpenScale. `scripts/verify.sh full` not run; no push. |

Additional plan requirements:

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Password is masked, write-only, never echoed and cleared on submit/cancel/close | `password_is_masked_rendered_and_never_echoed_in_list`, `add_form_rejects_bad_port_and_cancel_clears_secret`, `closing_the_ssh_dialog_clears_live_secret`, `add_form_navigates_cycles_validates_and_builds_request`; WP-A receipt 02, 04–05; secret scans WP-A/WP-B/live | pass | Form renders a fixed-width mask; password field never appears in list, transcript, toast, audit, event or logs; close/submit/cancel clears the live buffer. |
| Unknown host key has no in-box trust path; fingerprint + CLI hint only | `unknown_host_key_detail_shows_fingerprint_and_cli_hint_only`, `core_events_fold_status_fingerprints_and_removal`, `src/core/remote_hosts.rs::RemoteHostSupervisor::error_fingerprints`, `scripts/check_remote_trust_policy.py`; live receipt 01 | pass | Trust is CLI-only (`codegg remote trust` with TTY + explicit `yes`); status fingerprints clear on status change. |
| Host add/delete/connect/status events refresh an open panel and hide tombstoned host groups | `remote_host_events_refresh_an_open_repos_panel`, `core_events_fold_status_fingerprints_and_removal`, `apply_status_changed`/`apply_removed` in `crates/codegg-tui/src/commands/ssh.rs`; live receipt 21–22, 24–25 | pass | Events update live status and remove deleted host groups without user refresh. |
| Directory browse requests are host-scoped, fenced across host switches and stale responses | `remote_directory_and_registration_requests_carry_host_id`, `remote_directory_rejects_listing_for_another_host`, `directory_target_switches_clear_previous_listing_and_rejects_wrong_host`, `remote_directory_picker_carries_host_and_returns_to_host_list`; WP-B receipt 08–09 | pass | Typed `remote_host_disconnected` error stays visible with `^r` retry hint; prior listing cleared on host switch; local picker unchanged (WP-B 12). |
| Add-from-`/repos` handoff opens `/ssh` add form, is one-shot, survives add failure and clears on cancel | `repos_add_host_handoff_opens_ssh_add_and_cancels_with_the_dialog`, `add_from_repos_picker_handoff_opens_remote_directory_picker`, `add_error_keeps_the_repos_handoff_pending_for_retry`, `pending_remote_add_handoff_is_one_shot_and_resets`; WP-B receipt 03–11 | pass | Cancelling `/ssh` returns to the host picker with the handoff cleared; an added host continues to its remote directory picker. |
| Remote-root new-session options default to remote root for remote repositories; local repo flow unchanged | `remote_new_session_defaults_to_remote_root_and_shows_r006_limitation`, `remote_repository_options_and_launch_use_remote_root_without_local_paths`; WP-B receipt 14; live receipt 16–17 | pass | Local fixture new-session box unchanged in WP-B 14; remote offers `Remote root` only with R006 notes; session launches at the registered remote root. |
| Remote session follows R005 node execution authority; no local fallback | R005 closure `plans/closure/remote-workspace/R005-status.md`; live receipt 19, 27 remote proof/local absence; `local/local-untouched.txt` | pass | Model/provider, permissions and audit stay coordinator-side; forwarded bash executes on the node at the remote root; local disk untouched. |

## 3. Production implementation evidence

- **WP-A `27c3dbd84`** — `crates/codegg-tui/src/components/dialogs/ssh.rs` (new `SshDialog`,
  `SshAddForm`, status glyph/detail/trust hint, filter/navigation/paging, masked
  password input, add/delete/connect actions), `crates/codegg-tui/src/commands/ssh.rs`
  (daemon request/response handling, `SshMutationSlot` fencing, event folding,
  handoff continuation and close cleanup), `crates/codegg-tui/src/app/state/ssh.rs`
  (`SshState`, cached hosts, mutation slots), `crates/codegg-tui/src/theme.rs`
  (`traffic_light` shared fixed status palette), command catalog/TUI `/ssh` entry,
  dialog map, render/modal/input routes, component Tab ownership
  (`Component::handles_tab`, focus manager, snippet/ssh dialogs),
  `crates/codegg-protocol/src/core.rs` + `dto.rs` additive
  `unauthenticated_fingerprints`, `src/core/remote_hosts.rs` supervisor
  fingerprint capture/clearing and `error_fingerprints()`, `src/remote/mod.rs`
  typed failure fingerprints, safe event publication; architecture/tui/command docs
  and TUI skill updated.
- **WP-B `48cfa2eb9`** — `crates/codegg-tui/src/components/dialogs/repos.rs`
  (remote host groups with status/count/error, remote host picker, host-scoped
  remote directory picker, remote repository rows, remote-root new-session
  options/R006 limits), `crates/codegg-tui/src/commands/repos.rs` (remote add
  target, host-scoped directory request/create/select, remote registration
  confirmation, host events refresh), `crates/codegg-tui/src/app/state/repos.rs`
  (`directory_host_id`, request fencing, one-shot `pending_remote_add`),
  `crates/codegg-tui/src/commands/ssh.rs::apply_add_finished` handoff,
  `src/core/daemon_repos.rs` remote panel snapshot grouping,
  `src/core/daemon_turns.rs` remote-root options/launch without local paths,
  `src/core/remote_hosts.rs` panel groups and remote registration; docs/tui and
  TUI skill updated.
- **Live-validation fixes** — `98d2e3ea3` (`src/core/eggpool.rs`): upsert
  `provider_connection_health` on refresh/rotation so a config-materialized
  connection (no prior health row) records its probe observation and catalog
  revision; regression test
  `refresh_records_health_for_a_config_materialized_connection`. `8d1d29b52`
  (`src/node/unix.rs`): `node_process_environment` / `node_autostart_command`
  provide a non-empty `PATH` (inherited or `DEFAULT_NODE_PATH`) alongside `HOME` to
  the auto-started node proxy so sandbox target resolution works; test
  `autostarted_node_receives_only_home_and_a_nonempty_path`; architecture /
  security-hardening skill updated. `ad595b9ff`: additive
  `preference: Option<RuntimePreferenceDto>` (`#[serde(default)]`) on
  `CoreResponse::SessionSelectionUpdated`, daemon returning the persisted
  preference row, and TUI adopting the bumped revision on selection updates
  (`start_selection_update`, dispatch, tests
  `a_successful_selection_update_reloads_the_connection_catalog`,
  `a_selection_update_revision_reaches_the_next_yolo_request`,
  `selection_update_response_carries_the_preference_revision_it_bumped`);
  architecture/protocol, architecture/tui and TUI skill updated.
- **WP-E (this closure)** — `docs/cli.md` and `docs/remote-workspace.md` updated
  from "arrives with RP003" to the delivered `/ssh`/`/repos` surfaces with manual
  node install/trust references and dated source verification; closure record,
  implementation plan, repos-panel and remote-workspace roadmaps, registry rows
  and dated source verification updated. No production code changed in WP-E.
- Manifests banked only via sanctioned writers in earlier commits:
  `docs/comment-budget.toml` (145687 lines), `docs/skill-budget.toml` (359033
  bytes), `docs/test-portfolio.toml` (ceiling 20017), toast disposition and
  refusal disposition manifests via their `--write` modes. No manual manifest
  edits; no schema migration or new table in RP003.

## 4. Verification executed

### Commands run

```bash
cargo fmt --all -- --check
cargo test -p codegg-tui --lib ssh
cargo test -p codegg-tui --lib repos
cargo test -p codegg-tui --lib component::focus
cargo test -p codegg-tui --lib theme
cargo test -p codegg-core --lib command_catalog
cargo test -p codegg --lib remote_hosts
cargo test -p codegg --lib remote::
cargo test -p codegg --lib remote_repository_options_and_launch_use_remote_root_without_local_paths
cargo test --lib node::
cargo test -p codegg-tui --lib async_cmd_tests::a_selection_update_revision_reaches_the_next_yolo_request
cargo test -p codegg-tui --lib selection_update_response_carries_the_preference_revision_it_bumped
scripts/verify.sh quick
git diff --check
# manual receipts:
# /Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-wp-a/driver/run-rp003-wp-a.sh
# /Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-wp-b/driver/run-rp003-wp-b.sh
# /Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-live/driver/run-rp003-live.sh
```

### Results

- WP-A receipt (`27c3dbd84`): `cargo fmt --all -- --check` exit 0; `codegg-tui --lib ssh`
  21 passed; `repos` 52 passed; `component::focus` 11 passed; `theme` 54 passed;
  `codegg-core --lib command_catalog` 15 passed; `codegg --lib core::remote_hosts`
  23 passed; `remote::` 61 passed; guards passed (skill/comment/test-portfolio/
  doc-budget/legibility, command catalog ownership, frontend action set, command
  argument contract, TUI dialog input reachability, TUI files no-local-fs, remote
  tool classification, remote trust policy); `scripts/verify.sh quick` exit 0
  (151 guards, 0 failed, 87.1s); WP-A tui-test driver exit 0, 16 captures, secret
  scan clean across 26 files.
- WP-B receipt (`48cfa2eb9`): `codegg --lib remote_hosts` 23 passed;
  `remote_repository_options_and_launch_use_remote_root_without_local_paths` 1 passed;
  `codegg-tui --lib repos` 66 passed; `ssh` 24 passed; `component::focus` 11 passed;
  `cargo fmt --all -- --check` exit 0; `scripts/verify.sh quick` exit 0 (151 guards,
  0 failed, 91.9s; workspace `cargo check` passed); WP-B tui-test driver exit 0,
  15 captures, secret scan clean across 28 files.
- WP-C/WP-D live receipt (`ad595b9ff`): focused tests recorded in receipt §6 —
  `cargo test --lib node::` 26 passed;
  `async_cmd_tests::a_selection_update_revision_reaches_the_next_yolo_request` and
  `selection_update_response_carries_the_preference_revision_it_bumped` passed;
  live driver exit 0 on clean tree `ad595b9ff`, `RECEIPT COMPLETE`; 27 text and 27
  PNG captures, 4 cell dumps, 18 DB dumps; secret scan
  `ok: OpenScale test key absent across 157 scanned files`; final invariants active
  hosts 1, tombstoned 0, remote workspaces 1, remote sessions 1, archived counts 0,
  host add audits 2, host delete audit 1, prompt submit audits 2, remote bash
  completed 2, usage rows 4, local proof files 0.
- WP-E final verification: `scripts/verify.sh quick` exit 0 — 151 guards passed, 0 failed in 96.1s; workspace `cargo check --workspace --locked` passed.
- `git diff --check` — clean (checked before commit).
- Not run: `scripts/verify.sh full` (prohibited by workorder rule). No push; no
  hosted CI claimed. Pre-existing unrelated `codegg-tui` `frontend_parity` test
  compile failure was not fixed and is not compiled by `quick`.

## 5. Invariant review

- **TUI has no SSH spawn, filesystem access or credential storage**: all host,
  directory and session actions go through daemon `CoreRequest`s
  (`RemoteHostList/Add/Delete/Connect`, `WorkspaceRegisterRemote`,
  `ReposDirectoryList/Create`, session creation) and render only daemon replies.
  Guards `scripts/check_tui_files_no_local_fs.py`,
  `scripts/check_execution_ownership.py`, `scripts/check_remote_trust_policy.py`,
  `scripts/check_tui_dialog_input_reachability.py` and the quick guard tier pass;
  WP-A/WP-B receipts and live audit rows confirm daemon-side effects.
- **Password write-only/masked, never displayed or stored in cleartext**: fixed
  mask rendering, cleared buffer on submit/cancel/close, `SecretInput` write-only
  payload; audit records only `has_password`/`host.auth_record_removed`. Verified
  by tests, WP-A secret scan (dummy probe literal absent) and live secret scan
  (157 files).
- **Strict host-key trust is CLI-only**: `codegg remote trust` requires a TTY and
  explicit `yes`; `/ssh` never accepts or offers trust, showing only
  unauthenticated SHA256 fingerprints and the CLI command for `unknown_host_key`.
  Verified by `unknown_host_key_detail_shows_fingerprint_and_cli_hint_only`,
  `check_remote_trust_policy.py`, live capture 01 and absent-known_hosts-before
  evidence.
- **Delete stops the connection and removes only the connection**: live delete
  removed the row immediately, stopped the remote node and local transport (within
  the ControlPersist window), tombstoned the host and left remote workspace,
  project, session and bindings unarchived (archived counts 0); re-add revived the
  same id, auto-connected and restored repository, session and prior transcript
  plus a working follow-up bash call.
- **Remote tools execute on the node with no local fallback**: live bash executed
  remotely at `/home/sugarwookie/rp003-live/alpha`, wrote the remote proof file
  and printed remote hostname while local find returned 0 and the isolated home
  tree gained only TUI scratch/context cache files; R005 remote execution binding
  and proxy tools remain the path.
- **R006 limitation is typed and clear**: new-session box shows
  `Managed worktrees unavailable (R006)`, `Current branch: unavailable (R006)` and
  the R006 footer; remote worktree/branch creation stays refused via
  `remote_worktree_r006_dependency`; remote-root sessions work.
- **No `scripts/verify.sh full`, no push, no secrets**: recorded in every receipt
  and this closure; commits are local only; OpenScale test key was piped on stdin
  to `codegg auth set-key` and never appeared in argv, environment, script,
  receipt, logs or captures.

## 6. Failure and recovery review

- **Unknown host key**: typed red error with unauthenticated fingerprint and
  `codegg remote trust ...` hint, no trust button; auto-connect/backoff continues
  until CLI trust; live capture 01 proves the CLI prompt and known_hosts write;
  `unknown_host_key_detail_shows_fingerprint_and_cli_hint_only` pins the UI.
- **Wrong/missing auth or unreachable host**: WP-A receipt 05–09 shows error state
  `tcp` and `auth_not_configured`, force-connect audit `host.connect/requested`
  and retry hint; add form error keeps fields except password cleared
  (`add_form_success_returns_to_browse_and_error_keeps_fields`); add errors keep
  existing hosts (`add_error_lands_on_slot_and_keeps_existing_hosts`).
- **Host delete**: immediate tombstone; on stop/delete failure the host remains
  visible (`delete_and_connect_use_daemon_requests_and_keep_host_on_error`). Live
  delete stopped the remote node immediately; the local SSH ControlPersist master
  exited at 55 s (within the 60 s window); remote data stayed unarchived.
- **Host re-add and restoration**: one active row with the same id, auto-connect
  green, one workspace/project/session/binding and restored panel rows plus
  transcript and follow-up tool call (live 23–27); `pending_remote_add` handoff is
  one-shot and resets; same-root/same-endpoint behavior pinned by
  `same_remote_root_on_two_hosts_registers_two_workspaces_and_survives_host_delete`.
- **Remote session disconnect**: host-scoped directory request returns typed
  `remote_host_disconnected` while the picker stays usable with `^r` retry
  (WP-B 08); R005 reconnect/resume and typed failures remain; no local fallback.
- **Directory browse stale/race**: host target switches clear the previous listing
  and reject wrong-host replies; `remote_directory_rejects_listing_for_another_host`,
  `directory_target_switches_clear_previous_listing_and_rejects_wrong_host`,
  `ListMutationSlot`/`SshMutationSlot` fence out-of-order replies.
- **Duplicate add submit**: `add_uses_daemon_request_upserts_host_and_fences_duplicates`
  fences duplicate requests; daemon add revives existing normalized endpoint;
  closing the dialog clears the secret.
- **Daemon/TUI restart**: hosts persist in `remote_host` and supervisor
  auto-connect/backoff is R003-owned; WP-A capture 14 shows reopened `/ssh` with
  durable rows and fresh filter; live re-add demonstrates restoration; no
  temporary dialog/filter state is persisted.
- **Live-discovered correctness gaps**: provider health row for config-materialized
  connections (`98d2e3ea3`), auto-started node PATH for sandbox target resolution
  (`8d1d29b52`) and preference revision adoption after selection update
  (`ad595b9ff`) were each fixed with regression tests and exercised by the final
  clean-tree live receipt; no remaining known defect from those paths.

## 7. Migration and compatibility review

- No schema migration in RP003; storage stays at the R003 `remote_host` schema v107
  and the RP001 v106 pin/archive additions. RP003 adds no table and no direct TUI
  storage write.
- Protocol additions are additive and backward-compatible:
  `unauthenticated_fingerprints` on `RemoteHostSummaryDto` and the
  `RemoteHostStatusChanged` event carries `#[serde(default, skip_serializing_if =
  "Vec::is_empty")]`; `CoreResponse::SessionSelectionUpdated.preference` carries
  `#[serde(default)]` and an omission from an older daemon decodes as `None`. No
  existing request/response field changed meaning.
- Command catalog adds `/ssh` additively; command catalog ownership/argument
  guards pass. Local `/repos` paths (local picker, local new-session, local fixture
  project) are unchanged and verified in WP-B captures 12 and 14; host deletion
  never touches local projects or other hosts.
- Config compatibility: host node path remains the host record `node_binary`
  (validation per R003) rather than a global config key; existing config schema
  untouched. Rollback limitation: none beyond reverting the feature/fix commits;
  additive fields are ignored by older peers and no data migration is required.

## 8. Security review

- **Authorization and audit**: host add/delete/connect, remote registration,
  directory create and remote session requests use the existing local-owner
  `Capability::NodeTarget` authorization and post-effect audit. Live audit trail
  (12 rows) records `host.add/added` (seq 6), `workspace.register_remote/registered`
  (7), `session_create` (8), `prompt_submit` (9), `host.delete/deleted` (10),
  `host.add/added` same id (11), `prompt_submit` (12); remove/password deletion
  metadata records `host.auth_record_removed`.
- **Secrets**: add form password is write-only, masked fixed-width, cleared on
  submit/cancel/close and never rendered in list/transcript/toast/audit/event/log;
  host rows store only `has_password`; encrypted credential removal on delete is
  audited. OpenScale test key was read in-process from the workorder-2 source and
  piped on stdin to `codegg auth set-key`; it never appeared in argv, environment,
  scripts, receipts, logs or captures. `logs/secret-scan.txt` reports the test key
  absent across 157 files (whole package and isolated runtime); `auth-status.txt`
  shows only the account label `openscale-live [api_key]`.
- **Host-key policy**: strict checking remains; only the CLI trust verb writes
  known_hosts after TTY confirmation; `/ssh` shows unauthenticated fingerprints and
  the trust command without an accept action; changed keys stay refused.
- **Bounds and validation**: host list capped, host fields validated per R003
  (name 128 bytes, address 253, user 64, path 4096, port 1–65535, `node_binary`
  absolute path or literal `codegg`); remote directory listing capped at 500
  entries with 10 s timeout, create accepts one validated component (no
  separators/`.`/`..`/control/over 255 bytes); node output bounded per R005; UI
  filters/paging bounded.
- **Path containment and redaction**: remote paths are opaque text on the
  coordinator; the node canonicalizes and owns remote filesystem effects; typed
  error codes only, no raw SSH stderr; local disk untouched in live receipt.
- **Guards**: `check_remote_trust_policy.py`, `check_remote_tool_classification.py`,
  `check_tui_files_no_local_fs.py`, `check_tui_dialog_input_reachability.py`,
  `check_command_catalog_ownership.py`, `check_frontend_action_set.py`,
  `check_toast_disposition.py`, `check_no_session_named_refusals.py` pass in the
  WP-E quick run.

## 9. Documentation and operations

Updated with dated `## Source verification` (2026-12-20):

- `architecture/tui.md` — SSH hosts box (RP003) and remote `/repos` contract,
  key behavior, status glyphs, trust hint, R006 limitation.
- `architecture/command.md` — `/ssh` command catalog/action entry.
- `architecture/protocol.md` — additive `preference` on
  `SessionSelectionUpdated`.
- `architecture/remote-workspace.md` — auto-started node environment
  (`node_process_environment`, `node_autostart_command`); operator surface
  delivery statement.
- `docs/tui.md` — user `/ssh` and remote `/repos` keys/flows (WP-A/WP-B).
- `docs/cli.md` — `/ssh`/`/repos` delivered operator statement, manual node
  install note, trust/probe/node commands, dated verification.
- `docs/remote-workspace.md` — delivered operator surfaces, durable host
  lifecycle, manual node install, trust CLI, dated verification.
- `.opencode/skills/tui/SKILL.md` — SSH box and remote repos guidance with symbol
  citations and dated verification; `.opencode/skills/security-hardening/SKILL.md`
  — auto-start node environment facts.
- Planning: this closure record;
  `plans/implementation/repos-panel/003-remote-hosts-and-repos-integration.md`
  status implemented with closure/commits; `plans/subsystems/repos-panel-roadmap.md`
  RP003 closed and roadmap closed; `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`
  RP003 delivery/live receipt references and ADR-0104/0105 accepted status;
  `plans/registry.md` rows, recently-closed entry and source verification.
- Operations: `docs/remote-workspace.md#install-the-node-by-hand` (copy built
  `codegg` + `codegg-sandbox-helper` sibling or set host `node_binary`), CLI
  `codegg remote trust`, daemon auto-connect/backoff, delete/re-add restoration;
  live receipt `receipt.md` contains reproduction preconditions and capture table.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | Pre-existing unrelated `codegg-tui` `frontend_parity` test compile failure; `scripts/verify.sh quick` does not compile it. | Not introduced by RP003; workspace test compile without quick exclusions was already failing at baseline (recorded in R005 closure). | Tracked as pre-existing; not fixed in RP003. |
| low | Remote Git, managed worktrees/branches, LSP/projection forwarding, remote PTY (R008) and specialized remote agents remain unavailable. | Live new-session showed the typed R006 limitation (`Current branch: unavailable (R006)`); remote-root sessions work. | Roadmap follow-ups R006/R007/R008; no RP003 action. |
| low | Node install is manual (cross-built Linux binary copied to host; no automated release/install pipeline). | Live receipt proves Ubuntu Linux x86_64 glibc 2.39; other distros/architectures untested. | Documented manual install in `docs/remote-workspace.md`; future release/install line owns automation. |
| low | Live receipt is manual/non-CI on one host with key authentication; optional password fallback was not live-exercised (has_password=0), though R003 password tests and WP-A masked-form tests cover it. | Password fallback live behavior on the provided host is unverified; UI masking/secret handling is verified. | Supply a password-auth host if live password fallback evidence is required. |
| low | After live host delete the local SSH ControlPersist master exited at 55 s (within the 60 s ControlPersist window), while the remote node stopped immediately and UI/DB reflected deletion at once. | A local mux process may linger bounded up to ControlPersist after delete; no invocation or state leak. | Optional future reduction of delete-to-mux-exit latency; receipt records bounded wait. |
| low | macOS-only local verification and no hosted CI; `scripts/verify.sh full` not run per workorder rule; live runtime directory was retained only through receipt and cleanup. | Evidence is local quick/guards + manual receipts; no `full` or CI claim. | Follow standing verification policy; `full` remains prohibited for this workorder. |

## 11. Roadmap disposition

Milestone closed and next dependency may proceed. RP001, RP002 and RP003 are all
closed with closure records, so the repos-panel roadmap completion definition §11
is met and the roadmap status is set to **closed** (2026-12-20). No roadmap
revision is otherwise required; remote-workspace R006/R007 remain eligible for
fresh planning and R008 stays blocked on its ADR. Unblock audit: `plans/registry.md`
`## Blocked work` was scanned and no blocked row names RP003 or the repos panel as
a dependency; nothing was moved to ready or unblocked. The live LAN/OpenScale
receipt carried by R005 is now recorded by this closure.

## 12. Registry updates

- `plans/registry.md` `## Active now` and detailed active-roadmap table rows:
  remote-workspace row updated to RP003 delivered/closed 2026-12-20 with live
  receipt recorded in the RP003 closure; repos-panel row set to closed with RP001,
  RP002 and RP003 closure records and gate statuses.
- `plans/registry.md` dependency-ready/detailed plan row RP003 set to **closed
  2026-12-20** with closure record, implementation commits and receipts; new row
  added under `## Recently closed or conditionally closed work` for RP003.
- `plans/registry.md` dated `## Source verification` entry appended recording
  implementation commits, verification, banked ceilings, live receipt and
  no-push/no-full constraints.
- `plans/subsystems/repos-panel-roadmap.md` status set to closed (2026-12-20),
  §12 RP003 row closed with closure record, and dated source verification
  appended.
- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md` RP003 delivery
  and R005 carried live receipt references updated, ADR-0104/0105 status corrected
  to accepted, and dated source verification appended.
- `plans/implementation/repos-panel/003-remote-hosts-and-repos-integration.md`
  status set to implemented with closure record, implementation commits and live
  receipts.

## Source verification

2026-12-20: checked against commits `27c3dbd84`, `48cfa2eb9`, `98d2e3ea3`,
`8d1d29b52` and `ad595b9ff` and the current tree: `crates/codegg-tui/src/components/dialogs/ssh.rs`,
`crates/codegg-tui/src/components/dialogs/repos.rs`, `crates/codegg-tui/src/commands/ssh.rs`,
`crates/codegg-tui/src/commands/repos.rs`, `crates/codegg-tui/src/app/state/repos.rs`,
`crates/codegg-tui/src/theme.rs`, `crates/codegg-core/src/command_catalog.rs`,
`crates/codegg-protocol/src/{core,dto}.rs`, `src/core/remote_hosts.rs`,
`src/core/daemon_repos.rs`, `src/core/daemon_turns.rs`, `src/core/eggpool.rs`,
`src/node/unix.rs`, `architecture/tui.md`, `architecture/command.md`,
`architecture/protocol.md`, `architecture/remote-workspace.md`, `docs/tui.md`,
`docs/cli.md`, `docs/remote-workspace.md`, `.opencode/skills/tui/SKILL.md`,
`.opencode/skills/security-hardening/SKILL.md`, the implementation plan, both
roadmaps, `plans/registry.md`, and the WP-A, WP-B and live receipt packages at
`/Users/davidbowman/projects/screenshots/workorder5/receipts/`. Re-ran focused
tests, guards and `scripts/verify.sh quick` as recorded in §4; no
`scripts/verify.sh full`; no push.
