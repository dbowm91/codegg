# Command Surface: Projects and Worktree Corrective Addendum

Status: proposed

Long-term references:

- `plans/000-long-term-specification.md#9-project-repository-workspace-and-worktree-model`
- `plans/000-long-term-specification.md#10-project-catalog-and-discovery`
- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/001-terminology-and-domain-model.md#5-project-and-source-control-terms`

Related ADRs:

- `plans/adrs/ADR-0033-directory-tied-project-identity-and-client-working-directory.md`
- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md`
- `plans/adrs/ADR-0077-command-form-argument-sources.md` — **proposed 2026-12-01; not accepted. Required before M004 handoff.**

Supersedes, in the narrow parts named here:

- `plans/implementation/tui-workspace-central-surface-corrective/005-worktree-navigates-to-workspace.md` — `/worktree` is no longer a deep link into the project surface.
- `plans/subsystems/command-hierarchy-and-completion-roadmap.md` §M005's disposition of `models_refresh`: it was recorded as an allowlisted survivor rather than a fold; that disposition is reversed for this one pair.

## 1. Purpose and ownership boundary

This line owns the **user-facing spelling and behaviour of three commands** and the composer contract they depend on:

1. `/models` — with `/models-refresh` folded into it as `/models refresh`.
2. `/projects` — the project-management surface that is spelled `/workspace` today. `/workspace` retires.
3. `/worktree` — a worktree manager for the current project, with its own use, replacing today's deep link.

It also owns **the composer's Enter contract for an exact command name**, because both a renamed tree and a live worktree list depend on it: today an exact name that prefixes another name cannot be run at all (M001).

It does not own the project catalog, the durable worktree store, the scheduler, the writer fence, the checkout mediation authority, or the daemon's worktree lifecycle. Every operation is composed from requests the daemon already has.

## 2. Work classification

### Invariants

- One catalog, one frontend set (ADR-0052). The daemon catalog and the TUI rows move together or the guard fails.
- A retired spelling resolves to nothing and is recorded in `docs/command-retirements.toml`; it is never kept alive as an alias.
- Enter on a name that exactly matches a command runs that command. Ambiguity may be shown, but it may not swallow the keypress.
- A destructive worktree action is lease-checked and refuses the worktree the caller is standing on.

### Capabilities

- `/models refresh` as a form of `/models`.
- `/projects` as the project surface, `/workspace` retired.
- `/worktree` picker: list the current project's worktrees, switch between them, create one, delete one.

### Infrastructure

- A declared argument source on a catalog form, so the composer can list live values (worktree names) beneath a level without the catalog holding dynamic data.

### Polish

- User-facing vocabulary: the route title, leave notices, catalog descriptions, `architecture/tui.md`, `docs/tui.md`, the help overlay and `CHANGELOG.md`.

## 3. Non-goals

- Renaming the domain words. `WorkspaceId`, `workspace_root`, `workspace_view` and the workspace table stay: `plans/001` defines a workspace as one checkout on one node, and that meaning is load-bearing in execution context, sandboxing and the writer permit. This line renames a **command**, not the domain.
- A new `CoreRequest` family. `ManagedWorktreeList`, `ManagedWorktreeGet`, `ManagedWorktreeCleanup`, `ManagedWorktreeArchive` and `SessionLaunch` with `NewManagedCheckout` / `ExistingManagedWorktree` already express list, create, switch and delete.
- Moving the project surface to a different view. `/projects` opens what `/workspace` opens today.
- Changing the project picker, the sidebar, or Tab's project switching.
- Remote worktrees, worktree archiving and remote-node placement.
- Reopening the archive/destroy lifecycle for projects.

## 4. Current state

Evidence from this tree, no fragile line numbers:

- The catalog holds **90 identities at version 14**. `/workspace` and `/worktree` are separate frontend-effect identities with one bare form each. `/models` is a frontend-effect identity whose row opens the model dialog; `/models-refresh` is a **separate** daemon-effect identity, recorded in `docs/command-hyphen-allowlist.toml` as a deliberate sibling with the reason that refreshing is not a form of selecting.
- Dispatch: `/workspace` calls `open_workspace_dashboard`; `/worktree` calls the same dashboard through `open_workspace_dashboard_inner` **plus** `begin_selector(selector)`. Driven live under `tui-test`, the two bare forms paint an identical surface, and `/worktree <selector>` is the only difference — which is why they read as one command.
- The model dialog is reached by `CommandAction::Dialog(Dialog::Model)`; `/models-refresh` dispatches a `ModelsRefresh` request and clears the composer.
- **The composer cannot run some exact names.** `handle_slash_enter` returns without completing or dispatching when the typed filter is non-empty and more than one candidate matches. Because `/models` is a proper prefix of `/models-refresh`, `/models` yields two candidates and Enter is discarded; the popup stays open, so a second Enter does the same thing. The same guard blocks `/agent`, `/connect`, `/stop`, `/task` and `/test`. The guard arrived with the command-tree completion change of 2026-11-28; the code before it completed the text and closed the popup, so a second Enter ran the command.
- Bare forms that require an argument print `accepted args: <hint>` but return **before** clearing completions, so the popup stays over the composer.
- The worktree machinery is already daemon-owned: `ManagedWorktreeList { workspace_id, repository_id, run_id, include_removed }`, `ManagedWorktreeGet`, `ManagedWorktreeCleanup { worktree_id, lease_generation }`, `ManagedWorktreeArchive`, `SessionLaunchPlacementDto::NewManagedCheckout { base_ref, target_branch }` and `ExistingManagedWorktree { worktree_id }`, with `Capability::WorktreeCreate` already declared.
- The project dashboard already loads a project's worktrees and branches (`WorkspaceWorktreesLoaded`, `WorkspaceBranchesLoaded`), so the picker reuses a loader rather than adding a second list.

## 5. Target architecture

- **`/projects`** manages projects: the tree, project lifecycle, team membership, new sessions. This is today's `/workspace` surface under the name `plans/001` §5 sanctions and `plans/000` §9 requires ("workspace MUST no longer stand in for the logical project").
- **`/worktree`** manages worktrees of the **current project**:
  - `/worktree` (bare) opens a picker box listing that project's worktrees with switch, new and delete.
  - `/worktree ` (trailing space) lists `new` **plus one row per worktree of the current project**, so a name is one selection away.
  - `/worktree new` creates a worktree with a generated name and switches to it.
  - `/worktree new <name>` does the same with the given name.
  - `/worktree <name>` switches to that worktree.
- The catalog stays plain static data: a form declares an **argument source** (`WorktreeNames`), and the frontend supplies the values at render time. That declaration is the subject of ADR-0077.
- Switch is a launch (`SessionLaunch` + `ExistingManagedWorktree`); create is `SessionLaunch` + `NewManagedCheckout`; delete is `ManagedWorktreeCleanup` with the observed lease generation. No new protocol.

## 6. Dependency graph

| Milestone | Depends on | Kind |
|---|---|---|
| M001 composer Enter contract | nothing | none |
| M002 `/models refresh` | nothing hard | interface: shares the composer with M001 |
| M003 `/projects` rename | nothing hard | interface: must land before M004 |
| M004 worktree picker and switching | **M001**, **M003**, **ADR-0077 accepted** | hard |
| M005 `/worktree new [name]` | M004 | hard |
| M006 delete from the picker | M004, writer-disposition review | hard |

M001 and M003 are independent and may land in either order. M002 is independent of both but touches the same catalog version, so it must not be in flight with M003.

## 7. Milestones

### M001 — the composer's Enter contract (invariant)

Objective: an exact command name runs, whatever else shares its prefix; a hint leaves a usable composer.
Dependencies: none. Deliverable boundary: `crates/codegg-tui/src/app/mod.rs` resolver and its tests; no catalog change.
Exit: the six blocked names run from the composer; a partial filter still narrows; the `accepted args:` path closes the popup; regression tests name both directions.

### M002 — `/models-refresh` becomes `/models refresh` (capability)

Objective: one command, two forms; the hyphenated spelling retires.
Dependencies: none hard. Deliverable boundary: catalog v15, daemon effect key, TUI rows, retirement and allowlist manifests, route tests.
Exit: `/models refresh` refreshes; `/models-refresh` resolves to nothing; `/models` remains runnable by its bare name.

### M003 — `/workspace` becomes `/projects` (capability)

Objective: the project surface carries the project name; the workspace spelling retires.
Dependencies: none hard; must precede M004. Deliverable boundary: catalog identity rename, TUI row and arm, route vocabulary, docs, retirement record.
Exit: `/projects` opens the dashboard; `/workspace` resolves to nothing; the header and notices say projects.

### M004 — the worktree picker and switching (capability, largest)

Objective: bare `/worktree` is a worktree manager for the current project, and `/worktree ` offers `new` plus every worktree name.
Dependencies: M001, M003, ADR-0077. Deliverable boundary: catalog argument source, resolver fallback, picker dialog, switch launch, docs.
Exit: the box lists, filters, and switches; `/worktree <name>` switches; an unknown name is a typed notice; no deep link remains.

### M005 — `/worktree new [name]` (capability)

Objective: create and switch in one step, with a generated name when none is given.
Dependencies: M004. Deliverable boundary: the `new` form, the name generator, collision and refusal handling.
Exit: `/worktree new` creates and switches with a generated name; `/worktree new <name>` honours the name; a collision is a typed refusal.

### M006 — delete from the picker (capability + security)

Objective: delete a worktree the caller is not standing on, under the lease the daemon already records.
Dependencies: M004; writer-disposition review. Deliverable boundary: cleanup request wiring, confirmation, refusals, disposition record.
Exit: delete removes and audits; the current worktree and a live-lease worktree are refused; a stale lease generation is refused.

## 8. Cross-cutting requirements

- **Catalog version**: one bump per landed milestone (14 → 15 → 16 → 17 → 18), so a pinned frontend is refused rather than spelling an identity that moved.
- **Manifests**: `docs/command-retirements.toml` gains `/models-refresh` and `/workspace`; `docs/command-hyphen-allowlist.toml` loses the `models_refresh` row in the same change that retires the name; `docs/command-surface-exemptions.toml` must not gain a stale row.
- **Guards**: `check_command_catalog_ownership.py` (one set, retiree resolution, hyphen allowlist), `check_frontend_action_set.py`, `check_test_filter_execution.py` if a suite name changes, `check_writer_disposition.py` for M006.
- **Docs move with the behaviour**, in the same change: `architecture/tui.md` (the route and its opener), `docs/tui.md`, the help overlay, `CHANGELOG.md`.
- **Comment budget**: `docs/comment-budget.toml` is re-banked only if Rust ratios move; markdown is not covered.

## 9. Verification strategy

- Resolver and catalog: `cargo test -p codegg-tui -- command_route`, `cargo test -p codegg-core -- command_catalog command_tree`.
- Surfaces: the `tui_render` family members for the renamed route and the new picker.
- Guards: every guard named in §8, focused, plus `scripts/verify.sh quick`.
- Live: a `tui-test` receipt per milestone, in an isolated `HOME` / `CODEGG_DATA_HOME` / `CODEGG_DAEMON_HOME`, 150x45. The 2026-12-01 audit recorded for M001 and M003 is the model: text evidence per command, not a claim.

## 10. Risks and decision points

- **D1 switching semantics.** Recommended: switch = launch a session on the target worktree through `SessionLaunch` + `ExistingManagedWorktree`. The alternative — retargeting the current session's workspace — has no request, crosses the writer fence and the run store, and is a separate decision. Stop if the owner requires the second.
- **D2 how worktree names become rows.** Recommended: a declared argument source on the form, values supplied by the frontend (ADR-0077). The alternative is a visible `select` subcommand, which the requested UX does not show.
- **D3 what `/projects` keeps.** Recommended: project lifecycle, membership, sessions; worktree management leaves it. Until M004 lands, `/projects` keeps today's worktree sections so nothing regresses in between.
- **D4 delete means cleanup.** Recommended: `ManagedWorktreeCleanup` under the observed lease generation, with confirmation; `ManagedWorktreeArchive` stays a separate, non-destructive action and is out of scope.
- **D5 generated names.** Recommended: reuse the daemon's deterministic managed-checkout branch minting rather than inventing a second generator in the frontend.
- **Risk**: the ownership guard compares descriptions exactly, so a catalog description edit and the TUI row must land together.
- **Risk**: desktop parity. The catalog is a cross-frontend contract; a form-argument source is a schema change and ADR-0077 must say what a desktop that ignores it renders.

## 11. Completion definition

All six milestones closed with closure records; `/models refresh`, `/projects`, `/worktree`, `/worktree new [name]` and `/worktree <name>` all run from the composer; `/models-refresh` and `/workspace` resolve to nothing; every guard green; hosted CI green for the final head, or a recorded lane failure that predates the line.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 composer Enter contract | ready | `plans/implementation/command-surface-projects-and-worktree-corrective/001-composer-enter-contract.md` | — | — |
| M002 `/models refresh` | ready | `.../002-models-refresh-form-fold.md` | — | — |
| M003 `/projects` | ready | `.../003-projects-command-rename.md` | — | — |
| M004 worktree picker | blocked | `.../004-worktree-picker-and-switching.md` | — | M001, M003, ADR-0077 |
| M005 `/worktree new` | blocked | `.../005-worktree-creation.md` | — | M004 |
| M006 worktree delete | blocked | `.../006-worktree-deletion.md` | — | M004, disposition review |
