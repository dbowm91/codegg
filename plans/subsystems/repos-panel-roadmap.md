# Repos Panel and Session Navigation Roadmap

Status: closed (2026-12-20)

Long-term references:

- `plans/000-long-term-specification.md#13-multi-project-and-multi-session-tui`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md#18-remote-projects-and-execution-targets`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`
- `plans/001-terminology-and-domain-model.md#6-session-and-interaction-terms`
- `plans/002-long-term-roadmap.md#phase-4--multi-project-and-multi-session-tui`

Related ADRs:

- `plans/adrs/ADR-0103-daemon-owned-repositories-panel-organization.md`
- `plans/adrs/ADR-0104-ssh-password-fallback-and-credential-storage.md`
- `plans/adrs/ADR-0105-durable-ssh-host-lifecycle-and-restoration.md`
- `plans/adrs/ADR-0072-remote-workspace-target-identity-and-node-execution-boundary.md`
- `plans/adrs/ADR-0073-ssh-transport-trust-and-host-configuration-surface.md`

Originating directive: `/Users/davidbowman/projects/screenshots/workorder5/work_order_5.md`.

## 1. Purpose and ownership boundary

This subsystem owns the keyboard-first repository/session navigation surface and its
daemon-side organizational contract: the `/repos` panel, pinned-session ordering and
quick-switch slots, repository removal/restoration, session archive/delete/fork/new
session actions from the panel, panel integration (`/panels`, `/repos`, `[`, `]`,
`\\`), the `/ssh` host management box, and the frontend wiring that makes remote
repositories and sessions reachable from those surfaces.

It consumes, and does not re-own:

- the project catalog, workspace target model, session store and session launch
  service (ownership stays in their existing subsystems);
- the remote-workspace target/node transport, host lifecycle, authentication and
  tool-call forwarding milestones R003/R005 (owned by
  `plans/subsystems/remote-workspace-and-ssh-execution-roadmap.md`);
- the command catalog, dialog manager and panel docking infrastructure;
- permission, authorization, audit and process-ownership machinery.

It must not own: filesystem deletion of repository contents, remote Git/LSP services,
session transcript persistence formats, provider credentials, or a second panel layout
configuration store.

## 2. Work classification

### Invariants

- The TUI never reads or mutates the local filesystem for repos/directory work; all
  listing, creation, registration and session mutations go through daemon authority.
- Removing a repository never deletes repository files or history; it archives
  sessions with a recoverable cause and preserves pins.
- Pinned sessions remain session-owned and obey every normal session action.
- Remote host deletion never archives or deletes projects, workspaces, sessions or
  pins; host trust remains independent and strict.
- Existing dialog/editor/browser key ownership is not broken by the new global keys.

### Capabilities

- `/repos` panel with Pinned, Repositories and remote-host groups, expandable
  repositories and session rows, keyboard selection, status bubbles and live spinners.
- Pinned-session stacking and 24 labeled quick-switch slots in main Normal mode.
- Session rename inline, delete with confirmation, archive, same-worktree fork,
  new-worktree fork and the three-option new-session box with configurable defaults.
- Repository add via local/remote directory picker from `~/` with directory creation
  and confirmation; repository remove/restore.
- `/repos` and `/ssh` composer commands; Repos in `/panels` with normal docking;
  temporary `[`/`]` panel overrides and `\\` focus view.
- `/ssh` host box with status icons, filtering/navigation, forced connect, add and
  delete; daemon auto-connect with retry/backoff and tombstoned restoration.

### Infrastructure

- Additive storage migrations for pin ordering, archive cause, project removal
  archival state and durable remote hosts (owned by plans RP001 and R003).
- Bounded repos-panel projection/event contract, directory-browse protocol, and
  session activity projection.
- Frontend panel-override/focus-view snapshot state and reusable list/filter/inline
  edit/directory-picker components.
- Remote node invoke/cancel and proxy registry needed to execute remote sessions
  (R005); this roadmap wires the surfaces only after R005 exists.

### Polish

- Status bubble glyph/color accessibility and spinner placement on narrow widths.
- Snapshot/test coverage for hierarchy rendering, hints, empty states and command
  descriptions; documentation and guard updates.

## 3. Non-goals

- A recovery UI for archived sessions or removed repositories (packaging/unpacking
  storage and daemon restore operations are in scope).
- Changing project catalog discovery, provider credentials, or model/auth surfaces.
- Remote worktree/branch creation and remote Git/LSP operations (R006; RP003 supports
  remote root sessions only until that milestone).
- A remote JSON listener, automatic node installation, or multi-principal remote
  access.
- Deleting repository files or worktrees from the repos panel.
- Rewriting existing dialog keymaps or persisted panel layout behavior.
- Live remote acceptance replacing deterministic tests; the LAN host is a manual
  receipt only.

## 4. Current state

At the planning baseline (`d0690908a`, 2026-12-18):

- `crates/codegg-tui` has `SidePanelId`, `PanelSlot`, `SidePanelHost` and
  `HostPanel`; `Session`, `Chat`, `Terminal`, `Help`, `Files`, `Diff` and `Review`
  exist, but no `Repos` panel, no `Repos`/`Ssh` dialog types, and no `/repos` or
  `/ssh` command-catalog entries.
- `PanelSlot` has occupy/restore/release mechanics but no temporary same-edge
  override snapshot or global hide-all focus-view snapshot.
- The main Normal keymap binds bare `\\` to `OpenProjectPicker`; project-picker
  Shift+F/F bindings exist separately. `[`/`] ` are scoped to local dialogs/editor
  prefixes.
- `InputAction`/`TuiMsg` have no pinned-session quick-switch action, and the TUI
  local session status enum only reflects the active session, not per-session panel
  activity.
- The daemon has project/workspace/session tables, `SessionList`, `SessionCreate`,
  `SessionLaunch`, `SessionFork`, `SessionArchive`, `SessionDelete`,
  `SessionRestore`, `SessionRename`, `ProjectRegister/Archive/Restore/Delete`,
  `ManagedWorktreeList` and bounded `GitRead`. It has no pins, archive cause, panel
  projection, project-removal archival operation, or new-session options request.
- `ProjectArchive` changes project lifecycle only; it does not archive sessions.
  Existing `fork_as` names a fork `"{} (fork)"` rather than the required incrementing
  unique title. Existing session delete is soft-delete based; session archive is a
  separate durable column.
- Remote R001/R003a are closed; R002 is conditionally closed. `src/remote` has a
  system-`ssh` launcher, trust store and typed failure taxonomy, but no durable host
  table, no password fallback, no connection supervisor, no remote workspace/project
  registration and no node `invoke`. `codegg node --run`/`--proxy` exist with
  lifecycle methods only.
- `crates/codegg-core/src/workspace.rs` already carries target-qualified workspace
  records and remote `ExecutionContext` roots, but
  `WorkspaceRegistry::get_or_register_remote` remains a refusal stub and
  `ProjectCatalog` has only a placeholder remote locator.
- `CredentialStore` provides encrypted credential-file primitives; there is no SSH
  password credential store or askpass role. The remote-workspace roadmap R003 and
  R005 plans are written alongside this roadmap to close those gaps.

## 5. Target architecture

```text
TUI (projection + input)
  ReposPanel (hosted side panel/dialog)      SshDialog + DirectoryPicker
        |  ReposPanelQuery / ReposPanelAction       | RemoteHost* / Directory*
        v                                           v
Daemon (authority)
  ReposPanelService  --->  Session store / project catalog / workspace registry
   - bounded tree          - archive cause, pins, removal/restore
   - pin stack             - fork naming, launch/create
   - activity projection   - new-session options/defaults
        |                               |
        |                               +--> Remote host supervisor (R003)
        |                                      - durable host table/tombstones
        |                                      - auto-connect backoff, status
        |                                      - workspace registration
        v
  Session runtime / Turn execution --> remote proxy registry (R005)
                                         --> ssh node invoke/cancel on host
```

Daemon storage adds pin order and archive cause columns (RP001) and the durable
`remote_host` table (R003). The panel projection is a bounded snapshot of active
projects/hosts/sessions with live activity state; mutations are explicit requests and
events invalidate the snapshot. TUI holds only view state (collapsed rows, selected
row, filter, inline edit buffer, dialog step) and ephemeral panel-override snapshots.
Remote host transport and tool execution are owned by the remote-workspace subsystem;
RP003 composes its requests into the panel and `/ssh` box.

## 6. Dependency graph

```text
RP001 local repos panel (ADR-0103)
  |
  +--> RP002 panel integration and focus keymaps
  |
  +--> RP003 remote hosts and remote repos integration
             |  hard (interface): remote R003 durable hosts/registration
             |  hard (interface): remote R005 node invoke/cancel + remote session
             |  soft: ADR-0104 password fallback, ADR-0105 host lifecycle
             v
        live remote acceptance (manual receipt)
```

| Edge | Kind | State |
|---|---|---|
| RP001 needs ADR-0103 accepted | hard (decision) | **closed** |
| RP002 needs RP001's panel/command identity | soft/interface | **closed** |
| RP003 needs RP001 and ADR-0103 | hard (interface) | **discharged** (RP001 closed 2026-12-19; ADR-0103 accepted) |
| RP003 needs remote R003 (host table/supervisor/registration) | hard (interface) | **closed 2026-12-19** |
| RP003 needs remote R005 (node invoke/cancel and remote session execution) | hard (interface) | **closed 2026-12-20** |
| RP003 needs ADR-0104 and ADR-0105 | hard (decision) | accepted 2026-12-18 |
| RP001/RP002 need no remote transport | — | available now |

## 7. Milestones

### RP001 — Local repos panel and session organization

Class: capability

Objective: a keyboard-first `/repos` panel over a daemon-owned projection and
organizational service, fully working for local repositories (pins, session actions,
repository add/remove/restore, new-session box, status bubbles and spinners).

Dependencies: ADR-0103 accepted. No remote transport dependency.

Deliverable boundary: daemon storage/projection/mutation requests plus TUI Repos
panel component, new-session box, local directory picker, rename inline edit,
confirmation flows, activity projection and configurable defaults. `/ssh`,
`/panels` docking integration and remote jobs come in later milestones; the panel
structure reserves remote-host groups and the TUI uses daemon RPCs that remote plans
can extend.

User or operator value: a user can manage multiple local repos/sessions from one
left-panel keyboard surface without touching files or losing session organization.

Exit conditions: plan RP001 §13 criteria, including a tui-test receipt proving every
local panel action, new-session defaults/config, remove/re-add restoration, pin
stack/number quick-switch, statuses/spinner, and no TUI-local filesystem access.

Deferred work: remote host sections populated; `[`/`]`/`\\` global panel toggles;
`/ssh`; recovery UI for archives.

Plan: `plans/implementation/repos-panel/001-local-repos-panel.md`

### RP002 — Panel integration and focus-view keymaps

Class: capability

Objective: expose Repos in `/panels` and `/repos`, allow normal `Shift+H/L/J`
docking, and add `[` (left Repos temporary override), `]` (right Session temporary
override) and `\\` (focus view hide/restore all panels).

Dependencies: RP001 (panel identity/dialog type); existing panel host. No remote
dependency.

Deliverable boundary: command catalog/TUI commands, panel selector/manager entries,
ephemeral override/focus snapshots, input bindings and tests/docs. No persisted layout
or settings schema change.

User or operator value: the repos panel is reachable exactly like other panels and
the two most valuable panels have one-key temporary toggles and a clean focus view.

Exit conditions: plan RP002 §13 criteria, including tui-test proof that `[`/`]`
restore prior panel states (including none), `\\` restores all, and existing
dialog/editor `[`/`] ` semantics remain intact.

Deferred work: rebindable global keys, user-configurable panel toggle shortcuts.

Plan: `plans/implementation/repos-panel/002-panel-integration-and-focus-keymaps.md`

### RP003 — Remote hosts and remote repository integration

Class: capability

Objective: wire the durable remote-host lifecycle and node execution into the
`/ssh` box, remote host groups in `/repos`, remote repository add/remove/session
actions and restoration after host delete/re-add.

Dependencies: RP001 (hard), ADR-0104/ADR-0105 accepted, remote-workspace R003
(durable hosts, credential fallback, supervisor, remote registration) and R005
(node invoke/cancel, proxy tools, remote sessions). Remote worktree/branch creation
depends on R006 and is explicitly not part of this milestone.

Deliverable boundary: `/ssh` dialog (status list/filter, connect, add form,
delete), host status projection/events, remote directory picker through node browse
RPC, remote groups in `/repos`, remote project add/remove/restore and remote root
session launch. Node install/cross-compilation for the manual LAN receipt is operator
workflow, not a product bootstrap.

User or operator value: a remote SSH host can be added, trusted, auto-connected,
used to browse/add repositories and run a live agent session against remote files;
deleting and re-adding it restores those repos and sessions.

Exit conditions: plan RP003 §13 criteria, remote R003/R005 closure evidence, and a
manual receipt against `sugarwookie@192.168.182.143` covering add host, trust, remote
repo add, live OpenScale session executing on remote, delete/re-add restoration; local
tui-test covers the UI paths deterministically where the live host is not assumed.

Deferred work: remote managed worktrees/branch selection and remote Git/LSP (R006);
remote PTY (R008); automatic node bootstrap (R004).

Plan: `plans/implementation/repos-panel/003-remote-hosts-and-repos-integration.md`

## 8. Cross-cutting requirements

### Storage and migration

- RP001 adds the next recorded-version migration (expected v106) for pins, archive
  cause and removal state; R003 adds the durable host table (expected v107). Both
  advance `STORAGE_LAYOUT_VERSION` and have reopen/migration tests.
- No secrets in SQLite or protocol events; SSH password secrets live only in the
  dedicated encrypted credential store from ADR-0104.

### Protocol and compatibility

- Additive `CoreRequest`/`CoreResponse`/`CoreEvent`/DTO changes with serde defaults
  for optional fields; existing request meanings are preserved.
- Command catalog descriptions/forms match TUI command specs exactly; no duplicate
  command authority.

### Security and authorization

- New requests are added to the authorization policy and descriptors; remote host
  actions require the local-owner/capability gates and audit with host attribution.
- Directory browsing stays bounded and canonicalizes on the target; no TUI local
  filesystem access; strict host-key policy and CLI-only trust stay in force.
- Password fields are write-only, redacted and never logged; askpass cleanup is
  tested.

### Concurrency, cancellation, and recovery

- Pin/fork naming/remove/restore are transactional and serialized per project/session.
- Panel query/refresh uses request generation fencing and coalescing so stale replies
  cannot overwrite newer state.
- Host connection supervisor uses per-host generations and cancellation; delete/shutdown
  stops transports and retry timers with no orphan processes.
- Archive/remove and active turns resolve live runtime/waiters before hiding a session.

### Observability and audit

- Typed failure codes for host connect/auth/trust/registration; panel errors are
  user-visible toasts/status text and do not leak secrets or raw stderr.
- Activity projection is live memory only and not persisted or placed in audit.

### Performance and resource use

- One bounded panel projection request paints the tree; no N+1 per-project session
  list; refresh is coalesced on invalidations/ticks.
- Directory listing is page/bound limited; host supervisor backs off exponentially and
  does not reconnect per render.

### Documentation and operations

- Update `architecture/tui.md`, `architecture/remote-workspace.md`,
  `architecture/storage-catalog.md`, `architecture/protocol.md`,
  `architecture/project_catalog.md`, `architecture/workspace.md`,
  `architecture/tool.md` (remote tool boundary), `docs/tui.md`, `docs/cli.md` and
  the relevant skills (`tui`, `session-storage`, `config`, `tool-execution`) when
  behavior changes; each edited doc gets a dated `## Source verification` note.
- Update generated assets/manifests only through sanctioned scripts; never weaken
  guards.

## 9. Verification strategy

- **Daemon unit/integration**: pin stack semantics, archive/restore cause filtering,
  project removal/restoration, fork naming concurrency, new-session options/defaults,
  directory browse/mkdir bounds, activity state machine, request authorization and
  audit.
- **Storage/migration/reopen**: migrate a populated prior-version database, apply
  v106/v107, reopen, verify data/indices/foreign keys remain intact.
- **TUI tests**: panel component key handling, status/spinner rendering, inline rename
  and confirmation, new-session box option navigation/filtering/accept, host box list
  actions, panel override/focus snapshots and keymap conflict tests.
- **End-to-end tui-test**: isolated daemon + terminal at normal/narrow widths; drive
  all local repos features and panel toggles; save screenshots and cell dumps under
  `/Users/davidbowman/projects/screenshots/workorder5/receipts/`.
- **Remote deterministic evidence**: fake `ssh`/fake node tests for host supervisor,
  auth fallback, key strictness, invoke/cancel/resume, workspace canonicalization and
  restoration; no skip when ssh/sshd absent in CI (loopback/fake fixture).
- **Manual LAN receipt**: compiled Linux binary + sandbox helper installed on the
  provided host, trust via CLI, live OpenScale session proving remote execution,
  delete/re-add restoration. Cite it as manual only, never as automated CI.

## 10. Risks and decision points

| # | Risk or decision | Disposition |
|---|---|---|
| D1 | Repos panel ownership, pin/archive semantics, fork naming, activity state | ADR-0103 proposed; gates RP001 |
| D2 | Password fallback conflicts with ADR-0073 D5/D6/D7 | ADR-0104 partially supersedes, passwordless first; gates R003/RP003 |
| D3 | Host delete/re-add semantics and auto-connect lifecycle | ADR-0105; gates R003/RP003 |
| D4 | Remote worktree/branch creation needs Git on target | Out of RP003; depends on R006. RP003 supports remote root sessions, documented in UI/plan |
| D5 | Project-removal archive cause collisions with user archive | Explicit archive cause migration and tests; no heuristic |
| D6 | Key conflicts for `\\`, `[`/`] ` and pin symbols | Main Normal-only global bindings; preserve all dialog/editor prefixes; keymap tests/docs |
| D7 | Live OpenScale credential availability / remote binary installation | Operator-provided existing credential and compiled binary; if credential is unavailable, stop and report rather than inventing one |
| D8 | Node PATH discovery on remote host | R003 plan: `codegg` on remote login PATH by default with optional per-host node command for manual installs |

## 11. Completion definition

This roadmap closes when all three milestones have closure records and the following
are demonstrable from repository evidence:

1. `/repos` and `/ssh` commands, panel integration and `[`/`]`/`\\` toggles pass
   tui-test with persisted panel state unchanged by temporary overrides.
2. Local repos/panel operations (pins, hotkeys, rename, delete, archive, forks, new
   session options/defaults, directory add, repository remove/restore, status/spinner)
   work end-to-end.
3. Durable remote hosts auto-connect with backoff, password handling follows
   ADR-0104, delete/re-add restores remote repos/sessions per ADR-0105, and a live
   remote session proves execution on the remote host (manual LAN receipt).
4. All new guards and changed manifests are wired and green; focused tests, migration
   tests, tui-test receipts and `scripts/verify.sh quick` (never `full`) are recorded.
5. Documentation and skills are updated with dated source verification notes.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| RP001 local repos panel | closed | `plans/implementation/repos-panel/001-local-repos-panel.md` | `plans/closure/repos-panel/001-status.md` | — (ADR-0103 accepted; live receipt recorded) |
| RP002 panel integration and focus keymaps | closed | `plans/implementation/repos-panel/002-panel-integration-and-focus-keymaps.md` | `plans/closure/repos-panel/002-status.md` | — (live receipt recorded) |
| RP003 remote hosts and repos integration | closed | `plans/implementation/repos-panel/003-remote-hosts-and-repos-integration.md` | `plans/closure/repos-panel/003-status.md` | — (RP001/RP002 closed; R003 closed 2026-12-19; R005 closed 2026-12-20; ADR-0104/0105 accepted; live receipt recorded) |

## Source verification

2026-12-18: verified against the repository tree at `d0690908a` (panel, input,
dialog-map, session/project/storage/remote modules and planning templates) and the
workorder-5 requirements; migration numbers and module names are baseline references
to re-check at implementation start.

2026-12-19: RP001 marked closed against implementation commits `73edb1fed`,
`47338de24` and `eee7b3c10`, closure record
`plans/closure/repos-panel/001-status.md`, and the live receipt at
`/Users/davidbowman/projects/screenshots/workorder5/receipts/rp001-local-repos-panel/`;
RP002 dependency discharged (ready for handoff); RP003 remains blocked on remote
R003/R005 closure.

2026-12-19: RP002 marked closed at implementation commit `4b882acb6`, closure
record `plans/closure/repos-panel/002-status.md`, and the live receipt at
`/Users/davidbowman/projects/screenshots/workorder5/receipts/rp002-panel-integration/`
(26 text captures and 26 PNG screenshots; driver exit 0); RP003 remains blocked on
remote R003/R005 closure.

2026-12-20: RP003 dependency discharged: remote R005 closed at
`plans/closure/remote-workspace/R005-status.md` (deterministic contract; live LAN receipt
carried to RP003) and R003 closed 2026-12-19; RP003 is ready for handoff.

2026-12-20: RP003 marked closed at implementation commits `27c3dbd84` (WP-A),
`48cfa2eb9` (WP-B), `98d2e3ea3`, `8d1d29b52` and `ad595b9ff` (live-validation fixes) with
closure record `plans/closure/repos-panel/003-status.md`. WP-A/WP-B tui-test receipts and
the manual live receipt
`/Users/davidbowman/projects/screenshots/workorder5/receipts/rp003-live/` (deadpool trust,
`/ssh` add/connect, `/repos` remote repository, OpenScale remote-root session, delete/re-add
restoration) are recorded; `scripts/verify.sh quick` passed. All three milestones
(RP001–RP003) are closed, so the roadmap completion definition in §11 is met and the
roadmap status is closed. No push; `scripts/verify.sh full` not run.
