# Repos Panel Milestone 001 — Local Repos Panel and Session Organization

Status: implemented

Closure record: `plans/closure/repos-panel/001-status.md`

Implementation commits: `73edb1fed`, `47338de24`, `eee7b3c10`

Repository baseline: `d0690908a` on `feat/auto-20261217-8ab62ae2` (2026-12-18)

Source roadmap:

- `plans/subsystems/repos-panel-roadmap.md#rp001--local-repos-panel-and-session-organization`

Long-term requirements:

- `plans/000-long-term-specification.md#13-multi-project-and-multi-session-tui`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0103-daemon-owned-repositories-panel-organization.md`

Primary class: capability

## 1. Objective

Deliver a fully working local `/repos` panel and its daemon-owned organizational
contract: ordered pins and quick-switch slots, session actions (rename, delete,
archive, same-worktree fork, new-worktree fork, new session with three-option box),
repository add via daemon directory browsing and remove/restore, live session status
bubbles/spinners, and configurable new-session defaults. Remote host sections are
reserved in the model but populated in RP003.

## 2. Why this milestone is ready

- ADR-0103 captures the owner's answers and settles all panel organization decisions.
- Existing project/workspace/session stores, session launch, fork, archive, delete,
  rename, worktree and Git branch-list contracts can be composed without a new session
  model.
- Existing panel host/dialog infrastructure, list filtering, inline-edit and confirm
  components give the TUI reusable patterns; workorder-4 rename behavior is known.
- No remote transport is required for this milestone.

## 3. Current implementation evidence

At the baseline:

- `crates/codegg-tui/src/panels/mod.rs` defines `SidePanelId`, `PanelSlot`,
  `SidePanelHost` and hosted panels; `Files`, `Diff`, `Review` exist, `Repos` does
  not. `dialog_map.rs` maps `DialogType` to dialogs/docking targets.
- `crates/codegg-tui/src/command.rs` and `crates/codegg-core/src/command_catalog.rs`
  define slash commands; `/files` and `/panels` exist, `/repos` does not.
- `crates/codegg-tui/src/input.rs` main Normal map has no pinned-session or repos
  keymap; `\\` maps to `OpenProjectPicker`. `app/state/panel_hotkeys.rs`, `app/render.rs`
  and `commands/panels.rs` own panel rendering/persistence.
- `components/dialogs/files.rs`, `file_tree.rs`, `commands/file_tree.rs`,
  `app/state/file_tree.rs` implement inline rename/create/confirm and filter patterns;
  `components/list_filter.rs` provides NOR/INS filtering; `components/spinner.rs`
  owns the 100 ms spinner cadence.
- `src/core/daemon_projects.rs`, `daemon_sessions.rs`, `session_launch.rs`,
  `daemon_workspace_dashboard.rs`, `crates/codegg-core/src/session/store.rs`,
  `project_catalog.rs`, `project_storage.rs` and `workspace.rs` own the relevant
  lifecycle. `ProjectArchive` only changes project lifecycle; `ProjectRegister`
  returns an existing archived project without reactivating it; `fork_as` uses
  `"{} (fork)"`; `SessionDelete` has `permanent`; session schema migration v105 is
  the highest applied and `STORAGE_LAYOUT_VERSION = 105`.
- `crates/codegg-protocol/src/projection/dto.rs::SessionSummaryProjection` carries
  idle/running/paused formatted status and active subagent count, but no latest-turn
  outcome or partial state. `SessionRuntimeStatus` is Idle/Running/Paused.
- `crates/codegg-config/src/schema.rs::Config` has panel/layout fields but no repos
  defaults block. No generic home-rooted daemon directory-picker RPC exists.

## 4. Invariants that must not regress

- TUI performs no local filesystem reads/mutations; all local directory listing and
  mkdir go through daemon requests (existing no-local-fs guard).
- Existing project/session/workspace ownership, authorization, audit, and session
  transcript/message storage remain authoritative; pins are additive.
- Removing a repository never deletes files, worktrees, projects or session rows and
  never restores individually archived sessions.
- Existing archive/delete/rename/fork/launch request behaviors used elsewhere remain
  compatible except the deliberate fork-title rule.
- Session activity state is memory-only and resets to open/gray after restart.
- Panel query/update responses are bounded and generation-fenced; stale replies cannot
  resurrect deleted/archived rows.
- `scripts/verify.sh full` is never run; `scripts/verify.sh quick` and focused tests
  stay under the workorder's three-minute iteration budget.

## 5. Scope

### In scope

- Daemon: pin storage/service, archive cause, project panel removal/restore semantics,
  repos-panel query projection and action requests, bounded local directory browse and
  mkdir, unique fork naming, new-session options/start, activity projection/event
  invalidation, config defaults.
- TUI: `ReposPanel` hosted panel/dialog component with Pinned/Repositories/(reserved
  remote-host) groups, expandable rows, selection and all specified session/repo keys;
  inline rename; confirmations; new-session three-option box; local directory picker
  rooted at home with mkdir and confirmation; status bubbles and right-edge spinners;
  pinned quick-switch in main Normal mode; any needed dialog map/command wiring for
  direct `/repos` opening (panel-toggle behavior remains RP002).
- Tests, migrations, docs/guards, and a tui-test receipt under workorder-5 receipts.

### Explicitly out of scope

- `[`/`]`/`\\` global panel toggles and `/panels` docking integration (RP002, except
  basic dialog/command plumbing needed to open the panel).
- `/ssh`, remote host status, remote directory browse and remote sessions (RP003).
- Recovery UI for archived sessions/repositories.
- Remote worktree/branch creation.
- Changing existing project picker/worktree picker flows beyond the shared daemon
  naming/removal helpers.

## 6. Required production changes

### Core/domain

- Add a repos-panel domain/service module (for example `src/core/repos_panel.rs` plus
  core store helpers) owning: ordered pin list operations, active panel tree
  assembly, repository removal/restoration, session archive cause, fork title
  allocation, activity snapshot, and local directory listing/mkdir authorization.
- Extend session/project storage helpers with: list sessions for panel, pin stack
  queries, archive with cause, restore only project-removal archive, project removal
  transaction, unique title allocation under a project, and activity updates.
- Fork naming: central helper produces `"<trimmed parent title> <n>"` from n=1 and
  picks the first title unused by any non-deleted session in the project; use it from
  both existing fork paths (`SessionFork` and `SessionLaunch` fork) so the panel's
  `f` and `Shift+F` agree.
- Project registration/restoration: when adding a repository whose canonical root is
  already a project, reactivate archived project state and unarchive only sessions
  whose archive cause is `project_removal`; preserve pins and user archives. Ensure
  exists/archived cases return the same project identity.
- Activity state: add runtime fields for latest turn outcome (none/completed/error)
  and `subagent_completed_in_turn` plus reset on turn start; update on turn success/
  failure and subagent task completion; expose snapshot helpers. Do not persist.
- New-session options: daemon resolves the chosen repository, worktree choice
  (local root, new, existing managed worktree) and branch selection (base branch or
  new branch) into the existing launch/create/fork paths, validating ownership and
  target; reuse existing branch list (`GitRead`) and worktree list. Remote worktree/
  branch returns a typed unavailable state until R006 while coarse remote root session
  support is plumbed for RP003.
- Local directory browsing: daemon request handler lists directories (and enough file
  context for exploration if designed so) under a requested absolute path, defaulting
  to the daemon user's home; bounded entry count, sorted deterministic order, no
  path outside explicit requested path (this is an operator browsing surface, not a
  workspace containment promise, but errors are typed and bounded); mkdir validates a
  single path component/absolute child under the requested parent and reports
  existing/non-directory errors.
- Pin quick-switch mapping table shared/derived in one place for the 24 labels.

### Storage and migrations

- Add the next free recorded-version migration (expected v106; re-check current
  highest) in `crates/codegg-core/src/session/schema.rs` and bump
  `STORAGE_LAYOUT_VERSION`.
- Persist pins in a table keyed by `session_id` with a stack order and creation time;
  indices support ordered fetch; foreign-key/cascade behavior matches session delete
  policy. If SQLite requires it, normalize order in transactions.
- Add an archive-cause column/state on session (or an equivalent side table) with
  values distinguishing user archive from project-removal archive; default legacy
  archived rows to user/unknown so restore never unarchives them accidentally.
- Migration tests migrate a populated pre-v106 database and reopen, proving existing
  sessions/projects remain readable, archived rows keep user semantics, and pins
  round-trip.

### Protocol and DTOs

- Add additive `CoreRequest` variants (names may follow existing naming style):
  - `ReposPanelQuery` (bounded panel tree + pinned order + activity) and response DTOs
    (`ReposPanelSnapshotDto`, `RepoGroupDto`, `RepoRowDto`, `PanelSessionRowDto`,
    `SessionActivityDto`, `PinnedSessionRowDto` with ordinal/label/unnumbered).
  - Pin action (set/unpin or toggle), repository remove, directory list/create,
    new-session options, and a new-session start request that composes repo/worktree/
    branch selection. Reuse existing `SessionRename`, `SessionDelete`,
    `SessionArchive`, `SessionFork`, `SessionLaunch`, `ProjectRegister` where their
    semantics fit; add only what the panel needs.
  - Additive response variants/events for panel invalidation/activity changes; if a
    new `CoreEvent` variant is used, ensure existing clients' deserialization remains
    compatible or route through the existing invalidation event pattern.
- All new optional DTO fields use serde defaults and never carry filesystem/secret
  data beyond display labels and IDs.
- Add policy/authorization descriptors for the new requests and audit metadata for
  pin/remove/restore/directory create.

### Runtime and concurrency

- Serialize pin mutations, remove/restore, archive/delete side effects and fork naming
  per daemon store transaction; a race between two forks must produce distinct titles.
- On archive/remove/delete, cancel/stop active turn work and resolve permission/
  question waiters through the existing runtime cleanup path before the row leaves
  the visible panel; evict stale runtime entries as appropriate so restored sessions
  start cleanly.
- Repos-panel refresh uses request identity/generation fences in TUI; panel events
  coalesce refreshes; status updates for subagents/turns emit invalidations.
- Local directory browse/mkdir executes under daemon-owned blocking filesystem work
  with bounded response size and typed errors; never blocks the async reactor on
  unbounded directory trees.

### Frontend or operator surface

- Add a hosted `ReposPanel` component/state (for example `components/dialogs/repos.rs`)
  backed by TUI commands/state module (for example `commands/repos.rs` /
  `app/state/repos.rs`) with:
  - sections: `Pinned`, `Repositories`, and placeholder/group rendering ready for
    remote host sections; repo/host/group rows collapsible with selection and
    expand/collapse keys; session rows show title, status bubble, pinned label and
    active spinner on the right border.
  - session keys: `p` pin/unpin, `r` inline rename (same Enter/Esc/blank-cancel rules
    as workorder-4 files), `Delete`/`Backspace` permanent delete (existing
    `SessionDelete` contract with confirmation; removes pin), `a` archive (retains pin
    hidden with user cause), `f` same-worktree fork, `Shift+F` new-worktree fork, `n`
    new-session box.
  - repo keys: `Delete` remove with confirmation; `Shift+A` add repository flow
    (target choice local/remote shell ready, local directory picker rooted at home,
    `d` mkdir, `a`/Enter select + confirmation, Esc cancel); Enter on session switches
    to it.
  - new-session box: three horizontally navigable option lists (repo/worktree/branch)
    with `h/l`/left-right switching, `j/k`/up-down selection, Ctrl+u/Ctrl+d paging,
    NOR/INS filtering per list, Enter selects and advances, `a` on any step/Enter on
    last starts. Worktree list is Local root, New worktree, existing managed worktrees.
    Branch list applies only to New worktree: repository base branches (default main
    when present, else repository default/current) plus `New branch…`, which opens a
    bounded inline target-branch name field (blank falls back to the daemon-generated
    branch name); Local/existing show their current branch read-only. Defaults current
    repo (or last-worked/alphabetical fallback), New worktree, main; configurable
    defaults read from `Config`.
  - directory picker: daemon-backed listing/mkdir rooted at `~/`, selection
    confirmation, error state and refresh; no TUI filesystem access.
  - status bubble colors: green completed, blue partial, red error, gray open; spinner
    animation reuses the shared 100 ms cadence and is visible on narrow widths.
- Input/app routing: add pinned quick-switch handling for main Normal mode only (not
  Insert/editor/dialog/filter), mapping the fixed 24 label keys to visible pinned
  slots; no-op for absent slots without typing. Ensure panel focus is given priority
  over global shortcuts for keys used by panel actions.
- Add `Config` repos defaults (optional block, e.g.
  `repos.new_session_worktree = "new" | "local"`,
  `repos.new_session_branch = "main"`, optional repository default selector) with
  defaults matching ADR-0103 and update `codegg.example.jsonc`; validate invalid
  values fall back safely and are covered by config tests.
- Open the panel via the existing command/dialog route needed for RP001 (`/repos`
  shell wiring can land here and be completed in RP002), and ensure the panel is
  reachable as a left-side view for tui-test.

### Security and authorization

- Add authorization/policy entries and audit for new mutating requests; restrict
  directory browsing/creation to the local-owner daemon scope and validate path input.
- Confirm/download/remove destructive-looking actions require explicit modal
  confirmation in TUI; daemon still enforces authorization and project ownership.
- No repository file deletion or shell execution is introduced by directory mkdir.
- Add refusal dispositions/manifests if new refusal text is added and verify guards.

### Documentation and static guards

- Update `architecture/tui.md`, `architecture/protocol.md`,
  `architecture/storage-catalog.md`, `architecture/project_catalog.md` (if project
  restore semantics change), `docs/tui.md`, and relevant skills.
- Update any generated command catalog consistency, comments/test portfolio/refusal/
  writer manifests via sanctioned commands only. Add focused keymap/panel tests and
  ensure existing guards pass.

## 7. Ordered work packages

### Work package A — Storage, domain service and panel projection

Intent: make the daemon contract real and testable before UI work.

Required changes: migration for pins/archive cause; store methods; project
remove/restore transaction; unique fork naming helper; repos-panel query snapshot and
activity structs; authorization/audit hooks.

Acceptance evidence: focused core/root tests for pin stack, archive cause, remove/
restore, fork naming race and projection; populated migration/reopen test; guard
checks for new storage/manifests.

### Work package B — Session actions and new-session options

Intent: expose daemon operations for every panel key.

Required changes: protocol requests/DTOs for pin toggle, archive/delete with cleanup,
fork/new-worktree fork naming, directory browse/mkdir, new-session options and start;
config defaults; runtime activity transitions/events.

Acceptance evidence: protocol round-trip tests, daemon handler tests (including
refusals and authorization), config tests, activity state machine tests and restart
reset test.

### Work package C — TUI Repos panel and interactions

Intent: deliver the keyboard-first panel UI and all local keys.

Required changes: ReposPanel component/state, status bubble/spinner rendering,
selection/expand/collapse, inline rename, confirmations, new-session three-option box,
directory picker, quick-switch input routing, refresh/invalidation fencing.

Acceptance evidence: component/keymap tests, render snapshot tests, input conflict
tests, and tui-test live run for all panel flows (including restart/daemon reattach
where relevant).

### Work package D — Add/remove/restore integration and readiness

Intent: prove organizational semantics end-to-end, including repo add from `~/`,
mkdir, confirmation, remove, re-add restoration and pins.

Required changes: finish directory picker/add flow, repo removal confirmation and
re-registration restore wiring; ensure existing `/files` and project picker paths
remain unchanged outside deliberate shared helper updates.

Acceptance evidence: tui-test receipt proving files untouched, archived sessions
hidden, re-add restores them, user-archived session stays archived, pinned order
returns, and quick-switch keys match visible labels.

### Work package E — Documentation, manifests and closure evidence

Intent: keep corpus and guards truthful and produce closure record/plan/receipt.

Required changes: architecture/docs/skills updates with dated source verification;
manifest banking via sanctioned commands; workorder-5 receipt directory with
screenshots/cell dumps; closure record `plans/closure/repos-panel/001-status.md` and
registry/roadmap status updates.

Acceptance evidence: `scripts/verify.sh quick` green; focused tests recorded;
tui-test receipt; closure record names what was and was not verified.

## 8. Failure, cancellation, restart, and contention semantics

- **Pin races**: concurrent pin/unpin operations serialize; duplicate pin requests
  converge or toggle deterministically as specified; order has no gaps for visible
  pins and preserves relative order on restore.
- **Archive/remove with active turn**: cancellation resolves waiters and evicts runtime
  before commit/hide; if cancellation cannot complete within bounded cleanup, return a
  typed failure and leave the panel row visible rather than orphaning a turn.
- **Restore race**: project re-registration concurrently with removal serializes;
  only rows with project-removal cause unarchive, and user-archived sessions remain.
- **Fork race**: concurrent fork naming transactions allocate distinct titles; retry
  on unique conflict cannot duplicate titles.
- **Stale UI reply**: query responses carry generation/request identity; older
  snapshots are discarded and deleted/archived rows cannot reappear.
- **Daemon restart**: pins/archives/projects persist; activity resets to open/gray;
  panel reloads from storage; in-flight panel dialogs fail cleanly with a daemon
  unavailable message.
- **Directory errors**: missing/permission-denied/not-a-directory mkdir/list return
  typed errors and leave the picker usable; partial filesystem state is never
  reported as success.

## 9. Compatibility and migration

- Migration is additive; existing sessions default to no pin and user/unknown archive
  cause. Existing `ProjectArchive` remains available but panel removal uses the new
  cause-aware path. Existing `ProjectRegister` callers see the same shapes and keep
  working; re-registering an archived project now reactivates it.
- Existing fork call sites intentionally adopt the new unique incrementing title
  behavior; update tests/docs that asserted the old `(fork)` suffix.
- Existing `SessionDelete`, `SessionArchive`, `SessionRename` meanings remain;
  archive causes are additive and legacy rows are never assumed project-removal.
- Existing panel layout/config remain compatible; new config block optional with
  safe defaults. `/repos` command addition is additive; no existing command renamed.

## 10. Required tests

### Focused unit tests

- Pin stack: append, toggle, un-pin middle compacts later only, unlimited pins, first
  24 labels exact order, unnumbered beyond 24, hidden archived pins preserve relative
  order, delete removes pin.
- Archive cause/project removal/restoration: user archive vs project removal,
  idempotent remove/restore, project re-register restore only project-removal rows,
  pinned restoration, files untouched.
- Fork naming: repeated forks increment, archived/non-deleted title collision skipped,
  concurrent forks unique, same-worktree and new-worktree share naming.
- Activity projection: turn start clears outcome, success green, failure red, active
  subagent completion blue, active with no subagent grey, idle grey, restart grey.
- Directory browse/mkdir bounds, path validation, home default, sorted output, error
  mapping; new-session options/default/config parsing and validation.

### Integration tests

- Daemon request handlers for every new operation with authz/audit assertions and
  event invalidation; stale generation handling if server-side.
- TUI component tests: row hierarchy, collapse/expand, key handling in Normal vs
  filter/insert, inline rename blank/Esc/Enter, confirmations, new-session box
  navigation/filter/advance/accept, status glyph/color and spinner tick.
- Input map tests: pinned quick-switch labels in main Normal only; dialog/editor keys
  unchanged; no typing leakage in Insert.

### Restart and recovery tests

- Populated migration/reopen for v106; daemon restart preserves pins, archive causes,
  project state; activity resets; archived rows remain hidden and restore works.
- Active turn/panel dialog across daemon restart behaves as bounded failure, not stale
  success.

### Contention and cancellation tests

- Concurrent pin/unpin and fork naming transactions; archive/remove race with active
  turn cancellation; stale panel query response ordering; repeated remove/re-add
  idempotence.

### Security and negative tests

- Unauthorized/unknown project/session IDs refused; directory browse path escapes/
  invalid components refused; no secret in panel projection/audit; TUI no-local-fs
  guard; confirmation required for delete/remove.

### Migration and compatibility tests

- Legacy archived sessions retain user semantics; legacy project archive/restore
  remains valid; existing session list/fork/launch tests updated only for intentional
  title change; config without repos block resolves defaults.

## 11. Required verification commands

```bash
# narrow tests first (use actual family/member names discovered at implementation)
cargo test -p codegg-core
cargo test -p codegg --lib
cargo test -p codegg-tui --lib
cargo test -p codegg-tui --test tui_render
cargo test -p codegg-protocol
# static guards
python3 scripts/check_tui_files_no_local_fs.py
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_comment_budget.py
python3 scripts/check_test_portfolio.py
# formatting and linting
cargo fmt --all -- --check
git diff --check
# broader suite appropriate to the change (never full)
scripts/verify.sh quick
```

Also run any guard whose manifest is touched and its self-test; record actual command
names and results in the closure record. Never run `scripts/verify.sh full`.

## 12. Documentation updates

- `architecture/tui.md` and `docs/tui.md`: repos panel, hierarchy, keymaps, new-session
  box, status/spinner, panel override contract (RP002 includes global toggles; keep
  sections coordinated).
- `architecture/protocol.md`, `architecture/storage-catalog.md`,
  `architecture/project_catalog.md` (restore semantics), and `docs/configuration.md`
  or config docs for repos defaults.
- Skills: `tui`, `session-storage`, `config` (only facts changed; dated source
  verification lines; budget banked if required).
- `plans/registry.md`, roadmap §12, implementation plan status, closure record and
  workorder-5 receipt index.

## 13. Acceptance criteria

1. `/repos` opens a panel showing `Pinned` and `Repositories` (local repos named after
   containing folders), with expandable repository rows and session rows (multiple
   sessions/agents per repo supported).
2. Selecting a session row supports `p` (pin/unpin, stack semantics, 24 labels
   `1..9, 0, -, =, !, @, #, $, %, ^, &, *, (, ), _, +`), `r` (inline rename with
   Enter/Esc/blank cancel), Delete/Backspace (confirmation, delete), `a` (archive and
   remove from panel, recoverable storage), `f` (same-worktree fork with unique
   incrementing title), `Shift+F` (new-worktree fork with same naming), and `n`
   (new-session box).
3. Pinned sessions remain owned by their repo, support all normal session keys, show
   slot labels and quick-switch from main Normal mode; further pins are unnumbered.
4. Repo Delete removes the repo from the listing after confirmation without deleting
   files/workspace/worktree, archives its sessions, and adding the same repo again via
   `Shift+A` restores the repo and those sessions (individually archived sessions stay
   archived).
5. `Shift+A` offers local/remote choice, opens the daemon-backed directory picker at
   `~/` for local, supports exploring, `d` mkdir, `a`/Enter selection and
   confirmation; remote choice is a visible shell wired in RP003.
6. The new-session box shows three horizontally navigable option lists
   (repo/worktree/branch) with j/k, arrows, Ctrl+u/d, NOR/INS filtering, Enter advances,
   `a`/last Enter starts, defaults current repo (or last-worked/alphabetical when no
   repo selected), New worktree, main, configurable in config; `n` then `a` starts.
7. Status bubbles render green completed, blue partial, red error, gray open; active
   sessions show a single-line right-border spinner; state is live and resets after
   daemon restart.
8. All tui-test flows pass and are receipted; focused tests, migration/reopen test,
   guards and `scripts/verify.sh quick` pass; no TUI local filesystem access.

## 14. Stop conditions

Stop and report rather than improvise when:

- ADR-0103 is not accepted or conflicts with a new ownership decision;
- a required migration cannot preserve populated data safely;
- an existing request contract must be broken incompatibly instead of additively;
- remote worktree/branch behavior is needed to meet local acceptance (move to RP003/
  R006 rather than smuggling remote Git);
- a guard or canonical invariant must be weakened to pass;
- live/operator evidence is required but unavailable.

## 15. Closure evidence required

- Implementation commit(s) with focused test logs and `scripts/verify.sh quick` result
  (exit 0, guard counts).
- Migration/reopen and concurrency tests named with results.
- tui-test receipt under
  `/Users/davidbowman/projects/screenshots/workorder5/receipts/` containing screenshots
  and cell dumps proving all acceptance-criteria keys and restart/status behavior.
- Updated plan/roadmap/registry statuses and `plans/closure/repos-panel/001-status.md`
  recording commands actually run, known baseline/pre-existing failures, and anything
  not verified.

## 16. Handoff notes

- Run the migration number check first (`STORAGE_LAYOUT_VERSION` and schema ladder) so
  RP001 and remote R003 do not collide on v106/v107.
- Existing TUI lib/tui_render suites have documented pre-existing failures at baseline
  (4 lib / 12 tui_render families as recorded in M004 closure); distinguish them from
  regressions.
- Use isolated test daemon/home and tui-test skill; clean temporary runtime/artifacts
  after receipts while keeping receipts under workorder-5 directory.
- `scripts/verify.sh full` is forbidden by workorder rule; never push.
- Preserve user changes and dirty files; worktree is clean at plan start.
