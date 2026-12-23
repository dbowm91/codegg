# Command Surface and Dialog Management M004 — Closure Status

Status: closed

Source implementation plan: `plans/implementation/command-surface-and-dialog-management-corrective/004-agents-management-surface.md`
Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7 M004
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. Executive finding

Bare `/agents` now opens the **management panel**, and the selector that used to
stand between the owner and that panel is deleted rather than hidden. An agent can
be added, edited, moved between three scopes, disabled, re-enabled, restored and
deleted from one key map; a disabled default is **retained and visible** instead of
disappearing, which is what made it unmanageable.

Three scopes exist and the UI names which one a write lands in:

| Scope | `DocumentScope` | Location |
|---|---|---|
| worktree | `Workspace` | `<checkout>/.codegg/agents/<name>.toml` |
| project | `ProjectAgent` | `<project primary checkout>/.codegg/agents/<name>.toml` |
| global | `GlobalAgent` | `~/.config/codegg/agents/<name>.toml` |

`ProjectAgent` is a **new authority**, not a relaxed workspace scope:
`src/core/project_agent_authority.rs` owns a per-project write gate, a name rule
bounded at 64 characters, symlink refusal and its own root resolution, and it
refuses rather than guessing when the session cannot name the project primary
checkout.

**Two defects were found by the live receipts and fixed in this line**, not by the
unit tests that were already green:

1. **The panel published no key map.** `SidePanelHost::composer_hints` routed
   Session, Chat, Terminal and Help, then searched the *hosted* boxes — and an
   Agents panel is `is_bespoke`, so the row was always `None` and the panel's own
   `composer_hints` was unreachable. `j` moved the cursor and the footer was empty:
   a surface with eight verbs advertised none of them. Fixed with the missing arm
   (`crates/codegg-tui/src/panels/mod.rs`). The panel-level test
   `the_footer_names_the_keys_that_are_dispatched` could not see it because it calls
   the panel directly, so the regression test is host-level:
   `a_focused_agents_panel_publishes_its_key_map`.
2. **A create left the file attached to the daemon, so the panel could not remove
   what it wrote.** `DocumentCreate` attaches by design (the editor's new-file flow
   wants the buffer); the panel writes a `disable = true` override it never edits,
   and its own `d`-to-re-enable was then refused with "this global agent is open in
   the editor". The toast claimed the override was removed and the file was still
   there. Fixed by releasing the attachment in `create_file_in` and `move_file_in`
   (`TuiDocumentSession::close`); regression test
   `a_completed_agent_delete_refreshes_the_panel_rows` fails without the wiring.

A third fix followed from the same receipt: the panel rows are a snapshot, so a
completed write refreshed the session roster but not the panel. `reload_agents_rows`
makes both projections of one registry move together, which is why `d` then `d` now
shows `disabled` appearing and disappearing without a restart.

**A fourth defect was found by the full verification sweep rather than by a receipt,
and it was introduced by this line.** Deleting `AgentRegistry::list()` left
`src/agent/asset_snapshot_builder.rs` calling `list_selectable()`, which is not the
faithful replacement: it drops every subagent and every agent marked `hidden` from the
map **the model** is told about. `changed_agent_file_changes_only_expected_fingerprint`
was the test that noticed. The correct set is `list_managed()` minus `disabled` — a
subagent is spawned through `task` and a hidden agent is hidden from pickers only, so
both are part of the model's environment, and the snapshot fingerprint covers that same
map: a narrower projection would have been invisible to every other test in the line.
The regression test is `the_snapshot_roster_carries_subagents_and_hidden_agents`; with
`list_selectable()` the roster comes back
`["general", "plan", "quiet", "research", "security-review"]` with `spawner` missing.
`architecture/agent.md` had stated the rule in a way that conflated three surfaces —
the `task` schema's spawnable set, the system prompt's spawnable roster, and the asset
snapshot's enabled set — and it now names all three separately.

## 2. Requirement-to-evidence matrix

| Criterion | Evidence | Result |
|---|---|---|
| Bare `/agents` opens the management panel and changes no active agent | `commands/agents.rs` → `open_agents_panel`; `crates/codegg-tui/src/commands/panels.rs` | met |
| The selector is deleted, with its plumbing | `components/dialogs/agent.rs` gone; `TuiMsg::SelectAgent` and `FrontendAction::SelectAgent` gone; `Dialog::Agent` → `Dialog::AgentsInfo` keeps the text report | met |
| One key map: `a` `e`/`Enter` `d` `r` `s` `j`/`k`/`g`/`G` | `crates/codegg-tui/src/panels/agents.rs` (`AgentSelection::{Edit, Delete, Restore, New, Scope}`, `can()`) | met |
| `d` is armed and its second press has three outcomes | `delete_is_armed_so_one_d_never_removes_anything`; live: `receipts/m004-agents-disabled.svg` | met |
| A disabled default is visible and re-enabled with the same key | live: `receipts/m004-agents-disabled.svg` → `receipts/m004-agents-reenabled.svg`, no restart between them | met |
| `r` restores only when the stack holds more than the built-in | `restore_is_offered_exactly_when_the_stack_has_more_than_the_built_in` | met |
| The three scopes are reachable and the UI says which one a write lands in | `the_scope_question_defaults_to_project_and_refuses_what_is_unreachable`; live: `receipts/m004-agents-scope-question.svg` | met |
| A scope move creates first, then deletes, and both paths move | `create_file_in` then `delete_file_in`; live: `receipts/m004-agents-scope-move.svg` → `receipts/m004-agents-scope-moved.svg` (`reviewer.toml` moved from the checkout to the global root, badge `worktree` → `global`) | met |
| The panel publishes its key map | `a_focused_agents_panel_publishes_its_key_map` (host-level); live footer `⇧Q leave · jk move · g/G ends · a new · e edit · d delete · s scope` | met |
| A write refreshes the rows | `a_completed_agent_delete_refreshes_the_panel_rows` | met |
| A template round-trips through the loader | `the_template_round_trips_through_the_loader`, `the_template_carries_every_axis_it_declares`, `the_template_declares_every_key_the_file_schema_accepts` | met |
| The project root is refused, never guessed | `unavailable()` in `commands/agent_editor.rs`; live: `project — the project's primary checkout is not known in …` | met |

## 3. Deviations from the plan

Recorded in the plan itself as §17, not contradicted silently:

1. **`Esc` closes the scope question, not the panel.** `AGENTS.md` owns the key
   map and `Shift+Q` is the panel exit; two owners for one key is the defect this
   line exists to remove. Live: the question closes and the footer stays.
2. **The template omits `capability` and `tools`.** The loader's schema reads
   neither, so a line carrying them would be silently ignored.
3. **The project root is refused when the session cannot name it.** A fresh session
   has no project record, and a guessed path is an out-of-workspace write.

## 4. Classified findings (pre-existing, out of scope)

Unchanged from records 001/002/003/006/007 — see
`receipts/verification-evidence.md` for the measured baseline comparison: the
`codegg-client` startup flake, the six `lsp_completion_trajectory` failures, the
repaired `worktree_command_routes_without_waiting_on_a_runtime_handle` assertion,
and `/worktree <name>` never reaching the switch path.

## 5. What this record does not claim

- **No `project` badge appears in the receipts.** The lane session had no project
  record, so the project scope was correctly refused; the badge is covered by the
  unit tests and by `architecture/tui.md`, not by a screenshot.
- **No live `a` → create → edit cycle.** The scope question and the move are shown
  live; authoring a full agent through the editor in a receipt lane was not
  attempted, and the template round trip is a test result rather than a screenshot.
- **`Alt`/`Ctrl` variants of the panel keys are not exercised.** Only the documented
  key map is.

## 6. Verification

`scripts/verify.sh full` — see `receipts/verification-evidence.md` for the measured
counts and the exit code, which is reported as it is (the six
`lsp_completion_trajectory` failures are pre-existing and keep it non-zero). The whole-workspace sweep
is **18347 run: 18347 passed, 0 failed, 12 skipped**; the bounded feature pass is
5527 run: 5521 passed, **6 failed**, 5 skipped, and those six are the classified
`lsp_completion_trajectory` set.
`cargo fmt --check --all` clean; `cargo clippy --workspace --all-targets -- -D
warnings` exit 0; `python3 scripts/check_comment_budget.py` and
`python3 scripts/check_toast_disposition.py` both green.
