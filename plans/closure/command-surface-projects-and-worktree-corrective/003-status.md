# M003 — `/workspace` renamed to `/projects`: implemented, awaiting owner acceptance

Status: **implemented — awaiting owner acceptance.** Branch `feat/auto-20261128-eff72923`,
commit `a07a6acbc`. Not self-closed.

## Requirement-to-evidence matrix

- **The command surface says `/projects`; the domain keeps its name.** Catalog
  `command_id`/`name` became `projects`/`/projects` with description "Global project
  dashboard: every authorized project with running, future, and attention state
  (hotkey Ctrl+O / W)"; version 15 → 16 with the pin test updated. The retired spelling
  is **not** an alias: `/workspace` is recorded in `docs/command-retirements.toml` under
  M003, so a stale habit fails loudly.
- **Rename scope is the command surface only.** `WorkspaceId`, `workspace_root`,
  `Route::Workspace`, `SidePanelId::Workspace`, `workspace_view`, the module names and
  the workspace table are untouched, because they name the view or the domain rather
  than the command. The `BuiltinSlashAction::Workspace` variant became `Projects` and
  `dispatch_workspace` became `dispatch_projects`, because those are the command's own
  identifiers.
- **Every surface that names the command agrees.** Catalog;
  `crates/codegg-core/src/frontend_action.rs`'s declared form tuple
  `("workspace","")` → `("projects","")` (the second guard failure this milestone
  surfaced); the TUI row and its variant; two user-facing strings in `app/render.rs`
  ("Workspace closed — /projects to open") and one in `workspace_dashboard.rs`
  ("open /projects first"); `architecture/tui.md`, `architecture/collaboration.md`,
  `architecture/work_orders.md`, `architecture/command.md`, `docs/tui.md`,
  `.opencode/skills/tui/SKILL.md`, `docs/command-retirements.toml`, `CHANGELOG.md`.
- **The retirement assertion was rewritten, not deleted.**
  `duplicate_project_commands_are_gone` now asserts the removed set `/workspace`,
  `/project`, `/workspaces` and the survivor `/projects`, which is the assertion that
  actually states the outcome.

## Fixture roots left byte-identical

`PathBuf::from("/workspace")` and its JSON siblings in `security_review.rs`,
`tui_render/invariants/fixtures.rs`, `src/test_runner/*`, the `egglsp` cache tests,
`codegg-sandbox`, `codegg-sdk`, `docs/embedding.md`, `architecture/server.md`'s HTTP
tree and `checkout_mediation.rs`'s `POST /workspace` are **filesystem paths and route
paths**, not command spellings. A boundary-anchored sweep confirmed no other
command-spelling occurrence survives.

## Commands run

```
cargo test -p codegg-core --lib -- command_catalog command_tree  # passed
cargo test -p codegg-tui --lib                                  # 3354 passed, 1 ignored
cargo test -p codegg-tui --test tui_render -- workspace          # 19 passed
python3 scripts/check_command_catalog_ownership.py               # clean
python3 scripts/check_frontend_action_set.py                     # clean
python3 scripts/check_first_party_skills.py                      # pass
cargo fmt --all && git diff --check                             # clean
```
