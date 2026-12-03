# Command Surface Projects and Worktree Corrective Milestone 003 — /workspace Becomes /projects

Status: ready

Repository baseline: `524bccff8` (`feat/auto-20261128-eff72923` — see §16; the only untracked paths at plan time are this line's own planning documents)

Source roadmap:

- `plans/subsystems/command-surface-projects-and-worktree-corrective-addendum.md#7-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#10-project-catalog-and-discovery`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Applicable ADRs:

- `plans/adrs/ADR-0033-directory-tied-project-identity-and-client-working-directory.md`
- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md`

Primary class: capability (with a polish component in the route's vocabulary)

Owner decision this plan implements: **rename the command, retire `/workspace`, and keep `workspace` out of the user-facing command surface** (2026-12-01). `/projects` is more commonly used in other coding harnesses, and `workspace` and `worktree` sound too similar to sit beside each other as two commands.

## 1. Objective

The project-management surface is spelled `/projects`; `/workspace` resolves to nothing.

## 2. Why this milestone is ready

Depends on nothing hard, and must precede M004. The catalog rename is sanctioned by the canonical documents rather than invented here: `plans/001` §5 defines a **project** as the durable collaboration, authorization, audit and scheduling boundary and says *do not use `project` to mean the current directory*, while `plans/000` §9 states that `workspace` **must no longer stand in for the logical project** — which is exactly what the current command name does.

The rename has no collision: no catalog identity named `/project` or `/projects` exists.

## 3. Current implementation evidence

- `command_id: "workspace"`, `name: "/workspace"`, `aliases: &[]`, description `Global Workspace dashboard: every authorized project with running, future, and attention state (hotkey Ctrl+O / W)`, `category: System`, `domain: CommandDomain::Project`, `kind: FrontendEffect`, one bare form.
- `crates/codegg-tui/src/commands/workspace_dashboard.rs:990` holds `dispatch_workspace(app: &mut App)`; `:994` holds `dispatch_worktree(app: &mut App, selector: &str)`.
- The description already says *every authorized project* — the surface is a project surface under a workspace name, which is why the rename is a spelling correction rather than a behaviour change.
- `architecture/tui.md:3337` (`/workspace` is a **route-owned whole view**), `:5812-5813` and `:5828` (`Opened by /workspace and the configurable hotkey`) name it as the opener of the whole view.
- **The live command-string sites, verified by reading each hit** (the list a rename must not guess at):
  - `crates/codegg-tui/src/command.rs:641` — the composer row itself, `Command::new("/workspace", CommandCategory::System, CommandAction::Builtin(BuiltinSlashAction::Workspace))`.
  - `crates/codegg-tui/src/app/render.rs:1122` and `:1670` — the identical user-facing string `Workspace closed — /workspace to open`.
  - `crates/codegg-tui/src/commands/workspace_dashboard.rs:58` — `Workspace view is not open; open /workspace first`.
  - `crates/codegg-tui/src/app/state/file_tree.rs:1316` — a doc comment naming `/workspace`.
  - **Registration and convergence assertions that name the spelling**: `crates/codegg-tui/src/command.rs:1465` (`/workspace is the only project surface`), `:1469`, `:1470`, `:1476`, and `crates/codegg-tui/src/app/mod.rs:16644`, `:16651`, `:16660`, `:16661`, `:16664`, `:16676`, `:16680`, `:16699`, `:16703`, `:16717`, `:16721` — a test block that asserts `/workspace` is registered, opens and mounts the dashboard, and that `Ctrl+O` and `Shift+W` reach the same surface.
- **Sites that are the same text and must NOT move.** These are filesystem paths and fixture roots, not the command: `crates/codegg-tui/src/components/dialogs/security_review.rs:764`, `crates/codegg-tui/tests/tui_render/invariants/fixtures.rs:601`, `:775`, `:806`, and `src/test_runner/index.rs:476`, `:823`, `report.rs:228`, `projection.rs:365`, `:608`. A blind global replace corrupts them, and a test fixture whose root becomes `/projects` is a broken fixture, not a rename.
- **The sweep is part of the milestone, not an assumption.** Every remaining hit is classified before it is touched: a hit inside a user-facing string, a command-bearing doc or a registration assertion **moves**; a hit that is a path segment, a fixture root, an identifier fragment (`workspace_root`, `WorkspaceId`, `Route::Workspace`, `plans/**/workspace-*` filenames), or a historical planning, closure or research record **does not**. Run `grep -rnE '(^|[^[:alnum:]_/.-])/workspace([^[:alnum:]_/-]|$)'` over the tree, excluding `target/`, `plans/closure/`, `plans/archive/` and `research/`, and record the disposition of each file it returns.
- `catalog_version()` is 14 at this baseline.

## 4. Invariants that must not regress

- **The rename is a command, not a domain.** `WorkspaceId`, `workspace_root`, `workspace_view`, `Route::Workspace`, `app/state/workspace_dashboard.rs`, `SidePanelId::Workspace` and the workspace table all stay. `plans/001` §5 defines a workspace as *one concrete checkout on one node*, and that meaning is load-bearing in execution context, sandboxing and the writer permit. Re-glossing it here would be a domain change this line does not own.
- A retired spelling resolves to nothing and is never kept as an alias.
- One catalog, one frontend set (ADR-0052): the daemon catalog and the TUI row move together, with descriptions **identical strings** or the ownership guard fails.
- The surface itself does not move: `/projects` opens what `/workspace` opens, in the same route, at the same hotkey, with the same sections.
- `dispatch_worktree`'s current behaviour is untouched here; M004 owns it.

## 5. Scope

### In scope

The identity rename and its name; the retirement; the TUI dispatch symbol; the route's user-facing vocabulary (title, header, notices); the catalog version; the documentation that names the command as the opener.

### Explicitly out of scope

Renaming modules, types, storage tables, the `Route` enum or the panel id; moving the surface to a different view; changing the project picker, the sidebar, or Tab's project switching; the archive/destroy lifecycle; `/worktree` (M004); making worktree management leave this surface (M004, decision D3).

## 6. Required production changes

### Core/domain

`crates/codegg-core/src/command_catalog.rs`: `command_id: "workspace"` → `"projects"`, `name: "/workspace"` → `"/projects"`, and a description that says projects rather than a Workspace dashboard. The `domain: CommandDomain::Project` already agrees with the new name. Bump `catalog_version()` by one and update its pinning test with the previous value recorded in place.

### Frontend or operator surface

`crates/codegg-tui/src/commands/workspace_dashboard.rs`: `dispatch_workspace` → `dispatch_projects` (the module keeps its name, since it renders the workspace view, which shows projects). The TUI's catalog row and its `BuiltinSlashAction`/`CommandAction` arm, the description string identical to the catalog's. The route's title and its leave notices say projects.

### Protocol, DTOs, storage and migrations

None. The surface is a frontend route.

### Runtime and concurrency

None. No generation, waiter or cancellation path changes.

### Security and authorization

None. `kind` stays `FrontendEffect` with no capability, as today; the daemon still authorizes every effect the surface triggers.

### Documentation and static guards

`docs/command-retirements.toml` gains `/workspace` with the retiring milestone; `docs/command-surface-exemptions.toml` must not gain a row; the ownership guard must be green with the retirement and with no alias.

The two live user-facing strings in `app/render.rs` and the one in `commands/workspace_dashboard.rs` move with the command, and so do the registration assertions in `command.rs` and `app/mod.rs` — an assertion still naming `/workspace` after the rename is a failing test that must be **corrected**, not deleted, since what it protects (the command, the hotkey and the surface are one arrival) still holds under the new name. `.opencode/skills/tui/SKILL.md` is a first-party skill guide and is checked by `check_first_party_skills.py`; if it names the spelling, it moves too.

## 7. Ordered work packages

### Work package A — the catalog identity

Rename the identity and its name, update the description, bump the version. Acceptance: 89 identities remain (a rename is not a delete — the count is unchanged by the rename itself and moves only with M002's fold), `/projects` resolves exactly, `/workspace` resolves to nothing.

### Work package B — the frontend row and dispatch

Acceptance: `/projects` opens the dashboard from the composer, and the description matches the catalog exactly.

### Work package C — the route's vocabulary

Acceptance: the route's title, header and leave notices say projects; no user-visible string calls this surface a workspace; internal identifiers are unchanged.

### Work package D — the retirement record and the docs

Acceptance: the retirement row exists, `architecture/tui.md`'s opener sites name `/projects`, `docs/tui.md`, the help overlay and `CHANGELOG.md` agree, and both guards are green.

### Work package E — the live receipt

Acceptance: `/projects` opens the surface in an isolated environment at 150x45, `/workspace` does nothing, and the text evidence is recorded.

## 8. Failure, cancellation, restart, and contention semantics

Unchanged. The route's own cancellation and generation guards are untouched by a rename.

## 9. Compatibility and migration

The catalog version bumps by one, which is how a pinned frontend is refused rather than left spelling a retired identity. No storage, no wire, no migration.

**Version serialisation.** This milestone and M002 both bump the same version from the same base and must not be in flight together. This plan was written against version 14, so the landed value is 15 if it goes first and 16 if M002 went first; the plan requires the bump, not a literal number.

## 10. Required tests

- Catalog: `/projects` resolves exactly; no descriptor is named `workspace`; the description is the intended string.
- Retirement: `/workspace` yields no exact resolution.
- Route: `/projects` dispatches the dashboard action.
- Version pin updated with the previous value recorded.
- A guard assertion that no alias revives `/workspace`.
- The convergence assertions carry over: `/projects`, `Ctrl+O` and `Shift+W` still reach one surface, and the test that proves it names the new spelling.
- No fixture root moved: the `PathBuf::from("/workspace")` sites in `security_review.rs`, `tests/tui_render/invariants/fixtures.rs` and `src/test_runner/` are byte-identical after the change, which is the assertion that the sweep was classified rather than blind.

## 11. Required verification commands

```bash
cargo test -p codegg-core -- command_catalog command_tree
cargo test -p codegg-tui --lib -- command_route
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_frontend_action_set.py
cargo fmt && git diff --check
scripts/verify.sh scoped
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/tui.md` at the three opener sites (§3), `docs/tui.md`, `architecture/command.md`, `docs/embedding.md`, `crates/codegg-sdk/README.md` and `.opencode/skills/tui/SKILL.md` where they name the command, the help overlay, and `CHANGELOG.md` — in the same change as the behaviour, which is the rule this repository applies to a user-visible rename. Historical planning records that name `/workspace` (the `tui-workspace-central-surface-corrective` line and the closure records) are **not** rewritten; they are history.

## 13. Acceptance criteria

`/projects` opens the dashboard; `/workspace` resolves to nothing; no alias keeps it alive; the header and notices say projects; internal workspace identifiers are untouched; the catalog version is bumped; every guard green.

**One honest limit.** `/projects` becoming reachable *from the composer* is M001's job. If this milestone lands before M001, the route is proved at the dispatch layer and the live receipt uses the same reachability the audit used (`/projects` is not prefix-blocked, so it is expected to be drivable directly — the receipt must show that, not assume it).

## 14. Stop conditions

Stop and report rather than improvise when:

- a second identity or an alias already claims `/projects` at handoff;
- the rename cannot be completed without touching a storage table, a protocol field, or the `Route` enum — that would be the domain change §4 forbids;
- `open_workspace_dashboard_inner`'s call from `dispatch_worktree` has to change to keep the tree compiling, because M004 owns that call and the two milestones must not both move it.

## 15. Closure evidence required

- The catalog test, the retirement test, the route test, guard receipts and the live receipt, with exact commands.
- The list of documentation sites moved, and the statement that no internal workspace identifier moved.
- Closure record at `plans/closure/command-surface-projects-and-worktree-corrective/003-status.md`.

## 16. Handoff notes

- Baseline commit `524bccff8` on branch `feat/auto-20261128-eff72923`; re-verify at handoff rather than trusting this line.
- M004 depends on this milestone: the worktree picker lists worktrees *of the current project*, and it replaces the deep link into this surface.
- Decision D3 applies across the boundary: until M004 ships, `/projects` keeps today's worktree sections so nothing regresses in between.
- No code was changed while writing this plan.
