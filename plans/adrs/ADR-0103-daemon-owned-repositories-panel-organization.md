# ADR-0103: Daemon-Owned Repositories Panel Organization

Status: accepted

Date: 2026-12-18

Decision owners: project maintainers

Related specification sections:

- `plans/000-long-term-specification.md#13-multi-project-and-multi-session-tui`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#phase-4--multi-project-and-multi-session-tui`

Affected subsystem roadmaps:

- `plans/subsystems/repos-panel-roadmap.md`
- `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`

## Context

CodeGG has durable projects, workspaces, sessions, worktrees, archive and soft-delete
state, session fork/launch operations, and a bounded `/panels` docking system. It does
not have a keyboard-first repository/session navigation surface, durable pin ordering,
a recoverable organizational "remove this repo from my list" action, a daemon-generated
unique fork title, or a projected per-session activity state that distinguishes a
completed turn from a failed one or from active subagent progress.

The work order requires a `/repos` panel backed by the same durable authority as the
rest of the daemon, because a future frontend cannot reconstruct pins, archive causes,
or session status from local UI state. It also requires repository removal to archive
sessions and adding the repository back to restore them as if nothing happened, without
deleting files.

## Decision drivers

1. Business logic and durable ordering belong in the daemon; the TUI renders a bounded
   projection and sends intent requests.
2. A pinned session remains owned by its repository; pinning is a presentation/quick
   access relation, not a second session or a second workspace.
3. Removing a repository from the listing is organizational and recoverable, distinct
   from deleting files, a workspace, a project, or a session.
4. Session outcome/activity for the panel is intentionally ephemeral: a daemon restart
   must not invent a green/red result for a turn that is no longer running.
5. Existing archive, soft-delete, restore, rename, fork and launch contracts stay the
   authority; the panel composes them rather than adding a parallel session store.
6. Directory selection and directory creation for adding a repository must not make
   the TUI read or mutate the local filesystem directly.

## Considered options

### Option A — TUI-owned panel state with existing per-project requests

The TUI remembers pins, expanded rows, archive intent and status in local UI state and
calls existing requests per project. Benefits: smaller daemon surface. Costs: pins die
with the frontend, other frontends cannot share them, re-adding a repository cannot
know which sessions it archived, and the panel degrades into N+1 session-list calls.
Failure mode: a project with many sessions or a daemon restart loses the user's
organizational state while the session data remains.

### Option B — Daemon-owned bounded panel projection and service layer (selected)

A daemon `ReposPanel` service owns the bounded tree projection and the panel's
organizational operations, while reusing existing session/project/workspace stores for
the underlying lifecycle. Benefits: one authority for all frontends, transactional
archive/restore semantics, restart-safe pins, and testable daemon behavior without a
terminal. Costs: additive storage and protocol surface, one more projection to keep
fresh.

### Option C — Make pins and archive causes frontend preferences

Store pins in the existing preferences store keyed by session id and derive archive
causes by heuristics. Benefits: no session-schema change. Costs: preferences are not
transactional with session lifecycle, stale ids accumulate, project removal cannot
atomically set/clear causes, and "add it back like nothing happened" is not reliable.

## Decision

**D1 — The daemon owns one bounded repository-panel projection and mutation surface.**
The projection includes active local projects, active remote host groups and their
projects, the ordered pinned session list, and per-session activity state. It excludes
archived and deleted sessions. Repositories are existing project records; a repository
label is the basename of its containing folder (local canonical root or remote
`TargetRoot`), falling back to the project display name when no root is available.
Local repositories appear in `Repositories`; active remote hosts with projects appear
as host groups. The TUI does not call one session-list request per project to paint the
panel.

**D2 — Pinning is a durable, ordered, session-owned relation.**
A pin row references a session and stores its stack order. Pins survive daemon
restart, archive and repository removal; deleting a session removes its pin. A pinned
session is rendered once in the `Pinned` section and is unpinned back into its owning
repository; its normal session keymaps remain available from the pinned row. Pinning
an already pinned session toggles/unpins; re-pinning appends to the end of the stack.
Removing a pin compacts later pins without disturbing earlier ones. There is no
product cap on pinned sessions; the first 24 visible active pins receive the fixed
quick-switch labels `1..9, 0, -, =, !, @, #, $, %, ^, &, *, (, ), _, +` in that order,
and later pins are unnumbered. Archived pins remain in the stack but are hidden until
restored, so restoring a repository returns its pinned sessions in their original
relative order. Pin mutations are serialized in a transaction.

**D3 — Repository removal is a recoverable organizational operation.**
Removing a repository from the panel archives its active sessions with an explicit
`project_removal` archive cause and marks the project archived/hidden; it does not
delete repository files, workspaces, worktrees, session history, or pins. Registering
or adding the same repository again reactivates the project and unarchives only the
sessions whose archive cause is `project_removal`. Sessions the user archived
individually remain archived. A remote host deletion is not this operation: it hides
the host without archiving its projects or sessions (ADR-0105).

**D4 — Session archive and delete remain distinct.**
Archiving a session through the panel uses the existing archive persistence with a
user archive cause, removes it from the visible panel while keeping its data and pin
entry, and is the recoverable action whose recovery UI is deferred. Deleting a session
uses the existing delete contract (with confirmation in the TUI), removes its pin,
and is not presented as recoverable in this panel. Active turns and parked waiters are
resolved through the existing daemon cleanup path before a session leaves the active
panel.

**D5 — Fork titles are generated by the daemon and unique in the repository.**
Both same-worktree fork (`f`) and new-worktree fork (`Shift+F`) use one daemon naming
helper. The helper derives candidates from the parent's trimmed title as
`"<title> <n>"` starting at `n = 1`, skipping every title already used by a
non-deleted session in the same project (including archived sessions, so a restore
cannot create a duplicate). The first unused candidate is assigned atomically with
session creation. Branch/worktree naming remains the existing worktree generator's
responsibility.

**D6 — Panel session activity is a live runtime projection, not durable state.**
Daemon runtime records the latest turn outcome for each session and whether subagent
work completed during the current active turn. The projected states are
`open`/`gray` (no completed outcome, or active turn without subagent completion),
`completed`/`green` (latest turn succeeded), `error`/`red` (latest turn failed), and
`partial`/`blue` (turn active and at least one subagent task completed during that
turn). A live spinner is shown while the session has an active turn. Turn start
clears the previous visible outcome; success/failure sets the new outcome; daemon
restart resets all states to `open`/`gray` because this state is not persisted.

**D7 — New-session option selection is daemon-resolved.**
The new-session box offers three horizontally navigated option lists: repository,
worktree, branch. Worktree choices are the project's local root (`Local`), `New
worktree`, and existing managed worktrees. The branch list applies only when `New
worktree` is selected and offers the repository's base branches plus a `New branch…`
entry: choosing an existing branch uses it as the base ref with a daemon-generated
target branch; choosing `New branch…` opens a bounded inline target-branch name field
(a blank name falls back to the daemon-generated name) using the configured default
base branch. For `Local` and existing worktrees the branch list displays the checkout's
current branch without making it an editable choice. Defaults are the repo under the
cursor (or last-worked repository, then alphabetical fallback when no repository row is
selected), `New worktree`, and `main` (falling back to the repository's default/current
branch when no `main` exists), with the worktree/branch/repository defaults configurable
in `Config`. Remote worktree creation and remote branch enumeration remain in the
remote-workspace R006 Git/LSP milestone; a remote project can launch a session in its
registered local root under R005.

**D8 — Local and remote directory browsing is daemon-mediated.**
Adding a repository uses a bounded directory browser rooted at the target's home
directory. Local listing and directory creation are daemon requests; remote listing
and creation are node-mediated for the selected host. The TUI never reads the local
filesystem directly. Paths are canonicalized by the target host before a workspace is
registered, and directory creation is a deliberate confirmed action.

**D9 — Panel toggle overrides are ephemeral frontend state.**
The `[`, `]` and `\\` panel views snapshot and restore the live panel layout; they never
write temporary overrides or focus-view hiding into the persisted panel layout
configuration. Existing dialog/editor/browser local key bindings take precedence over
these global Normal-mode bindings.

## Consequences

### Positive

- All frontends can render the same repository tree, pin stack, archive semantics and
  activity projection from daemon state.
- Repository removal is reversible without filesystem effects and without resurrecting
  sessions the user archived separately.
- Pin order and fork uniqueness are testable at the daemon boundary without a terminal.
- The TUI stays a projection/input surface and keeps existing session authority.

### Negative

- Additive storage migrations and bounded projection/event plumbing are required.
- Session runtime must track a small amount of ephemeral outcome state and emit
  invalidations when subagent/activity state changes.
- The first 24 pinned quick-switch slots need a documented fixed label table shared by
  tests and docs.

### Neutral or deferred

- A recovery UI for archived sessions and removed repositories is deferred; archive
  persistence and restore operations remain usable through the daemon.
- Remote worktree/branch operations wait for the remote-workspace R006 Git/LSP plan.
- Expanded/collapsed row state is frontend view state and need not be durable.

## Compatibility and migration

- New migrations follow the recorded-version pattern. The expected next migration is
  v106 for pin ordering and archive cause; storage layout version advances with it.
- Existing sessions without an archive cause are treated as user-archived until a new
  archive operation records a cause. Existing projects are active; no backfill of pins
  is required.
- New protocol requests/responses and DTOs are additive; existing request variants keep
  their meanings. Older clients simply do not show the panel.
- `Config` gains an optional repositories defaults block; absent keys resolve to the
  documented defaults.

## Security and reliability implications

- Archive/remove/restore and pin updates run as single SQLite transactions with the
  existing daemon authorization policy; cross-project session access stays checked.
- Panel mutations never delete repository files. Directory creation uses the existing
  bounded path policy and requires confirmation in the UI.
- Activity state contains no message content, tool output or credentials and is not
  persisted, so it cannot leak across restarts or into audit records.
- Concurrent archive/remove/restore and fork naming races are serialized or guarded by
  project/session identity; stale TUI replies are fenced by request identity/generation.

## Verification

- Migration and reopen tests prove pin order survives restart, archive cause survives
  restart, and repository restore restores only removal-archived sessions.
- Daemon tests prove pin stack semantics, 24-slot mapping, delete removes pin, archive
  hides pin, and two repositories with the same folder name remain distinct.
- Fork tests prove title uniqueness under concurrent and repeated forks for both
  same-worktree and new-worktree paths.
- Activity tests prove gray/green/red/blue transitions, turn-start reset, subagent
  completion, and restart-to-gray behavior without persisted outcome state.
- TUI tests and a tui-test receipt prove all panel keys, three-option-box navigation,
  directory add/remove flows and status/spinner rendering.

## Supersession

None. This record composes with ADR-0072 and ADR-0073 for remote workspaces and remote
hosts; ADR-0104 and ADR-0105 govern SSH authentication and host lifecycle respectively.
