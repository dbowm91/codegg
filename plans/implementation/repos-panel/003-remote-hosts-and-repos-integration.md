# Repos Panel Milestone 003 — Remote Hosts Box and Remote Repos Integration

Status: implemented

Closure record: `plans/closure/repos-panel/003-status.md`

Implementation commits: `27c3dbd84` (WP-A), `48cfa2eb9` (WP-B), `98d2e3ea3` (provider health), `8d1d29b52` (node PATH), `ad595b9ff` (selection preference revision)

Live receipts:

- `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-wp-a/`
- `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-wp-b/`
- `/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-live/`

Repository baseline: `d0690908a` on `feat/auto-20261217-8ab62ae2` (2026-12-18)

Source roadmap:

- `plans/subsystems/repos-panel-roadmap.md#rp003--remote-hosts-and-remote-repository-integration`

Long-term requirements:

- `plans/000-long-term-specification.md#18-remote-projects-and-execution-targets`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#27-security-requirements`

Applicable ADRs:

- `plans/adrs/ADR-0103-daemon-owned-repositories-panel-organization.md`
- `plans/adrs/ADR-0104-ssh-password-fallback-and-credential-storage.md`
- `plans/adrs/ADR-0105-durable-ssh-host-lifecycle-and-restoration.md`
- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
- `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`

Primary class: capability

## 1. Objective

Wire the remote-workspace R003/R005 contracts into the composer `/ssh` box and the
`/repos` panel: host list with live status icons, filtering/navigation, forced
connect, add and delete; remote host groups with remote repositories and sessions;
remote directory browsing/add/remove; remote root session launch and live agent
execution; delete/re-add host restoration. Produce the workorder's live acceptance
receipt against the provided SSH host.

## 2. Why this milestone is ready

- RP001/RP002 provide the repos panel, directory picker shell, command/dialog routing
  and panel state.
- R003 (closed 2026-12-19) provides durable hosts/supervisor/password/registration
  and R005 (closed 2026-12-20) provides invoke/cancel/proxy tools/remote sessions/
  directory RPCs; both contracts are landed.
- The remote test host `sugarwookie@192.168.182.143` is reachable from this
  environment with key authentication and has a standard Linux x86_64/glibc-2.39
  userland; local cross-build tools exist for a manual compiled-node install.

## 3. Current implementation evidence

- `crates/codegg-tui` has no `Ssh` dialog/component or `/ssh` command; no remote host
  list or add form; the RP001 directory picker is local-only until extended here.
- `crates/codegg-tui/src/panels/mod.rs`/dialog map have no `Repos` or `Ssh` entries
  at baseline; RP001/RP002 add Repos and command routing.
- `crates/codegg-protocol`/daemon as of baseline have no `RemoteHost*` or remote
  directory browse requests; R003/R005 add them.
- `src/remote` has probe/trust and (after R003) host supervisor/credential; node
  protocol (after R005) has invoke/cancel/directory browsing.
- TUI tests/snapshots follow `crates/codegg-tui/tests/tui_render/` and command route
  tests; live runs use the tui-test skill and isolated daemon/home; receipts go under
  `/Users/davidbowman/projects/screenshots/workorder5/receipts/`.

## 4. Invariants that must not regress

- TUI never spawns SSH, reads remote/local directories, or stores credentials; all
  host/directory/session operations go through daemon requests.
- Password fields are write-only/masked, never displayed in transcript/logs/toast/
  event/audit; host list exposes only presence and typed status.
- Strict host-key policy and CLI-only trust remain; `/ssh` never offers auto-accept,
  trust-on-first-use, or an in-dialog override; `unknown_host_key` displays the
  unauthenticated fingerprint and CLI trust hint.
- Host delete stops the connection and removes only the connection/credential
  (tombstone) without archiving/deleting remote projects, workspaces, sessions or pins;
  re-adding the same endpoint restores them and auto-connects.
- Remote session tools execute on the node; local disk is untouched; no local fallback.
- Remote managed worktree/branch creation stays a typed R006 limitation; root/local
  checkout sessions must work.
- Never run `scripts/verify.sh full`; do not push; live credentials are never printed
  or committed.

## 5. Scope

### In scope

- `/ssh` composer command and dialog: host list with green/red/gray status icons,
  j/k/arrow selection, h/l collapse/expand the selected host's detail (endpoint/auth
  mode/typed error/trust fingerprint), Ctrl+u/d paging, NOR/INS filtering, Enter forced
  connect, `a` add form, `d` delete; status/error detail with typed failure and trust
  hint.
- Add form fields (name, host, port, user, optional password masked, optional
  identity/agent, config source, optional node binary path) and validation/error
  display; submit creates/revives host and triggers daemon auto-connect.
- Host status refresh/events and TUI state fencing; daemon errors/status displayed
  without raw uncapped stderr or secrets.
- Repos panel remote groups: active remote host sections (label/status) with nested
  expandable repositories and sessions, remote repository add/remove/restore and
  session actions; new-session box for remote project using Local root (New worktree
  disabled with R006 note until implemented), starting a session through R005.
- Remote directory picker: target Local/Remote host; remote home start via daemon/node
  browse RPC; explore, `d` mkdir, `a`/Enter select + confirmation; daemon registers
  remote workspace/project bound to host id; errors typed.
- Remote host add reachable from `Shift+A` remote list (add-new entry opens the SSH
  add form or returns to picker on success).
- Live acceptance on the provided host: build/copy node binary + helper, trust via CLI,
  add/connect host, add remote repo, run live OpenScale agent session executing on
  remote host, delete/re-add host restoration, evidence/receipts.
- Tests/docs/manifests/closure.

### Explicitly out of scope

- Remote Git/LSP, remote worktree creation/branch enumeration (R006), remote PTY (R008).
- Automatic node download/install bootstrap (R004); manual copy for the live receipt.
- Multi-user/team host access, password keyboard-interactive/MFA, trust UI.
- Recovery UI for archived sessions/repositories.
- Remote host hard purge/GC and credential rotation UI.

## 6. Required production changes

### Core/domain

- No new domain authority beyond wiring R003/R005 requests; ensure remote project
  add/remove/restore reuses RP001's project-removal archive cause and R003's
  host-canonicalized registration. Remote host deletion remains R003-only with no
  archive/cleanup.
- Remote new-session option resolution: expose remote project's workspace root option,
  managed worktrees if any, and typed unavailable state for new worktree/branch
  operations pending R006; root placement uses R005's remote session creation path.

### Storage and migrations

- No new tables expected beyond R003/R005/RP001; host deletion/revival semantics and
  project/session binding are R003/RP001. If a TUI preference is needed (selected
  dialog section), keep it ephemeral.
- Verify no credential/secret enters TUI state snapshots or persisted prefs.

### Protocol and DTOs

- Consume R003 host requests/events and R005 directory/session requests; add any
  missing additive fields needed by the TUI (e.g., host endpoint display label,
  fingerprint/trust hint on unknown host key, status error code/message, node binary
  configured boolean, directory target). Never add password to responses.
- If a request to test/validate host fields before save is needed, it must remain
  secret-safe and bounded; preferably reuse add validation errors.

### Runtime and concurrency

- TUI host dialog uses `spawn_tui_task`/request identity for list/refresh/add/delete/
  connect; stale responses discarded; status event updates coalesced; no polling SSH
  per render.
- Add form submission disables duplicate submit until response; password buffer
  cleared immediately after submit/close/error; TUI never logs payloads.
- Remote directory picker request generation fences directory listing across rapid
  navigation; errors leave prior path/selection coherent.
- Remote sessions selected in Repos open like local sessions; session activity/status
  uses RP001 projection; disconnect errors surface as typed toast/state without
  pretending local execution.

### Frontend or operator surface

- `SshDialog` component/state (dialog type + command): list rows with colored status
  icon (green connected, red error, gray disconnected), display name/endpoint/status,
  filter via shared list-filter NOR/INS, selection j/k/arrows, Ctrl+u/d page, h/l
  collapse/expand selected host detail (endpoint, auth mode, typed error and
  unauthenticated fingerprint when relevant), Enter force connect (shows
  connecting/status update), `d` immediately requests delete (stops active, tombstone,
  no cleanup/archive), `a` opens add form; Esc closes.
- Add form: labeled editable fields with focus movement, masked password input
  (never echoed in transcript), validation, optional fields default appropriately
  (port 22, config source codegg, default user?), submit/cancel; on unknown-host-key
  result show typed error + fingerprint + `codegg remote trust` hint; do not trust.
- `/ssh` command in `command_catalog.rs` and TUI command spec/action opens
  `DialogType::Ssh`; command route tests.
- Repos panel remote rendering: host group row (host display name, collapse/expand),
  nested repo rows and session rows; owner/filtering semantics identical to local;
  remote project add/remove flow; shift+A remote choice lists active hosts plus add-new;
  directory picker remote target uses R005 browse RPC and confirms host+path before
  registering.
- Remote session new-session box: if chosen repo is remote, worktree list offers
  Local root and existing managed worktrees (if any), shows New worktree as unavailable
  with R006 explanation; branch tab displays current branch when available or a clear
  unavailable note; default to Local for remote so `n` + `a` can start a root session;
  local repo behavior remains RP001's New/Local/existing and branch flow.
- Remote host addition from `/repos` add flow should land back in directory picker for
  that new host after add (if connection pending/failed, show typed status and allow
  retry).

### Security and authorization

- All host actions use daemon authorization/audit; TUI sends password only in the
  add request payload over local channel, clears buffer, and never renders it.
- Display only bounded typed failure message and safe fingerprint; no raw stderr or
  temp/secret paths.
- Confirm before adding a remote repository/creating directory? Directory create uses
  existing picker action; repo add confirms target+path. Host delete is immediate per
  workorder (stops connection/tombstones; no destructive data cleanup) and must not
  delete credentials before stopping the process; R003 handles order.
- Ensure TUI guards for no-local-fs/no-shell pass for new components.

### Documentation and static guards

- Update `architecture/tui.md`, `architecture/remote-workspace.md`,
  `docs/tui.md`, `docs/cli.md` (trust + manual node install), relevant skills
  (`tui`, `security-hardening`, `tool-execution` if remote tool facts change).
- Update command catalog keymaps/hints/snapshots, comment/test/refusal/writer
  manifests via sanctioned scripts/edits; add any guard for remote UI no-direct-fs/
  secret safety if a meaningful pattern exists, with self-test.
- Workorder-5 receipts and closure record `plans/closure/repos-panel/003-status.md`;
  update roadmap/registry/plan statuses.

## 7. Ordered work packages

### Work package A — /ssh command and host dialog

Intent: provide the complete host list/add/delete/connect UI over R003.

Required changes: `SshDialog` component/state, command catalog/TUI command spec and
dialog map, status icons/refresh via events, filter/list/keys, add form with masked
password and typed error/trust hint, forced connect, delete.

Acceptance evidence: component/keymap/filter/render tests, command route/test,
auth/redaction tests, tui-test run for `/ssh` open/list/add/delete/force attempt with
deterministic unreachable host showing red error and reconnect path; no secret visible.

### Work package B — Remote repos groups and add/remove/session flow

Intent: make remote repositories first-class in Repos panel.

Required changes: host group rendering and selection, remote add via host list/add-new
and remote directory picker, remote project registration confirmation, remove/restore
with RP001 archive semantics, new-session box remote Local flow + R006 unavailable
states, session open/switch.

Acceptance evidence: component/state tests and fake-daemon tests for remote tree and
new-session flow; tui-test local receipt where possible; daemon integration with fake
node for remote project/session; manual live receipt for real host.

### Work package C — Live host build, install, trust, and live agent session

Intent: produce workorder-3 acceptance evidence on the provided host.

Required changes/actions: cross-compile Linux `codegg` + `codegg-sandbox-helper` for
the remote host (using available zig/cargo-zigbuild or equivalent local toolchain),
copy/install under user-owned path, verify `codegg node --run`/`--proxy` works and
sandbox attach succeeds (or record honest failure and stop if host cannot satisfy
sandbox prerequisite), run `codegg remote trust` CLI for host, use `/ssh` add/connect,
`/repos` add remote repo, launch a live agent session using the existing OpenScale test
credential (never print it; if unavailable, stop and report), verify tool execution
on remote host and local filesystem untouched.

Acceptance evidence: manual receipt under workorder-5 with commands (redacted),
terminal screenshots/cell dumps, remote file proof, provider call evidence without
secret, node/helper version/checksum; explicitly labelled manual/not CI.

### Work package D — Delete/re-add restoration proof and live tui-test

Intent: prove host deletion stops connection and re-add restores repos/sessions.

Required changes/actions: via TUI/daemon delete host, confirm active session/transport
stopped and remote repos absent from panel, re-add same endpoint, verify auto-connect
and old repos/sessions restored and usable without manual cleanup/archiving; record
screenshots/cell dumps. Ensure any admin cleanup uses isolated test host paths without
deleting user files.

Acceptance evidence: live receipt plus deterministic fake-node tests for restoration
and no-archive invariants.

### Work package E — Docs, manifests, closure and workorder verification

Intent: close the milestone honestly.

Required changes: docs/skills updates with dated verification notes; manifest banking;
focused tests and `scripts/verify.sh quick`; closure record; workorder-5 verification
section/append; registry/roadmap updates. Verify all goal success criteria and list any
unmet/skipped item explicitly.

Acceptance evidence: closure record, green guards/quick, receipts, status update.

## 8. Failure, cancellation, restart, contention semantics

- **Unknown host key**: host status red/error typed `unknown_host_key`; dialog shows
  unauthenticated fingerprint and CLI trust instruction; auto-connect backoff continues
  until trust added; Enter force-connect after trust retries; no auto trust.
- **Wrong/missing auth**: typed auth error; add form keeps fields except password
  cleared; password not retried interactively; host status red; force/backoff bounded.
- **Host delete**: stop active transport/invocations, remove password secret, tombstone
  host; TUI removes host from list/repos; no archiving/deleting repos/sessions; failure
  to stop returns typed error and keeps host visible rather than silently orphaning.
- **Host re-add**: same endpoint revives id and auto-connects; repos/sessions appear
  as before; if connection fails, panel still shows repo history? (host section visible
  for active host; status error shown; sessions selected later get typed unavailable
  until connection succeeds).
- **Remote session disconnect**: typed error/status, no local fallback; reconnect
  allows resume/retry per R005; TUI stale refresh fenced.
- **Directory browse failure/race**: typed error in picker, prior path stays; mkdir
  existing/permission errors clear; confirmation registers only canonical target root.
- **Form duplicate submit**: disabled/in-flight guard; closing dialog clears password
  buffer; daemon may still process first request (idempotent host revive).
- **Daemon/TUI restart**: host list/repos restored from daemon storage; status begins
  disconnected/gray and auto-connect retries; no temporary dialog state persisted.

## 9. Compatibility and migration

- All production storage/protocol changes are in R003/R005/RP001; this plan adds UI
  and wiring without new durable schema unless an additive field is required (document
  it). Existing local panel behavior unchanged; remote sections appear only when active
  remote hosts/projects exist.
- `/ssh` and remote helper commands are additive; command catalog sync keeps older
  commands unchanged. Config for node path/password lives in host records/credential
  store, not new global config keys (except any additive defaults already in RP001).
- Remote data from deleted host remains stored under its host id; deleting an unrelated
  host never impacts local repos or other hosts.

## 10. Required tests

### Focused unit tests

- SshDialog state/filter/list/selection/page/add-form field navigation/masking/submit
  payload/clear-on-close/error display/trust hint; status icon mapping; delete action.
- Repos remote group rendering/nesting/status; new-session remote Local flow and R006
  refusal; directory picker remote target state; TUI no secret in snapshots.
- Command catalog/TUI command spec for `/ssh`; dialog map route.

### Integration tests

- tui-test or headless app harness with fake daemon replies for `/ssh` list/add/
  delete/connect and remote repos add/new-session; command route tests; render snapshots
  with status icons and remote sections.
- Fake node/daemon tests for remote repo registration via directory list/mkdir and
  remote root session launch; provider call remains coordinator.

### Restart and recovery tests

- Daemon restart reloads hosts (auto-connect backoff) and remote repos/sessions;
  tombstoned host stays hidden until re-add; re-add restores same projects/sessions and
  pins; session after disconnect surfaces typed failure, no local fallback.

### Contention and cancellation tests

- Rapid host refresh/filter/navigation with out-of-order replies stays coherent; delete
  during connect stops and does not resurrect status; add duplicate endpoint converges
  on revive; directory picker stale response discarded.

### Security and negative tests

- Password never appears in TUI model/snapshot/log/error/protocol response; unknown/
  changed host key shows fingerprint + CLI hint with no trust button/path; raw stderr
  bounded/redacted; no TUI local filesystem or process spawn; unauthorized daemon
  requests refused; directory create invalid/large path refused.

### Migration and compatibility tests

- No new migration unless additive field; existing local `/repos`, panel toggles,
  commands and config unaffected; older daemon without remote requests yields typed
  unavailable state rather than crash; remote R006 limitations reported clearly.

## 11. Required verification commands

```bash
# narrow tests first (use actual family/member names at implementation)
cargo test -p codegg-tui --lib
cargo test -p codegg-tui --test tui_render
cargo test -p codegg --lib
cargo test -p codegg-core
# static guards
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_tui_files_no_local_fs.py
python3 scripts/check_remote_tool_classification.py --self-test
python3 scripts/check_remote_tool_classification.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
# formatting and linting
cargo fmt --all -- --check
git diff --check
# broader suite appropriate to the change (never full)
scripts/verify.sh quick
```

Plus manual live receipt commands (documented in receipt, secrets redacted) and tui-test
runs under isolated daemon/home.

## 12. Documentation updates

- `architecture/tui.md` / `docs/tui.md`: `/ssh` command/dialog keys and statuses,
  remote repos group/add/session flow, R006 limitation.
- `architecture/remote-workspace.md`, `docs/cli.md` (manual node install and trust),
  `docs/tui.md`, skills `tui` and `security-hardening`.
- Workorder-5 receipt index/verification append; closure
  `plans/closure/repos-panel/003-status.md`; roadmap/registry/plan status updates.

## 13. Acceptance criteria

1. `/ssh` composer command opens a host box listing hosts with green connected, red
   error, gray disconnected status icons; j/k/arrows (and documented h/l behavior),
   Ctrl+u/d, NOR/INS filtering and selection work; Enter attempts/forces connect; `d`
   deletes the selected connection (stops if active, no repo/session cleanup/archiving);
   `a` adds a host with host/name/port/user/password/identity/config/node fields.
2. Added hosts persist; daemon independently auto-connects with bounded retry/backoff;
   strict host-key refusal displays unauthenticated fingerprint + CLI trust guidance and
   never auto-trusts; optional password fallback is passwordless-preferred per
   ADR-0104.
3. Repos panel shows remote host sections > repos > sessions; `Shift+A` remote flow
   lists hosts/add-new, opens remote directory picker at remote `~/` with explore, `d`
   mkdir, `a`/Enter select + confirmation, registers remote repo under host id.
4. Remote repos support the panel session actions and launching a session in the
   remote root; a live agent session using the existing OpenScale test credential runs
   with tool execution on the remote host (proven by remote file/path evidence), local
   disk untouched; remote worktree/branch creation reports R006 limitation clearly.
5. Deleting the remote host stops connection and removes it from UI without archiving/
   deleting repos or sessions; re-adding the same endpoint automatically revives and
   restores previously added remote repos/sessions into view with no extra cleanup.
6. tui-test proves local UI paths; live manual receipt proves `sugarwookie@192.168.182.143`
   host connect, remote repo add, live agent session and delete/re-add restoration;
   focused tests, guards, docs, closure and `scripts/verify.sh quick` pass; no
   `scripts/verify.sh full`; no push.

## 14. Stop conditions

Stop and report rather than improvise when:

- R003 or R005 is not implemented/closed, ADR-0104/0105 not accepted, or their wire
  contracts conflict with this UI;
- the remote host cannot run the node because sandbox prerequisites fail closed
  (record exact honest failure; do not disable sandbox or add an unconfined fallback);
- the OpenScale test credential is absent and cannot be supplied without exposing it;
  ask the user for a secure path rather than inventing credentials;
- host delete/re-add needs archiving or deleting history to appear to work;
- trust UX would require in-TUI acceptance or weakening strict host keys;
- remote worktree/branch support is needed for accepted live session (that is R006;
  use remote root session and report limitation).

## 15. Closure evidence required

- Component/route/integration tests and guard self-test results; `scripts/verify.sh
  quick` exit 0 with guard count; no `scripts/verify.sh full`.
- tui-test receipts/cell dumps/screenshots under workorder-5 for `/ssh` and remote
  repos UI paths.
- Manual live receipt under workorder-5: compiled binary + helper checksum/version,
  host trust command (no secret), host add/status, remote repo add, live agent session
  with remote verification + OpenScale provider call proof (no key), delete/re-add
  restoration proof and local disk untouched proof. Clearly label manual/non-CI.
- Docs/skills updated with dated verification notes; closure record naming commands
  run and anything not verified; roadmap/registry statuses; workorder-5 success-criteria
  verification appended.

## 16. Handoff notes

- Do not print the OpenScale key or password; use existing secure config/env or ask
  the user. Never include secrets in receipts, logs, screenshots or commands.
- Remote host `sugarwookie@192.168.182.143` has key auth from this environment and no
  preinstalled codegg/cargo; use cross-build + copy for manual node install. Verify
  remote architecture/glibc dynamically for the Linux target before copying.
- Trust uses `codegg remote trust` (CLI) in the isolated daemon home used for the run;
  make sure the daemon under test sees the same data directory/home as the CLI trust
  command. Do not reuse the user's default CodeGG home for test state unless isolated
  by env.
- Clean temporary compile/runtime artifacts after receipts while preserving evidence.
- Never run `scripts/verify.sh full`, never push; leave worktree clean.
