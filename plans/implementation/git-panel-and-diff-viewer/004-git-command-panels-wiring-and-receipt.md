# Git Panel and Diff Viewer Milestone GP004 — `/git`, `/panels`, Live Receipt, and Closure

Status: closed (implemented) — closure `plans/closure/git-panel-and-diff-viewer/004-status.md`; implementation commits `7e25c2820`, `7ef325341`, `fb31517da`

Repository baseline: `efdf10bdf` on `feat/auto-20261217-8ab62ae2` (2026-12-20)

Source roadmap:

- `plans/subsystems/git-panel-and-diff-viewer-roadmap.md#milestone-gp004--git-panels-docs-live-receipt-closure`

Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`

Applicable ADRs:

- `plans/adrs/ADR-0107-daemon-owned-human-git-panel-and-editable-split-diff.md`

Primary class: capability

## 1. Objective

Wire the Git panel canonically into `/panels` and `/git` with common subcommands, update docs/skills/architecture, produce a live tui-test receipt driving the full workflow, and close the workstream.

## 2. Why this milestone is ready

- GP002/GP003 deliver the panel and diff behaviors; GP001 delivers daemon contracts.

## 3. Current implementation evidence

- `crates/codegg-core/src/command_catalog.rs` catalog descriptors; `crates/codegg-core/src/frontend_action.rs` actions; `crates/codegg-tui/src/command.rs` registry and doc-count tests; `app/mod.rs` frontend dispatch; `commands/panels.rs` panel manager/open box.
- `scripts/check_frontend_action_set.py`, `check_command_catalog_ownership.py`, `check_command_argument_contract.py`.

## 4. Invariants that must not regress

- Catalog/action bijection; frontend-only actions non-mutating; command doc counts accurate; `/panels` manager uses `SidePanelId::ALL`.
- TUI command examples use registered names/aliases; no duplicate commands.

## 5. Scope

### In scope

- `CommandDescriptor` for `/git` with subcommands (`changes`, `history`, `diff`, `stage`, `unstage`, `commit`, `push`) as decided against catalog forms and guard rules; bare `/git` opens the Git panel box.
- `FrontendAction::OpenGitPanel` plus declaration; TUI `BuiltinSlashAction::Git` (and subcommand handling) plus registry entry plus docs counts.
- `/panels` inclusion and docking verification.
- Architecture/doc/skill updates; live tui-test receipt; closure records plus registry updates.

### Explicitly out of scope

- New panel-specific config keys beyond the stable `git` config key.

## 6. Required production changes

- Command catalog/frontend action/TUI command/app dispatch; panel manager rendering; tests.
- Docs: `architecture/command.md`, `architecture/tui.md`, `architecture/git.md`, `docs/tui.md`, skills `git`, `tui`, `server` if affected.

## 7. Ordered work packages

### Work package A — `/git` command

Intent: catalog plus frontend action plus TUI handling for bare and subcommands.

Acceptance evidence: catalog/registry tests, dispatch tests.

### Work package B — `/panels` integration

Intent: Git appears in panel manager and docks; `/panels` selection opens/docks it.

Acceptance evidence: panels tests and dialog_map/dock tests.

### Work package C — Live receipt and closure

Intent: run tui-test against an isolated daemon/repo covering changes/checks/LLM message/commit editor/undo/commit/diff/history/push, capture screenshots/text, clean temp artifacts, write receipt, closure records, update registry/living list/workorder doc.

Acceptance evidence: receipt with driver exit 0 and captures; `scripts/verify.sh quick` 0 failures; focused tests log.

## 8. Failure, cancellation, restart, and contention semantics

Isolated daemon only; no user daemon interference; clean temp repo/remote; no push to real remote.

## 9. Compatibility and migration

Command catalog additive; doc counts updated.

## 10. Required tests

Command catalog/frontend/registry/dispatch/panels tests; live tui-test receipt.

## 11. Required verification commands

```bash
cargo test -p codegg-core command_catalog
cargo test -p codegg-tui --lib command
cargo test -p codegg-tui --lib panels
python3 scripts/check_frontend_action_set.py
python3 scripts/check_command_catalog_ownership.py
python3 scripts/check_command_argument_contract.py
scripts/verify.sh quick
```

## 12. Documentation updates

Architecture/docs/skills as above; workorder 7 doc status; living list status.

## 13. Acceptance criteria

- `/git` bare opens the Git panel box; subcommands work.
- `/panels` includes and docks Git.
- Live tui-test receipt proves changes, selection, commit message, editor, commit, diff, history, push.
- Quick verify, guards, closure records, registry, docs updated.

## 14. Stop conditions

Report if catalog registration conflicts with an existing command or if live daemon/TUI cannot be isolated cleanly.

## 15. Closure evidence required

Receipt directory, test logs, guard logs, quick output, closure records, registry rows.

## 16. Handoff notes

Never run `scripts/verify.sh full`; never push; clean temp daemons/dirs with mavis-trash.
