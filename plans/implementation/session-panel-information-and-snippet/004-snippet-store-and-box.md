# Session Panel Milestone P004 — Snippets: one store, one box, one insertion path

Status: conditionally closed — E009 observed all five gates on 2026-12-07: the panel's unknown, loading and loaded states; the older daemon's `snippets unavailable` sentence, which the current client's own three-second list timeout produces because the 2026-11-27 build has no unknown-tag refusal path; the two-client compare-and-set conflict; the `Tab` round trip and both body bounds at both widths; and the ambiguous notice's count and both identifiers at both widths. The toast's missing background is recorded rather than fixed. See closure records `plans/closure/session-panel-information-and-snippet/004-status.md` (Correction 18) and `plans/closure/closure-evidence-completion-corrective/009-status.md`.
Repository baseline: `7ea5d47b7`

Source roadmap: `plans/subsystems/session-panel-information-and-snippet-addendum.md` §7 P004
Long-term requirements:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §26 (Reliability and recovery)

Applicable ADRs:

- ADR-0081 — the record, identity, tombstone, bounds, compare-and-set and insertion contract this milestone implements. Accepted 2026-12-04.
- ADR-0079 — the schema-change discipline (one migration, the layout-version bump) and the preference revision shape the compare-and-set mirrors.
- ADR-0077 — a form declares an argument source. `SnippetTitles` is the second variant, and a frontend that cannot list titles degrades to typing.
- ADR-0052 — `/snippet` is a `FrontendEffect` command and the catalog is one compile-time table.
- ADR-0053 — the corpus is not a projection: nothing replays it and nothing recomputes it.

Primary class: capability

## 1. Objective

`/snippet` lists, adds, edits and deletes titled snippets; a selected title inserts its stored body into the composer at the caret; a Snippets section on the Session panel does the same from a row. The store is the daemon's, survives a restart, and is reached by no subprocess.

## 2. What is open

ADR-0081 is accepted, so the only open dependency is P001's registry, and only for the panel section. The migration, the store, the three requests and the box are independent of P001 and can land first.

## 3. Current implementation evidence

- The three surfaces that look like a store are all refused by ADR-0081 §Context: `user_preferences` is capped (512 bytes), the config is JSONC and `save_global` rewrites the whole file, and `App::set_preferences` is refused under `AppMode::RemoteCore`.
- The compare-and-set shape already exists on the wire: `crates/codegg-protocol/src/core.rs` declares variants such as `RuntimePolicySet { approval_mode, sandbox_profile, expected_revision: Option<u64> }`, whose doc comment names `preference_conflict` as the stale-write answer.
- `ArgumentSource` has exactly one variant today: `crates/codegg-core/src/command_catalog.rs::ArgumentSource::WorktreeNames`, with `as_str` returning `worktree_names`. `SnippetTitles` is the second.
- `/statusline` is the descriptor template: `CommandDescriptor { command_id: "statusline", kind: CommandKind::FrontendEffect, forms: &[CommandForm::DEFAULT] }` in `crates/codegg-core/src/command_catalog.rs`, with a version comment recording which catalog version introduced it.
- The migration chain is a version dispatch: `crates/codegg-core/src/session/schema.rs::migrate` plus one `migrate_vNN` per step, and `crates/codegg-core/src/storage/mod.rs::STORAGE_LAYOUT_VERSION = 100` is the current head. The snippet table is therefore **v101**.
- The storage catalog is generated, not written: `crates/codegg-core/src/session/schema/storage_catalog.rs` regenerates `architecture/storage-catalog.md` with `CODEGG_UPDATE_STORAGE_CATALOG=1 cargo test -p codegg-core storage_catalog`, and a table with no entry in `docs/storage-table-owners.toml` fails generation while `scripts/check_storage_catalog.py` fails on a stale entry.
- The box machinery is shipped: `components/dialogs/status_line.rs` (the picker pattern), `components/list_filter.rs::KeyOutcome`, `components/section.rs`'s `Section`/`SectionFrame`, and `app/types.rs`'s `Dialog`/`DialogType`/`TuiMsg`.
- Paint sanitisation exists and is shared: `components/sidebar.rs::clean_inline_text(value, max_chars)`.
- The panel has no input mode of its own (`panels/session.rs`), so a snippet row activation must be an intent, not a direct mutation.

## 4. Invariants that must not regress

1. `id` is the only identity. A created record gets a UUID v4; an imported id is stored verbatim and never rewritten.
2. `description` is a label: it may repeat, and a title-only path that matches several records refuses with the count and the ids.
3. Delete is a tombstone. The row keeps its id, every listing excludes it, and a re-created snippet gets a new id.
4. Every write is a compare-and-set on `revision`. A mismatch is a typed conflict the frontend resolves by re-listing.
5. Bounds are refusals, never truncations: 256-byte description, 16 KiB body, 64 tags of 32 bytes, 1000 records and 4 MiB of body bytes in total.
6. Insertion is literal. A `<name>` or `<name=default>` placeholder is inserted verbatim and never expanded.
7. `output` is preserved as data and never interpreted.
8. A painted title or body goes through `clean_inline_text`; nothing from the store reaches a shell, a path or a prompt.
9. The daemon owns the store. The frontend never writes it, never caches a second copy across a session switch, and never opens the database file.
10. The corpus is not a projection and is not replayed.
11. No subprocess, no `snp` invocation, no second writer.

## 5. Scope

In:

- one `user_snippets` table at schema v101, with the two codegg-owned columns `origin_library` and `revision`;
- `SnippetList`, `SnippetUpsert` and `SnippetDelete` on the wire, with the DTOs the panel and the box read;
- `ArgumentSource::SnippetTitles` and the `/snippet` catalog descriptor with its forms;
- the box: title list, `a`/`e`/`d`, the title and body editor, NOR/INS filtering, `h`/`j`/`k`/`l` and `Ctrl+U`/`Ctrl+D`;
- one composer-insertion intent, from the box and from a panel row;
- the panel's `snippets` section through P001's registry;
- the older-daemon and failed-read sentences.

Out:

- the snip-it TOML codec, import and export (P005);
- per-project scope, placeholder expansion, sync and encryption;
- a snippet in `user_preferences` or in the config file;
- editing a body in an external editor;
- any MCP or skill interaction.

## 6. Required production changes

- `crates/codegg-core/src/session/schema.rs` — `migrate_v101` and its arm in `migrate_and_record`.
- `crates/codegg-core/src/storage/mod.rs` — `STORAGE_LAYOUT_VERSION` to 101, with the marker comment updated.
- `crates/codegg-core/src/snippets/` — new: the row type, the store (list, upsert, tombstone, revision), the bounds, and the typed errors.
- `crates/codegg-protocol/src/core.rs` — the three request variants, their DTOs, and the response types.
- The daemon dispatcher — three arms that answer from the store, each carrying the request id as the idempotency handle.
- `crates/codegg-client/` — three methods, mirroring the preference CAS calls.
- `crates/codegg-core/src/command_catalog.rs` — `ArgumentSource::SnippetTitles` with its `as_str` arm, and the `/snippet` descriptor with its forms (``, `add`, `edit`, `delete`, `<title>`), plus the catalog version entry.
- `crates/codegg-tui/src/commands/snippet.rs` — new: the dispatch, the forms, and the insertion intent.
- `crates/codegg-tui/src/components/dialogs/snippet.rs` — new: the box.
- `crates/codegg-tui/src/app/types.rs` — `DialogType`/`Dialog` variants and the `TuiMsg` intents.
- `crates/codegg-tui/src/panels/session.rs` and `components/sidebar.rs` — the `snippets` section (through P001) and its activation intent.
- `codegg.example.jsonc` — no new key. The store is not configuration.
- `docs/storage-table-owners.toml` — the `user_snippets` owner row.
- `architecture/storage-catalog.md` — regenerated by its own command, never hand-edited.

## 7. Ordered work packages

### A. The table and the store

Intent: the record and its invariants, testable with no wire and no box.

Changes: v101 migration; the row type; list/upsert/delete; bounds; revision.

Acceptance: a migration test that opens a pre-migration pool, migrates, writes, reopens and reads the same record back with every field intact; a tombstone test that a delete hides the row, keeps the id, and a re-create does not reuse it; a bound test per field that asserts a typed refusal naming the bound; a store-total test at 1000 records and at 4 MiB of body bytes.

### B. The wire

Intent: three requests that cannot silently lose a field.

Changes: DTOs and variants; the dispatcher arms; the client.

Acceptance: a round trip for all eleven fields plus `revision`; a create with `id: None`; an upsert with a stale `expected_revision` returning the typed conflict; a delete of an absent id and a delete of an already-tombstoned id, each with its own typed answer; a duplicate `description` accepted.

### C. The catalog

Intent: `/snippet` is one table entry, not a frontend special case.

Changes: `ArgumentSource::SnippetTitles`; the descriptor and its forms; the catalog version entry.

Acceptance: a catalog test that `/snippet combos` carry `add`, `edit` and `delete` plus the titles; a test that a frontend which does not implement `SnippetTitles` still renders the form as typeable text; a test that `as_str` is `snippet_titles`.

### D. The box

Intent: the owner's gestures, over a store the box does not own.

Changes: the box, the list, the editor, the modes, the filter.

Acceptance: `a` opens an empty editor and refuses an empty title or body; `e` opens the highlighted record's body; `d` tombstones after a confirmation and the row disappears; `h`/`j`/`k`/`l` move in Normal mode and are text in Insert mode; `Ctrl+U`/`Ctrl+D` page; the filter narrows without editing; `Enter` in the editor writes through the CAS and a conflict re-lists with a sentence.

### E. Insertion

Intent: one path from a store to the caret, literal.

Changes: the intent and its handler.

Acceptance: a test that the composer receives the body verbatim at the caret; a test that a body containing `<name>` is inserted unchanged; a test that insertion never executes and never opens a run; a test that an empty body cannot exist in the store, so nothing is inserted from one.

### F. The panel section

Intent: a row that inserts, through the same intent.

Changes: the `snippets` block via P001's registry; the activation.

Acceptance: a test that the block's header count equals its rows; a test that activation returns an intent and mutates nothing; a test that the section is absent with a sentence when the list fails.

### G. Failure and the older daemon

Intent: never an empty list where the answer is unknown.

Changes: the refusal mapping.

Acceptance: a test that an older daemon's unknown-tag refusal paints "snippets unavailable"; a test that a failed list keeps the section absent with the sentence rather than `0 snippets`.

### H. Docs and receipt

Changes: `architecture/tui.md`, `docs/tui.md`, `docs/cli.md`, `architecture/storage-catalog.md` (regenerated), `docs/storage-table-owners.toml`; the receipt.

Acceptance: two frames at 150x45 — the box with three records and the panel with the section populated — and the regenerated catalog in the diff.

## 8. Failure, cancellation, restart and contention semantics

- A stale `expected_revision` is a typed conflict; the box re-lists and tells the user, and never retries the write with the new revision on its own.
- A failed list leaves the section absent with a sentence. It never renders an empty corpus.
- A failed write leaves the box open with its content, so the text is not lost.
- A daemon restart loses nothing: the store is durable, and a restart test reads the record back.
- Two concurrent writers are serialised by the revision; one wins and one is told.
- Deleting the record another row is being edited from is a conflict, not a silent overwrite.
- A session switch does not clear the in-flight filter; it clears the cached corpus, which is re-listed.

## 9. Compatibility and migration

- Three additive request tags; an older frontend never sends them, and an older daemon refuses them with a tag error the frontend must render as a sentence.
- The migration is forward-only, adds one table, and reinterprets no existing row.
- `STORAGE_LAYOUT_VERSION` moves 100 to 101; a build that opens a newer database refuses rather than downgrading.
- The catalog gains one form set and one argument source; the catalog version is bumped in the same edit.
- No config key, no preference key, no projection field.

## 10. Required tests

Focused:

- `codegg-core`: the migration, the tombstone, every bound, the store totals, the CAS.
- `codegg-protocol`: each variant's tag and fields; a DTO round trip.
- `codegg-core`: the catalog forms and `ArgumentSource::as_str`.
- `codegg-tui`: the box's gestures, the editor's refusals, the modes, the filter, the insertion intent, the panel section.

Integration:

- write through the client, restart the daemon, list, and read the same record;
- a CAS conflict from a second client, resolved by re-list;
- an older-daemon refusal rendered as a sentence.

Render:

- a `tui_render` member painting the box and the panel section at 100, 60 and 40 columns;
- a paint test with a title containing a newline and a control character: one bounded row.

Non-regression:

- `/statusline`'s box and P001's registry unchanged.

## 11. Required verification commands

    cargo test -p codegg-core --lib snippets
    cargo test -p codegg-core --lib storage_catalog
    cargo test -p codegg-protocol
    cargo test -p codegg-tui --lib snippet
    cargo test -p codegg-tui --test tui_render -- session_panel
    python3 scripts/check_storage_catalog.py
    cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run.

## 12. Documentation updates

- `architecture/session.md` and `architecture/storage-catalog.md` — the table, its owner and its columns. The catalog is regenerated, never edited.
- `docs/storage-table-owners.toml` — the `user_snippets` row.
- `architecture/tui.md` — the box's gestures, the insertion contract and the absence sentences.
- `docs/tui.md` — what `/snippet` does, and that a body is inserted literally.
- `docs/cli.md` — `/snippet` and its forms.

## 13. Acceptance criteria

1. `/snippet` opens the box.
2. `a` adds a record with a title, and refuses an empty title or body by name.
3. `e` edits the highlighted record; `d` deletes it after a confirmation.
4. `/snippet ` lists `add`, `delete`, `edit` and the titles.
5. `/snippet add` opens the add box.
6. `/snippet edit ` exposes the titles for filtering.
7. `/snippet <title>` inserts the body; a title matching several records refuses with the count and the ids.
8. A panel row inserts the same body through the same intent.
9. An over-bound body is refused, never truncated.
10. The store survives a daemon restart.
11. An older daemon's refusal renders "snippets unavailable", not an empty list.
12. The storage catalog is regenerated and the owner row is present.
13. A body containing a placeholder is inserted verbatim.

## 14. Stop conditions

Report rather than proceed if:

- the migration cannot be added without editing `architecture/storage-catalog.md` by hand. Stop and use the regeneration command.
- a write cannot be expressed as a CAS on `revision` with the existing wire shapes. Stop and quote the shape that would be needed.
- insertion would require daemon authority. Stop: a body is text, and the composer is the frontend's.
- the store totals cannot be enforced without a scan on every write. Stop and propose the counted index instead of a silent full scan.
- the title path cannot distinguish records without a second identity. Stop and quote Decision 3.

## 15. Closure evidence required

- the test names and results for §10 with the exact commands from §11;
- two stored frames at 150x45;
- the regenerated catalog diff and the owner row;
- a restart transcript from an isolated daemon home;
- a closure record at `plans/closure/session-panel-information-and-snippet/004-status.md`.

## 16. Handoff notes

- Read ADR-0081's Decision list before writing a line. Every rule in §4 is quoted from it, and a deviation is a supersession, not a local choice.
- Do not add the table by editing the generated catalog. Add the migration, add the owner row, then run the regeneration command.
- The compare-and-set token is `revision`, not `updated_at`: snip-it timestamps are whole seconds and two edits can share one.
- `ArgumentSource` is a compile-time table with an exhaustive `as_str`; a new variant without its arm does not compile, which is the point.
- The panel's activation returns an intent because the panel owns no tab and no composer. Keep it that way.
