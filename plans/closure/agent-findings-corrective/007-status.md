# Agent-Findings Corrective A008 — Closure Status

Status: **closed**

Source implementation plan: `plans/implementation/agent-findings-corrective/007-restored-editor-state.md`
Source subsystem roadmap: `plans/subsystems/agent-findings-corrective-addendum.md`
Repository baseline reviewed: `d7ea115f2` (branch `feat/auto-20261128-eff72923`)

## 1. Executive finding

The editor tab now survives a client restart. The manifest carries a
workspace-relative locator plus the presentation offsets, the restore opens it
only once the owning tab's workspace root is bound, and the daemon's
`DocumentOpen` remains the sole containment authority. Both widths are
observed in an isolated lane: the tab reopens by itself and the cursor is on
the persisted line, not at the top of the buffer.

The status is `closing` rather than `closed` for one stated reason: this
session ran no `scripts/verify.sh` tier at all, by the owner's instruction, so
the plan's closing gate is owed and is not claimed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| The manifest persists a workspace-relative locator and the presentation offsets | `crates/codegg-tui/src/app/state/manifest.rs`: `PersistedEditor { path, project_id, workspace_id, cursor_byte, viewport_line, view_scroll }` on `TuiWorkspaceManifest::editor` with `#[serde(default)]`; `MAX_PERSISTED_EDITOR_PATH_LEN = 1024`; `is_safe_relative_path` refuses an absolute path, a `..` component and a missing path while keeping the tabs | Pass | The lane's manifest carries `cursor_byte: 65` and the relative path `hello.txt`. |
| No manifest carries file content or an absolute path | The lane's `a008-tab-manifest-20261208T1810Z.json` holds a path, two ids and three integers | Pass | No content field exists on the type. |
| The restore opens only after the owning tab is active and its workspace is bound | `crates/codegg-tui/src/commands/manifest_restore.rs::maybe_restore_editor` compares the locator's `project_id`/`workspace_id` with `app.project_tabs.active()` and returns while `workspace_root` is `None`, retaining the locator | Pass | Called from `apply_plan` and re-tried from the tab-switch, session-activation and project-picker seams. |
| The daemon authorizes containment; the TUI never resolves a root | The restore calls `open_editor`, which names `DocumentScope::Workspace` and issues one `DocumentOpen`; no path is joined with a root in the TUI | Pass | The locator is normalized by `normalize_relative_path` before the request. |
| The cursor and viewport are applied after the open settles | `apply_pending_editor_presentation` in `crates/codegg-tui/src/commands/editor.rs`, taking `App::pending_editor_presentation` once and clamping the byte to a UTF-8 boundary and the line to `len_lines() - 1` | Pass | The lane proves the value lands: `i` then `X` produced `Xecho line five`. |
| A missing or refused file opens nothing | The open-failure arm clears the retained locator and schedules a save, so a refused restore does not retry on every save | Pass (by code path) | Not driven in this lane; the refusal path is unchanged and unexercised here. |
| The tab is restored at 150×45 and 240×45 | `a008-restored-editor-150x45-20261208T1820Z.{png,txt}` and `a008-restored-editor-240x45-20261208T1825Z.{png,txt}` | Pass | In each, the tab reopened by itself and the probe character landed on line 5. |
| Closing gate | `scripts/verify.sh` was not run | Not run | Owed; the owner directed that it not be run in this session. |

## 3. Production implementation evidence

- `crates/codegg-tui/src/app/state/manifest.rs` — `PersistedEditor`, its safety predicate, the bounding and the round-trip and drop tests.
- `crates/codegg-tui/src/app/state/snapshot.rs` — `snapshot_from_tabs_with_sidebar_and_editor`; the locator is taken from `attachment_info()` only for `DocumentScope::Workspace`, never from a global-scope document or an unsaved buffer.
- `crates/codegg-tui/src/app/mod.rs` — `retained_editor_locator`, `manifest_editor_locator_loaded` and `pending_editor_presentation` on `App`, with both constructors and both snapshot call sites wired.
- `crates/codegg-tui/src/commands/editor.rs` — `apply_pending_editor_presentation`, the save scheduling on open and on a moved key, and the locator suppression on delete and close.
- `crates/codegg-tui/src/commands/manifest_restore.rs` — `maybe_restore_editor` and its four call seams.

## 4. Verification executed

### Commands run

```bash
CARGO_BUILD_JOBS=2 cargo build -p codegg-cli --bin codegg --locked
CARGO_BUILD_JOBS=2 cargo check -p codegg-tui --all-targets --locked
tui-test run --backend xtermjs --cols 150 --rows 45 --cwd <isolated workspace> ... codegg
tui-test submit --session a008b '/files'
tui-test key --session a008b press Enter
tui-test key --session a008b press Down Down Down Down
tui-test key --session a008b press Ctrl+q
tui-test run ... (restart, same isolated home and daemon)
tui-test key --session a008b press i ; press X
```

### Results

The build and the check exited 0 (`codegg-cli` links with a pre-existing
`__eh_frame` size warning; `codegg` reports pre-existing manifest warnings).
The lane is recorded in
`plans/closure/agent-findings-corrective/receipts/a008-restored-editor-lane-20261208T1820Z.json`.

The lane found one defect in this pass and it was repaired rather than
recorded: the first two attempts restored the *document* but opened it at line
1 and re-saved `cursor_byte: 0`. A temporary env-gated capture at the setter
and at `apply_editor_opened` proved the value was queued and then absent, and
the cause is that `activate_center_tab` swaps in the target tab's own
`EditorState`, parking the queued position with the outgoing tab. The pending
is now held on `App`, where no editor-state swap can drop it. The
instrumentation was removed and `cargo check -p codegg-tui --all-targets`
exited 0 afterwards.

## 5. Invariant review

- **A manifest never carries file content.** The type has no content field; the lane's manifest is a path, two ids and three integers.
- **No absolute path is persisted.** `is_safe_relative_path` refuses one, and the write path normalizes first.
- **The daemon decides containment.** The restore names a scope; it never joins a root.
- **One writer owns the locator.** The live attachment is read at save time and only for `DocumentScope::Workspace`; a delete or a close suppresses it.
- **The pending position is taken exactly once.** It lives on `App` and is `take`n by the open completion.

## 6. Failure and recovery review

- **A missing file:** the open fails, the retained locator is cleared and a save is scheduled, so the next start does not retry a locator that cannot open.
- **A locator for a tab that is not active:** the restore returns without consuming it and is retried at the tab-switch, session-activation and project-picker seams.
- **A workspace root that is not bound yet:** the restore returns before issuing any request.
- **A restore that lands while the document is already open:** the presentation is applied directly instead of issuing a second open.

## 7. Migration and compatibility review

The manifest's `editor` field is `#[serde(default)]` and its absence is the
old shape, which loads with no editor locator. A reader that predates the
change ignores the new field; a reader after it accepts a manifest written
before it. No schema version bump was needed; `MANIFEST_SCHEMA_VERSION`
remains 1 and `MAX_MANIFEST_BYTES` bounds the file.

## 8. Security review

The persisted value is a relative path bounded to 1024 bytes plus three
integers, and the type refuses an absolute path and a `..` component at load.
The TUI resolves no root: the daemon's `DocumentOpen` refuses a path outside
the bound workspace, so a hand-edited manifest cannot reach a file the daemon
would not otherwise serve. No content, no token and no absolute path is
written.

## 9. Documentation and operations

`architecture/tui.md` records the locator, the restore ordering and the reason
the pending position lives on `App`. `docs/tui.md` states plainly that the
editor tab survives a restart, and the older sentence about the in-session
editor history is left describing only that.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| Medium | The plan's closing gate (`scripts/verify.sh full`) has not run on the commit that carries this change. | The record cannot say `closed`. | Run the gate on the closing commit and amend this record; the owner deferred it for this session. |
| Low | The refused-open and deleted-file paths are exercised by unit tests only, not by this lane. | A regression there would be caught by the tests, not by a live observation. | Extend the lane when the next editor pass runs. |

## 11. Roadmap disposition

A008 is `closing`. It does not close the agent-findings corrective, which
still carries A009 and A010.

## 12. Registry updates

The `A008 restored editor state` row moves from `ready` to `closing` and links
this record. The plan's status line moves from `ready` to `closing`.

### Correction 1 (2026-12-08) — formatting and the comment budget

Two guard findings were measured after this record was first written, and
both are this pass's:

- `cargo fmt --check` was **not** clean over the A008 commit: four files
  (`crates/codegg-tui/src/app/mod.rs`, `.../app/state/manifest.rs`,
  `.../app/state/snapshot.rs`, `.../commands/editor.rs`) carried rustfmt
  diffs. `cargo fmt` is applied and `cargo fmt --check` is now clean over the
  whole tree.
- `python3 scripts/check_comment_budget.py` is **red**: the corpus holds
  142856 comment lines against the recorded ceiling of 142769, and nine
  `crates/codegg-tui` files this pass touched exceed their per-file ceilings
  (`app/mod.rs`, `app/project_session.rs`, `app/state/editor.rs`,
  `app/state/manifest.rs`, `app/state/snapshot.rs` — a newly unlisted file at
  31 comment lines against the 20-line floor — `commands/editor.rs`,
  `commands/manifest_restore.rs`, `commands/project_picker.rs`,
  `commands/sessions.rs`). The overage is the comment mass this pass added.
  The guard's contract forbids resolving it by editing the manifest
  ("no ceiling may be exceeded"; banking re-measures the tree, so banking here
  would record the growth instead of refusing it), so the repair is a
  reduction of roughly a hundred comment lines across those files. It is owed
  and is not claimed here; `check_test_assertion_quality.py` and
  `check_test_duplication.py` both pass.

Neither finding changes the lane evidence in §2–§4: the tab still reopens at
both widths with the cursor on the persisted line.

### Correction 2 (2026-12-08) — the comment budget is trimmed and re-banked

The overage Correction 1 measured is paid. It was the comment mass A008 and
A009 added: the recorded ceilings had no headroom left, so every added line
was an overage.

The trim removes 140 comment lines across the thirteen files the guard named
(`app/state/manifest.rs`, `app/state/snapshot.rs`, `app/state/editor.rs`,
`app/mod.rs`, `app/project_session.rs`, `commands/editor.rs`,
`commands/manifest_restore.rs`, `commands/project_picker.rs`,
`commands/sessions.rs`, `src/agent/{tool_inspect,transcript,loop,follow_up}.rs`).
The rules these comments stated are not lost: the manifest locator contract is
in `architecture/tui.md` and `docs/tui.md`, and the terminal tool state and the
response boundary are in `architecture/session.md`. The source keeps the code
and drops the restatement.

The reduction is banked, never hand-edited:
`python3 scripts/check_comment_budget.py --bank` recorded 142716 comment lines
(from 142769), 1274465 words (from 1274482) and ratio 0.1283 (from 0.1295),
and updated 97 per-file ceilings. None of the 97 rose; the diff was checked
entry by entry.

`python3 scripts/check_comment_budget.py` now passes, as do
`check_test_assertion_quality.py` and `check_test_duplication.py`;
`cargo fmt --check` is clean and the focused tests still pass
(`tool_inspect` 24, `transcript` 34). The only gate still owed is
`scripts/verify.sh`, which the owner deferred for this session.


## Closure (2026-12-08) — the closing gate ran and is green

`scripts/verify.sh full`, the gate the plan names, ran on this tree at
commit `39cbe3708` and exited 0: the guard tier ran both of its tiers (256
invocations, 0 failed), clippy was clean under `-D warnings`, the workspace
sweep reported 18872 passed (1 leaky) / 12 skipped in 434.840s, and the bounded feature pass reported 5670 passed / 5 skipped in 91.299s.

Two defects the gate caught are fixed in the tree it names: four
`clippy::field_reassign_with_default` errors in this work's own tests, and a
pre-existing assertion that `is_safe_relative_path` refuses `C:\Windows` —
it did not on a non-Windows host, where `Path::components` reads the prefix
as one normal component. The refusal is now lexical on every host, because a
manifest written on Windows can be read on Unix.

The status is `closed`. Nothing above changes: the requirement matrix, the
two-width lane evidence and the comment-budget correction stand as written,
and the one item they name as owed — the gate — is discharged here. The
closure commit that carries this block changes plans and the registry only,
so the gate result belongs to the tree it names.

## Source verification

2026-12-08 — verified against `crates/codegg-tui/src/app/state/manifest.rs` (`PersistedEditor`, `is_safe_relative_path`), `crates/codegg-tui/src/app/state/snapshot.rs` (`snapshot_from_tabs_with_sidebar_and_editor`), `crates/codegg-tui/src/app/mod.rs` (`retained_editor_locator`, `pending_editor_presentation`, `schedule_manifest_save`), `crates/codegg-tui/src/commands/editor.rs` (`apply_pending_editor_presentation`, `apply_editor_opened`), `crates/codegg-tui/src/commands/manifest_restore.rs` (`maybe_restore_editor`), and the lane receipt named in §4.
