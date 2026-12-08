# The restored editor state (A008)

Status: **closed**. Implemented and observed in an isolated lane at 150×45 and 240×45; closing full gate green on `39cbe3708`. See `plans/closure/agent-findings-corrective/007-status.md`.
Repository baseline: `ab490ee0d` on `feat/auto-20261128-eff72923`.

Source record: the owner's acceptance document
`/Users/davidbowman/projects/screenshots/current_issues.md`, whose
"Provential outstanding" list requires "session state is maintained from
closing and opening the codegg tui across live agent session and file
editor". The agent-session half is proven by A005's WP-D lane; the editor half
is not.

Prior passes: `plans/implementation/agent-findings-corrective/004-provential-surface-corrections.md`
(A005) repaired the restored session's continuation. It did not restore the
editor tab: the acceptance document's 2026-12-07 lane account records
"The editor tab did not survive the restart either", with
`prov1-14-before-restart-editor-150x100.png` and
`prov1-15-after-restart-150x45.png`.

Applicable contracts: `architecture/tui.md` (the editor route and the
main-buffer ownership), `architecture/workspace.md` (workspace-root
authority), and the manifest contract in
`crates/codegg-tui/src/app/state/manifest.rs` (presentation only; no
absolute path, no cwd).

## 0. What this pass covers

| Origin | Claim | State on this tree |
|---|---|---|
| acceptance document, Provential | session state survives close/open for the file editor | not met: `RestorePlan` carries tabs, an active tab and a heavy session load; it carries no editor locator |
| 2026-12-07 lane | the editor tab did not survive the restart | reproduces in the restore path: `PersistedProjectTab` persists no editor field and `apply_restore_plan` opens no editor |

## 1. Adjudication

The editor is a **route plus an attachment**, not a project tab.
`Route::Editor` is entered with an `EditorState` attached, and
`crates/codegg-tui/src/commands/editor.rs::open_editor` is the
workspace-scope opener over `open_editor_in(..., DocumentScope::Workspace)`.
It is the existing open path; this pass adds no second opener. `RestorePlan`
and `apply_restore_plan` materialize `ProjectTabState` values only, so the
missing editor is a missing persisted locator, not a lost tab flag.

Two contracts bound the repair:

- **No authority from the manifest.** `PersistedProjectTab` deliberately
  omits any path or cwd, and `ManifestPreferences` says nothing in it may
  influence daemon authority. A restored editor locator must therefore be
  **workspace-relative**, passed to the daemon, which resolves it against the
  active tab's bound workspace root, and never treated as a path authority.
- **No file content in the manifest.** The manifest is presentation intent.
  Persisting an unsaved buffer would put file content into a client file and
  invite a stale-overwrite path. This pass restores the document locator and
  cursor, not the buffer.

## 2. Objective

After the TUI is closed and reopened in the same HOME, the editor it had open
is open again on the same workspace-relative file, at the same cursor and
viewport, with no further interaction. A file that is gone is reported
truthfully and opens nothing.

## 3. Invariants that must not regress

- The workspace root is the tab's authoritative root. The locator is passed to
  the existing workspace-scope opener, and the daemon's `DocumentOpen`
  resolves and authorizes it; the TUI adds only a lexical refusal of an
  absolute path and a `..` component.
- No absolute path, cwd or file content is persisted.
- A missing, unreadable or non-regular file is refused by `DocumentOpen`,
  opens no editor and paints one truthful sentence through the existing
  `toasts.warning` path.
- `Route::Editor` is only entered with a document open; the shell
  message without a document is unchanged.
- Unsaved buffers are not restored, and no code path claims they are.
- The manifest stays additive: `Option<T>` plus `#[serde(default)]`,
  and an old manifest loads unchanged.
- No new toast constructor and no new emitting site; the absence sentence
  reuses the existing `toasts.warning` site and
  `docs/toast-disposition.toml` does not change.

## 4. Scope

### In scope

- A persisted editor locator on the existing manifest.
- The write path that records it and the close/rename/delete paths that clear
  it.
- The restore path that opens it after the tab's workspace is bound.
- Truthful absence, focused tests, documentation, and one live lane at two
  widths.

### Explicitly out of scope

- Unsaved buffer contents, editor LSP state, completion history, undo history.
- Multiple simultaneous editor documents or per-tab editor histories.
- A daemon schema or migration.
- Any new file-content store.

## 5. Work packages

### WP-A — the manifest carries a locator, not a path

Add one additive field to the manifest (a `PersistedEditor` with a
workspace-relative path, `cursor_byte`, `viewport_line`, `view_scroll`, and
the owning project/workspace ids) — the offsets `TuiDocumentPresentation`
actually carries (`crates/codegg-tui/src/document_session.rs`), not a
frontend-derived line and column. The presentation is frontend-local and
holds no text, and its selections are not persisted. Update the manifest's
doc comment: it still omits absolute paths and cwd; a workspace-relative
locator is presentation intent and never authority.

Acceptance evidence: a serde round-trip with the old manifest shape and the new
shape; the serialized JSON contains no absolute path, no file content and no
selection text.

### WP-B — the write path owns the locator

The snapshot is built by
`crates/codegg-tui/src/app/state/snapshot.rs::snapshot_from_tabs_with_sidebar`
and scheduled by `App::schedule_manifest_save` and `App::flush_manifest`
(`crates/codegg-tui/src/app/mod.rs`). Extend that builder to carry the live
`EditorState` locator, and schedule a save on editor open, cursor/viewport
change and close — otherwise an editor session that changed nothing in
`ProjectTabs` never reaches disk. Clear the locator when the editor closes,
when the document is deleted or renamed, and when the owning tab is removed.
Refuse to record an absolute path or one with a `..` component.

Acceptance evidence: tests that open, close, delete, rename and remove a tab,
and assert the serialized manifest carries or drops the locator accordingly;
one test that opens the editor without touching `ProjectTabs` and asserts a
scheduled snapshot carries it.

### WP-C — restore after the workspace is bound

After `apply_restore_plan` and the tab's workspace binding, pass the
workspace-relative path to `open_editor`, which delegates to
`open_editor_in(..., DocumentScope::Workspace)`. The daemon's `DocumentOpen`
reauthorizes containment; the TUI adds only a lexical refusal of an absolute
path and any `..` component. The open is asynchronous: carry the locator as
a pending presentation on `EditorState` and apply it in
`crates/codegg-tui/src/commands/editor.rs::apply_editor_opened`, immediately
after the successful-open `session.presentation_mut().reset_for_open()` in the
current-generation branch, via `TuiDocumentSession::presentation_mut()`.
Clamp `cursor_byte` to the replica's length and `viewport_line`/`view_scroll`
to its line count at that point. On a daemon refusal, leave the route where it
was and paint the existing open-failure sentence through the `toasts.warning`
path; never open an empty editor.

Acceptance evidence: tests for a file present, a file missing, a directory, a
symlink escaping the root, an absolute path, a `..` escape, and a cursor
past the last line.

### WP-D — the live lane

In an isolated HOME and daemon home under `/private/tmp`, at 150x45 and
240x45: open the workspace's `README.md`, move the cursor to a known line,
quit the TUI, reopen in the same HOME, and capture the frame. The editor must
be open on the same file at the same cursor and viewport with no further
interaction.

Acceptance evidence: a frame per width, a receipt naming the manifest entry and
the restored cursor, and the acceptance document updated with a dated block.

## 6. Failure, restart and contention semantics

- **File unchanged:** open at the recorded cursor and viewport.
- **File shorter:** clamp the cursor and viewport to the last line; one notice
  only if clamped.
- **File missing:** no editor route; one notice; the session still restores.
- **Workspace unbound:** no editor; do not guess a root.
- **Two clients writing the manifest:** last writer wins. A corrupt manifest is
  rejected by the existing loader and the TUI falls back to compat mode.
- **Locator whose owning tab is not the active restored tab:** retain the
  locator and open nothing; the user reaches it by activating that tab. Never
  switch the active tab to reach an editor.
- **Editor requested before the tab's workspace is bound:** do not issue the
  open. The restore applies the locator once, after the binding, and never
  resolves against the process cwd.

## 7. Compatibility and migration

The new fields are additive and `ManifestPreferences` keeps its
authority rule. `MANIFEST_SCHEMA_VERSION` stays unchanged unless the
loader rejects the new shape, which it must not. An old manifest loads with no
editor and restores exactly as it does today. There is no daemon migration.

## 8. Required tests

### Focused unit tests

- Manifest serde round-trip, old and new.
- Locator validation: relative in-workspace, absolute, `..` escape, symlink
  escape, directory, missing; the last four assert the daemon's refusal.
- Cursor and viewport clamp.
- Clear on close, delete, rename and tab removal.

### Integration tests

- A restore test that writes a manifest, applies the plan through
  `apply_restore_plan`, and asserts the editor route and attachment.
- The session restore from A005 still passes in the same test.

### Security and negative tests

- No serialized absolute path and no file content.
- A locator outside the workspace is refused before any read.

### Live test

- The two-width lane in WP-D.

## 9. Required verification

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked
cargo fmt --check
python3 scripts/check_comment_budget.py
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
scripts/verify.sh quick
```

`scripts/verify.sh full` on the closing commit, because the change
touches the TUI and its restore path.

## 10. Documentation updates

- `architecture/tui.md`: the editor route, the locator and the
  restore ordering.
- The manifest's doc comment and the field comments.
- `docs/tui.md`: state whether the editor tab survives a restart. The
  existing "editor history restores cursor and selection state" sentence
  describes the in-session history and must not be widened into a restart
  claim.
- The acceptance document: a dated block with the lane result.

## 11. Acceptance criteria

- Closing and reopening the TUI in the same HOME restores the editor on the
  same workspace-relative file, at the same cursor and viewport, at 150x45 and
  240x45.
- No manifest carries file content or an absolute path.
- A missing file opens no editor and paints one truthful sentence.
- An escaping locator is refused before any read.
- A005's session restore and continuation still pass.
- `scripts/verify.sh full` is green on the closing commit.

## 12. Stop conditions

The agent must stop and report rather than improvise when:

- the repair needs a daemon schema, a migration or a file-content store;
- the manifest cannot carry a workspace-relative locator without weakening the
  authority rule (an owner decision or ADR is required);
- the editor cannot be opened after tab materialization without a new route or
  lifecycle;
- the successful-open path offers no seam after `reset_for_open()` to apply the
  presentation, or the replica length and line count cannot be read for the
  clamp;
- opening the file requires a permission path the editor does not already own;
- the live lane needs a provider credential the environment does not have.

## 13. Closure evidence required

- Dated work-package blocks in
  `plans/closure/agent-findings-corrective/007-status.md`, each naming
  the commit and the test.
- The manifest and restore tests, including the negative cases.
- The two frames and the lane receipt.
- The registry row moved from `ready` to `active` to
  `closing` to `closed`, with the gate result.
- The acceptance document's dated block.

## 14. Handoff notes

- `Route::Editor` plus `EditorState` is the whole editor identity;
  `open_editor`/`open_editor_in` are the only openers. Do not add a second.
  The daemon, not the TUI, decides containment.
- The manifest's "no path or cwd" comment is the reason the locator is
  relative. Do not persist an absolute path "for convenience".
- The 7 Dec lane is the baseline. Re-run it on the new binary rather than
  reusing the old frame.
- The editor is not a project tab. Do not add editor fields to
  `ProjectTabState` merely to make the restore plan reach them.
