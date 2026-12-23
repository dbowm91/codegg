# ADR-0081 — A snippet is a daemon-owned record that speaks snip-it's snippet format

Status: **accepted** (revision 3) — 2026-12-04, on the decision owner's instruction to accept it as written. This supersedes the proposed state recorded on the Decision owners line; P004 and P005 are unblocked on the ADR.

Date: 2026-12-04

Decision owners: David Bowman (owner). The requirement is owner-stated — a `/snippet` command that lists, adds, edits, deletes and inserts a titled block of text — and, stated 2026-12-04, that the store adopt the semantics `eggstack/snip-it` already establishes rather than a codegg-specific shape, with the daemon owning the records. Stated the same day, after revision 2: since both repositories are ours, decide whether an upstream change to snip-it is the better way to adopt it, or whether codegg should implement its own.

Related specification sections:

- `plans/000-long-term-specification.md#25-tui-target-behavior`
- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §26 (Reliability and recovery)

Affected subsystem roadmaps:

- `plans/subsystems/session-panel-information-and-snippet-addendum.md` — milestone P004 (store, box, insertion) and P005 (the shared format crate and the import and export surface).

Related ADRs:

- ADR-0052 — the daemon executes and the command catalog is one table. `/snippet` stays a `FrontendEffect` form: it opens a box and edits content, it does not open a run.
- ADR-0077 — a form declares an argument source. `/snippet edit <title>` and `/snippet delete <title>` need a second source beside `WorktreeNames`.
- ADR-0079 — a preference write is daemon-owned and carries a revision. The compare-and-set below follows that shape.
- ADR-0053 — the projection is the daemon's published read model. The snippet corpus is not a projection: nothing recomputes it and it is not replayed.

## Revision history

| Revision | Expectation that changed | Replaced by | Evidence |
|---|---|---|---|
| 1 → 2 | The title is unique in the store after case-folding, and a colliding upsert is refused with the existing record's id. | `description` is a label, not a key: duplicates are legal and are never rewritten. | `docs/IDENTITY_CONTRACT.md` keeps both records for "different ID + same content" and has no uniqueness invariant; its lookup by description resolves ambiguity by returning an error, not by preventing the second record. A store that refused the second save would refuse a library `snp` itself writes. |
| 1 → 2 | `snippet_id` is daemon-assigned and opaque. | `id` is opaque and is preserved verbatim from an imported record; a record created here gets a UUID v4. | `id` is the only identity in snip-it and it is what its sync compares across devices. Re-keying an imported record would fork it from the copy another machine holds. |
| 1 → 2 | Delete removes the row. | Delete sets `deleted`; every listing excludes it; a re-created snippet gets a new id. | A tombstone is what snip-it syncs and what lets a delete survive an export and re-import. snip-it forbids reusing a deleted id. |
| 2 → 3 | Decision 13: "Compatibility is a codec, not a dependency" — codegg writes its own TOML reader and writer. | Compatibility is a **shared types-only crate** in the snip-it workspace, consumed as a git dependency pinned to a revision. | Revision 2 rejected a dependency on the grounds that the crate is unpublished and would put `ratatui`, `crossterm`, `arboard` and `keyring` in the daemon. Both halves are true only of the crate as it exists. Measured this turn: codegg already pins eight eggstack git dependencies, so a cross-repository pinned dependency is this repository's established pattern rather than a new horizon; and the part codegg actually shares — `Snippet`, `Snippets` and their alias table — needs `serde` and nothing else. |

Revision 1 was never accepted and neither was revision 2; each is revised in place rather than superseded by a second document.

## Context

`/snippet` needs a durable store for user-authored text. Three homes already exist in this tree, and each fails for a measured reason.

1. **The global config file.** The precedent exists: `commands/appearance.rs::commit_status_line` writes `[statusline]` into the global config beside the SQLite preference. It is the wrong precedent to extend. The config is JSONC — `codegg.example.jsonc` is an annotated example precisely because comments are expected — and `Config::save_global` rewrites the file, so every snippet edit would rewrite the user's annotated configuration. A body is arbitrary multi-line text, and one parse failure anywhere takes the whole configuration with it. Content does not belong beside policy.
2. **`user_preferences`.** Its module doc states the shape: "Kept intentionally tiny: two columns ... plus an `updated_at`". The statusline selection is capped at 512 bytes on purpose. It is the right store for a selection and the wrong one for a corpus of bodies.
3. **A frontend-local file.** `App::set_preferences` is refused in `AppMode::RemoteCore` because "the daemon owns storage". A corpus owned by the TUI would answer differently in standalone and in socket mode, and the desktop frontend would read a different set.

The daemon already owns SQLite in both modes, and the repository's rule is one writer per store.

The store question and the format question are separable. `eggstack/snip-it` (v1.4.1, Rust, MIT, same owner) already defines a snippet record and a TOML library dialect, and the decision owner's instruction is to adopt those semantics so the two tools can share a corpus instead of diverging.

**The record.** Eleven fields, read from `src/library/model.rs` at `9a8f9ee` (main, after v1.4.1): `id`, `description`, `output`, `tag` (a `Vec<String>` serialized under the key `tag`), `command`, `folders`, `favorite`, `created_at`, `updated_at`, `device_id`, `deleted`. `created_at` and `updated_at` are unix seconds. The container is `[[snippets]]` over a `Vec<Snippet>` plus a top-level `folders` array. `Snippet::new` rejects an empty or whitespace-only command or description; no length bound is stated in that model or in `architecture/library.md`.

**Field aliases.** `description` / `Description` / `name`; `command` / `Command` / `cmd`; `tag` / `Tag` / `Tags` / `tags`; `output` / `Output`; `id` / `Id` / `ID`; the container `[[snippets]]` / `[[Snippets]]`. Measured on the installed `snp 1.3.2`: capitalized field keys load, and `name` / `cmd` / `Tag` load.

**One container spelling per file.** A file that mixes `[[Snippets]]` and `[[snippets]]` fails to load (measured: exit code 0, no output, a side-car `snippets.toml.corrupt.bak`). A TOML syntax error fails the same way. An empty listing from `snp 1.3.2` therefore does not prove an empty library, and that is the behaviour this ADR refuses to copy.

**Identity.** `docs/IDENTITY_CONTRACT.md`: an `id` is opaque; a missing or duplicate id is repaired at load with a deterministic `legacy-<64 hex>` SHA-256 over the NUL-separated fields plus an occurrence index; every id the file already carries is reserved before a provisional id is minted; edit, move and export retain the id; delete sets `deleted` and retains it; re-create takes a new id; there is no content-based deduplication. A read does not rewrite a valid file (measured: `snp list` left the file's bytes unchanged).

**The synced subset.** The conflict fingerprint hashes `id`, `description`, `command`, `tags`, `created_at`, `updated_at`, `device_id` and `deleted`. `output`, `folders` and `favorite` are local-only. `output` has a second, tool-specific meaning: `snp run` treats a non-empty `output` as a stdout destination path.

**Variables.** A command may contain `<name>` or `<name=default>`, expanded by snip-it at run or selection.

**Version divergence.** The installed binary on this machine is `snp 1.3.2`, which has no `mcp`, `import`, `export` or `doctor` subcommand; those exist on main. This ADR adopts main's contract and treats 1.3.2 as an older reader.

**What is separable upstream, and what is not.** `src/library/model.rs` is 359 lines but holds `LibraryMeta`, `ResolvedLibrarySource`, `PrimaryState`, `LibraryIndexInspection` and `SequenceCursor` beside the two record types, so "move the module" is not the unit. `load_library` and `save_library` are not separable at all: `save_library` derives the sync state directory (`crate::config::derive_sync_state_dir`) and the transaction directory (`crate::local_data::transaction_dir`) and gates on an interrupted transaction (`crate::transaction::gate_mutation_on_interrupted_transactions`), so the save path is the store's machinery, not the format. `fix_invalid_toml_escapes` is a 687-line module. What is left, once the store and the repair are removed, is the record, the container and the alias table — which is exactly the part that drifts.

**Both repositories are already connected.** codegg pins eight eggstack git dependencies to explicit revisions (`eggup-core`, `eggup-acquisition`, `eggplan-codegg-compat`, `eggplan-core`, `eggplan-repo`, `eggwork-client`, `eggwork-core`, `eggpool-wire`) and consumes two published ones (`eggsact` 1.2.5, `eggfetch-core` 0.2.2). `docs/dependency-maintenance.md` states the practice: "Some external Git dependencies are pinned to revisions. Moving a pin requires review of the resulting API, feature graph, platform support, and security posture". A pinned cross-repository dependency is therefore this repository's normal mechanism, not an exception to argue for.

**Two frictions the shared crate must avoid.** codegg's policy is `edition = "2021"` and `rust-version = "1.89"`; snip-it's is `edition = "2024"` and `rust-version = "1.94"` with the toolchain pinned to 1.94. And the repositories are a TOML major apart: codegg declares `toml = "0.8"`, snip-it declares `toml = "1.1"`. Both frictions disappear if the shared crate carries only the types: it can declare 2021 and 1.89, and it need not depend on `toml` at all, because each repository can make its own TOML call against its own major. The contract is a semantic round trip, not byte-identical output.

**What a writable MCP surface would and would not buy.** `snp mcp serve` today is read-only stdio with `snippets_list`, `snippets_search` and `snippet_get`; it exposes `id`, `library`, `description`, `command`, `tags`, `folders` and `favorite` and deliberately not `output` or sync metadata. Making it writable is feasible and would be the safest way to write a *snip-it library*: the server would call the existing save path, which already holds the mutation gate, the transaction journal and the lock. It still would not give codegg a store: there is no revision or compare-and-set in the tool surface, the corpus lives in `~/.config/snp` rather than the daemon home, every operation would be a child process the daemon has to own and restart, and `/snippet` would be unusable for anyone who has not installed `snp`.

The interaction stays title-first by the owner's specification: the panel shows titles, the command with a space lists titles, and edit and delete select by title. But a title is user text that can be edited and can legitimately repeat, so a picker row addressed by title moves under the cursor. The title cannot be the key; the id is.

## Decision drivers

1. One writer per store.
2. Title-first interaction, with a stable identity underneath it.
3. Every bound enforced by a typed refusal, never by truncation.
4. Snippet text is content: it renders and inserts, and it never becomes a command, a path or an authority.
5. The same corpus in standalone and socket mode.
6. One corpus, not two dialects: a record codegg writes is a record `snp` can read, and the reverse.
7. A shared definition where sharing is cheap, and no second interpretation of the same file format.

## Considered options

### Option A — a daemon-owned table whose columns are snip-it's fields (chosen)

One row per record, the eleven snip-it fields plus two codegg-owned columns: `origin_library` and `revision`.

Benefits: one writer; the corpus survives a config rewrite; the revision gives the compare-and-set; a frontend reaches it through the core client in both modes; and the shape is already defined and tested by a sibling tool, so a record can cross between them without a translation table that only this repository understands.

Costs: a migration and the `STORAGE_LAYOUT_VERSION` bump ADR-0079 records for a schema change; three request variants; a wider record than revision 1 proposed, including three local-only fields the panel does not yet show.

Failure mode: a command large enough to bloat the store. Bound below, refused typed.

### Option B — the global config file

Benefit: no schema change; the statusline mirror already writes there.

Cost and failure mode: `save_global` rewrites the whole annotated file on every edit, and a snippet body can make the configuration unparsable. Rejected.

### Option C — one `user_preferences` key holding JSON

Benefit: no migration.

Cost and failure mode: the store is documented as tiny and its value parser is bounded at 512 bytes; a JSON corpus in one row defeats both. Rejected.

### Option D — a frontend-local file or directory

Benefit: no protocol change.

Cost and failure mode: refused at `App::set_preferences` in socket mode, so two frontends in two modes disagree and the desktop would not share the corpus. Rejected.

### Option E — files in the workspace (`.codegg/snippets/*.md`)

Benefit: greppable, portable, diffable, and a title can live in frontmatter.

Cost and failure mode: a snippet edit becomes a repository change the user must commit or ignore, and the corpus is unavailable in a directory that is not a repository — the first-launch case this repository now treats as first-class. Rejected for v1 and recorded as the natural successor if the owner asks for project-scoped snippets.

### Option F — adopt the `snip-it` crate as it exists, or drive `snp` as a subprocess

Benefit: no format work; snip-it's own loader is authoritative.

Cost and failure mode: the package's library half is not a published library and its single build carries `ratatui`, `crossterm`, `arboard`, `keyring`, `tonic`, `aes-gcm` and `argon2` with no feature split beyond `test-support`, so adopting it would put a TUI toolkit and a credential store inside the daemon. Driving `snp` as a subprocess makes every read a process spawn on a scheduler-owned path and still cannot serve a write through the daemon. Rejected — for the crate *as it exists*; Option H is the change that makes a crate adoption viable.

### Option G — keep a snip-it library file and let `snp` own it

Benefit: byte-for-byte interop by construction.

Cost and failure mode: a second writer beside the daemon, and `snp 1.3.2` answers a malformed file with an empty library and no error (measured), so the daemon could not distinguish "no snippets" from "the file was rejected" — exactly the fabricated-empty answer this repository forbids. Rejected for the store; the file survives as an import and export boundary (P005).

### Option H — change snip-it upstream so adoption becomes clean

Three candidate upstream changes, evaluated separately.

**H1 — publish the `snip-it` package as a library.** Rejected. The published artefact would be the whole crate: the library half re-exports TUI, clipboard, keyring and sync types, the manifest has one feature (`test-support`), and its declared MSRV is 1.94 against codegg's 1.89. Publishing it unchanged buys nothing Option F did not already reject; feature-gating half the crate to serve one consumer is more work than H2.

**H2 — add a types-only `snip-format` member to the snip-it workspace** (chosen for P005). snip-it is already a workspace (`members = ["snip-proto", "snip-sync"]`), so a third member is a manifest line and a directory. The member holds `Snippet`, `Snippets` and their serde alias table, declares `serde` as its only dependency, `edition = "2021"` and `rust-version = "1.89"`, and owns nothing else: no file I/O, no TOML call, no id repair, no store. snip-it keeps `load_library` and `save_library` and re-exports the types so its own call sites do not move. codegg consumes it as a git dependency pinned to a revision, beside the eight pins it already carries.

Benefit: the dialect becomes one definition compiled into both products. A field added upstream appears in codegg at the next pin bump instead of being silently absent from an export, and a wrong alias is a compile error rather than a fixture test that someone must remember to update. The ongoing cost is one reviewed pin bump, which `docs/dependency-maintenance.md` already defines.

Cost: work in a second repository before P005 can start; an obligation on snip-it to keep that crate dependency-light; a deliberate MSRV and edition exception inside snip-it (2021 / 1.89 in a 2024 / 1.94 workspace), which the crate's manifest must state with its reason; and a publication requirement — snip-it's own release depends on the crate by version and path, so `cargo publish -p snip-it` and `release-check.sh verify`'s packaging step fail until the crate exists on crates.io. The first release that includes it publishes the new crate once before the usual verification, which `RELEASING.md` now states.

**H3 — make `snp mcp serve` writable.** Rejected as the store, retained as a peer idea. The write path itself is cheap upstream because the save path already holds the mutation gate, the journal and the lock, but it cannot give codegg compare-and-set, daemon-home scope, or availability without `snp` installed — see the Context section. Nothing here forbids a later read-only integration: codegg is an MCP client, and a user who keeps a snip-it library could expose it to an agent through the existing three tools.

## Decision

1. **The record is snip-it's record.** Columns: `id` (TEXT primary key), `description` (TEXT), `command` (TEXT), `tag` (TEXT, a JSON array), `output` (TEXT), `folders` (TEXT, a JSON array), `favorite` (INTEGER, `0` or `1`), `created_at` (INTEGER, unix seconds), `updated_at` (INTEGER, unix seconds), `device_id` (TEXT), `deleted` (INTEGER, `0` or `1`). Two codegg-owned columns: `origin_library` (TEXT, the snip-it library name a record was imported from; empty otherwise) and `revision` (INTEGER, the compare-and-set token, never exported).
2. **`id` is the only identity.** A record created here gets a UUID v4 in canonical hyphenated form. An imported `id` is stored verbatim — including a `legacy-` digest — and is never rewritten, so a round trip preserves identity. A duplicate incoming `id` in one import is refused with the colliding id rather than silently re-keyed: the deterministic repair snip-it performs at load is its reader's behaviour, and this reader is strict. A file `snp` itself wrote cannot carry a duplicate id, because its loader repairs them before a save; a hand-edited file can.
3. **`description` is a label, not a key.** It is trimmed, must be non-empty, and may repeat. The picker addresses rows by `id` and shows `description`; two rows with the same label are distinguished by their tag list and a stable suffix of the id. A title-only path (`/snippet <title>`) that matches more than one record refuses with the count and the ids, mirroring snip-it's own ambiguity rule rather than picking one.
4. **Delete is a tombstone.** `deleted` is set; every list excludes it; the row keeps its id; a re-created snippet gets a new id. No purge path exists in this milestone.
5. **The daemon owns the store and the migration.** One `user_snippets` table, one migration, and the `STORAGE_LAYOUT_VERSION` bump ADR-0079 records for a schema change.
6. **Three additive requests.** `SnippetList` returns every non-deleted record with all eleven fields plus `revision`, bounded by the caps below, so one round trip feeds both the picker and insertion. `SnippetUpsert` carries `id: Option<String>` (absent means create), `description`, `command`, `tag`, `output`, `folders`, `favorite` and `expected_revision: Option<u64>`. `SnippetDelete` carries `id` and `expected_revision`. Each carries the existing request id, which is the idempotency handle the wire already uses.
7. **Bounds are refusals, and an admission bound is not an import bound.**
   - Store totals: at most 1000 records and at most 4 MiB of `command` bytes across them.
   - Admission (a record created or edited through the box): `description` 1 to 256 bytes, `command` 1 to 16 KiB of UTF-8 with no NUL, at most 64 tags of 1 to 32 bytes each.
   - Import: a record whose `command` exceeds 16 KiB, or which carries a NUL, is refused and named in the report while the rest of the file still imports. A `description` longer than 256 bytes is **not** refused on import — a label the box cannot type is still a label a library may hold — and the picker truncates it for display, never in storage.
   - Every refusal is typed and names the bound. Nothing is truncated into a store.
8. **Insertion is literal and frontend-owned.** The composer receives the stored `command` verbatim at the caret. The daemon never inserts, never renders and never interprets a body. A `<name>` or `<name=default>` placeholder is inserted verbatim and never expanded: snip-it expands at run or selection because a command has values there, and a prompt has none at insertion, so expansion would silently edit the user's text. Recorded as a deliberate divergence.
9. **A write is a compare-and-set on `revision`.** `SnippetUpsert` and `SnippetDelete` compare `expected_revision`; a mismatch is a typed conflict the frontend surfaces and resolves by re-listing. A create carries no revision and is idempotent through the request id. The writer sets `updated_at`; it is not the token, because snip-it timestamps are whole seconds and two edits can share one.
10. **A snippet paints as untrusted text.** A title or body shown in a row, a preview or a box is sanitised by the same rule as any other inline text (`clean_inline_text`), and is never interpolated into a shell command, a path or a prompt.
11. **Scope is the daemon home, and there is one implicit library.** Snippets are global, not per checkout. `origin_library` records the library name a record came from so an export can reconstruct libraries; the name `all` stays reserved, as snip-it reserves it for its cross-library scope. Project scope is not decided here; Option E is where it would go.
12. **`/snippet` stays a `FrontendEffect` command** in the shared catalog, like `/statusline`: its forms open a box. The box reaches the store through the core client. The title forms declare an argument source (ADR-0077), and a frontend that does not implement the source degrades to typing, as that ADR requires.
13. **Compatibility is one shared type, consumed by revision pin.** `snip-format` — the upstream member of Option H2, holding `Snippet`, `Snippets` and the alias table, `serde` as its only dependency, `edition = "2021"` and `rust-version = "1.89"` — is a git dependency of `codegg-core` pinned to a snip-it revision. It owns the record and the dialect; it does not own I/O, the TOML call (codegg keeps `toml 0.8` and snip-it keeps `toml 1.1`, so a semantic round trip is the contract and byte identity is not), id repair, libraries, backups, or the store. The pin moves only by a reviewed bump under `docs/dependency-maintenance.md`. The crate is publishable and is published ahead of the root package, because snip-it depends on it by version and path; codegg's own consumption is the pin, so codegg never waits on a crates.io release.
14. **The upstream change is a P005 prerequisite, not a P004 one.** The store and the box (P004) do not depend on `snip-format`; only the import and export surface does. If the owner declines H2, P005 falls back to a codegg-owned codec with pinned fixtures and a field-parity test — a recorded fallback, so the milestone cannot be held hostage by a second repository.

## Consequences

Positive: the corpus outlives a config rewrite; one writer; the desktop inherits the same store; the picker addresses rows by id while the user speaks in titles; the dialect is one definition rather than two readings of the same file; no UI or credential dependency reaches the daemon; and P004 can land before the upstream work.

Negative: a migration; three request variants to keep compatible; a record wider than revision 1 proposed, carrying three local-only fields the panel does not show yet; a strict reader refuses files `snp` would repair; the box must disambiguate labels instead of relying on uniqueness; `output` is preserved with a meaning this repository does not share; and the repository takes a ninth pinned eggstack dependency whose MSRV and edition are deliberately lower than its own workspace's.

Neutral: the catalog gains three forms and one argument source; no run, no scheduler, no writer fence, no tool contract. A future snip-it sync is not foreclosed: it would add `snip-proto`, and a new ADR would decide the protocol.

## Compatibility and migration

The request enum is tagged by type, so three new tags are additive. An older daemon refuses an unknown tag, which the frontend must render as "snippets unavailable" rather than as an empty corpus — an empty list is a claim. An older frontend never sends the new tags. The migration is forward-only, adds one table, and reinterprets no existing row.

A snip-it or pet library file is readable through the shared type plus codegg's own TOML call; a file that mixes container spellings, or is not valid TOML, is refused with a sentence — the case where `snp 1.3.2` fails silently. The store is not a snip-it library file: there is no second writer and no path where `snp` writes these tables.

## Security and reliability implications

- Every field is bounded and validated before it reaches storage.
- No path, no execution, no shell, no environment: a body is data at rest and text on screen. `output` is preserved as data and is never interpreted as `snp run`'s stdout destination — a divergence recorded because a shared corpus will carry values written for that meaning.
- A NUL is refused on admission and a control character is sanitised at paint, so a stored value cannot break a box's layout.
- The shared crate is a type definition with one dependency (`serde`); it adds no build script, no process and no I/O to the daemon, and the pin is reviewed like the eight that already exist.
- A concurrent write cannot silently win; the revision is the token.
- Losing the store must not make a launch fail: a failed list renders a sentence and the panel section stays absent, never a fabricated zero.

## Verification

- a store test for each bound (1000 records, 16 KiB command, 4 MiB total, 256-byte description on admission), each expecting a typed refusal;
- an import test where an over-long description is stored and displayed truncated, and a 16 KiB command is refused by record while its siblings import;
- an id-preservation test: an imported `legacy-` digest is returned unchanged by `SnippetList` and by an export round trip;
- a duplicate-label test: two records with the same `description` list, select independently by `id`, and a title-only resolution refuses with the count;
- a duplicate-id import test expecting the colliding id in the refusal;
- a tombstone test: delete hides the row, keeps the id, and a re-create does not reuse it;
- a dialect test: for each of the eleven fields, a fixture that sets only that field parses through `snip_format::Snippet` into a stored row and back, and an unknown key in a fixture is ignored rather than fatal;
- a refusal test: a file that mixes `[[Snippets]]` and `[[snippets]]` produces a typed sentence, naming `snp 1.3.2`'s silent empty listing as the behaviour being refused;
- a compare-and-set conflict test for edit and for delete;
- a migration test that opens a pre-migration pool, migrates, writes, reopens and reads the same record;
- a restart test: write through the client, restart the daemon, list, see the record;
- a paint test: a title containing a newline and a control character renders one bounded row;
- a frontend test: an unknown-request refusal renders "snippets unavailable", not an empty list.

## Supersession

Revision 3 supersedes revisions 1 and 2 of this ADR; neither was accepted. If a later decision makes snippets project-scoped, that decision supersedes Decision 11 and the rest of this ADR stands. Decision 14 is the escape hatch: if `snip-format` is not built, the codec fallback supersedes Decision 13 alone. Decision 13 was reaffirmed by the owner on 2026-12-04, after `snip-format 0.1.0` was published: a crates.io version dependency was offered and declined, so the revision pin stands and nothing in this ADR is superseded by that publication.

## Source verification

2026-12-04 — read `eggstack/snip-it` at `9a8f9ee` (main, v1.4.1): `Cargo.toml` (workspace members, `edition 2024`, `rust-version 1.94`, `toml 1.1`, single `test-support` feature), `snip-proto/Cargo.toml`, `src/lib.rs`, `src/library/model.rs`, `src/library/persistence.rs` (`load_library`, `save_library` and the mutation-gate imports), `src/error.rs`, `docs/IDENTITY_CONTRACT.md`, `docs/PUBLIC_API.md`, `docs/PET_COMPATIBILITY.md`, `docs/MCP.md`, `docs/JSON_SCHEMAS.md`, `architecture/mcp.md`, `architecture/library.md`, `snippets.example.toml`, `tests/fixtures/snip_it_native.toml`, `tests/fixtures/canonical_pet.toml`, and the module sizes from `wc -l` (`model.rs` 359, `persistence.rs` 499, `utils/toml_helpers.rs` 687, `mcp/tools.rs` 297). Ran the installed `snp 1.3.2` in an isolated HOME against twelve handwritten files (alias, container-case, tombstone, duplicate-label and syntax-error variants). Codegg facts read at `7ea5d47b7`: `Cargo.toml` (workspace members, `edition 2021`, `rust-version 1.89`, `toml 0.8`, `eggsact` 1.2.5, `eggfetch-core` 0.2.2, and the eight pinned eggstack git dependencies), `docs/dependency-maintenance.md`, `crates/codegg-core/Cargo.toml` and `crates/codegg-core/src/storage/preferences.rs`. A crates.io API probe returned no body, so snip-it's publication state rests on its own `docs/PUBLIC_API.md` rather than on an independent query. Read for the upstream build: `RELEASING.md` (the four-crate publish order and the bootstrap rule), `scripts/release-check.sh` (accepted crate names and the `cargo package` list) and the `[workspace]` members in `Cargo.toml`. The upstream build was then committed and pushed: `eggstack/snip-it` `0e44178188be61984a288298ecc092bbc94bbdde` on `main`, confirmed by `git ls-remote origin refs/heads/main`, and that exact revision was compiled from a clean consumer outside both workspaces (`cargo check` exit 0; `cargo tree --edges normal` resolves `snip-format v0.1.0` with `serde` only). `snip-format 0.1.0` was published to crates.io on 2026-12-04: `cargo package -p snip-it --list` exits 0 and a clean consumer resolves both the revision pin and the version dependency `snip-format = "0.1"`. Decision 13's mechanism is unchanged — codegg consumes the pin — so publication satisfies the bootstrap rule `RELEASING.md` records rather than replacing the pin.
