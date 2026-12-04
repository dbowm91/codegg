# Session Panel Milestone P005 — snip-it interop: one shared type, import and export

Status: proposed — ADR-0081 accepted 2026-12-04; the upstream crate is pushed and published; one hard dependency open (P004)
Repository baseline: `7ea5d47b7`

Source roadmap: `plans/subsystems/session-panel-information-and-snippet-addendum.md` §7 P005
Long-term requirements:

- `plans/000-long-term-specification.md` §4.2 (Explicit ownership)
- `plans/000-long-term-specification.md` §26 (Reliability and recovery)
- `docs/dependency-maintenance.md` — the pin-review practice this dependency joins

Applicable ADRs:

- ADR-0081 Decision 13 — compatibility is one shared type, consumed by revision pin. Accepted 2026-12-04.
- ADR-0081 Decision 14 — this milestone is the only consumer; a declined upstream change falls back to a codegg-owned codec.
- ADR-0081 Decisions 1 and 2 — the eleven fields and `id`-only identity are what "preserved" means here.

Primary class: capability, compatibility. Cross-repository.

## 1. Objective

Make the snippet record one definition compiled into both products, and move a corpus between `snp` and this daemon without losing a field: import reads a snip-it library file into the daemon store, export writes the store back in a form snip-it reads, and every refused record is named with the field that refused it.

## 2. Consumption mechanism — the revision pin, reaffirmed 2026-12-04

ADR-0081 Decision 13, accepted 2026-12-04, fixes the mechanism: `snip-format` is a **git dependency pinned to a revision**, and codegg never waits on a crates.io release. The pin resolves today:

    snip-format = { git = "https://github.com/eggstack/snip-it.git", rev = "0e44178188be61984a288298ecc092bbc94bbdde" }

Publication adds a second, newly possible mechanism: a **version** dependency (`snip-format = "0.1.0"`). That is a different contract rather than an implementation detail — a version dependency moves the bump onto registry resolution instead of a reviewed revision, and changes what "the same code" means when the two repositories disagree. Switching would supersede Decision 13, and that is an owner decision. The plan therefore specifies the pin, and keeps the dependency line isolated in `crates/codegg-core/Cargo.toml` so a switch is one line plus a superseding record.

State, 2026-12-04: `snip-format 0.1.0` is published to crates.io, and both mechanisms resolve from a clean consumer — the revision pin at `0e44178` and the version dependency `snip-format = "0.1"`, each pulling `serde` only. The owner was offered the choice once the crate was published and kept the pin on 2026-12-04, so Decision 13 stands unsuperseded: the version dependency stays available and unadopted, and this milestone implements the pin.

## 3. Current implementation evidence

Upstream, measured at `0e44178`:

- `snip-format/Cargo.toml` declares `edition = "2021"`, `rust-version = "1.89"`, `serde` as its only dependency, and `toml = "1.1"` as a dev-dependency only; `cargo tree --edges normal` from a clean consumer resolves `snip-format v0.1.0` and `serde`, and nothing else.
- `snip-format/src/lib.rs` holds `Snippet`, `Snippets`, `Snippet::new`, `SnippetError` with `title()` and `detail()`, and `unix_now()`, with the eleven fields and the alias table; `cargo test -p snip-format` is 11 passed.
- `src/library/model.rs` re-exports the types and converts `SnippetError` into `SnipError` so the rendered messages do not move; `src/sync_commands.rs` converts a record to `ProtoSnippet` through `to_proto_snippet`, because a foreign type cannot carry the `From` impl the orphan rule used to allow.
- snip-it's own suite is 1248 passed, 8 ignored, with the re-export in place.

In this repository:

- `toml 0.8` is the workspace's TOML, while snip-it's root uses `toml 1.1`. The contract is therefore a **semantic** round trip, never byte identity.
- `crates/codegg-core/Cargo.toml` already pins one eggstack dependency by revision (`eggpool-model-routing`), so the mechanism has a local precedent; the root package carries the other pins.
- Measured against the installed `snp 1.3.2` in an isolated HOME: capitalized keys load; a file mixing `[[Snippets]]` and `[[snippets]]` fails **silently** (exit 0, no output, `snippets.toml.corrupt.bak`), as does invalid TOML; a valid read does not rewrite the file.
- `docs/PUBLIC_API.md` in snip-it states that the package is not published as a library, which is why the crate exists rather than a dependency on the root.

## 4. Invariants that must not regress

1. An imported `id` is stored verbatim, including a `legacy-` digest. Only a record created here gets a UUID v4.
2. A duplicate incoming `id` is refused with the id; it is never silently re-keyed.
3. An unknown key is ignored, not fatal.
4. An over-bound record is refused **by name** while its siblings still import. A description longer than 256 bytes is not refused on import: a label the box cannot type is still a label a library may hold.
5. `output` is preserved as data and never interpreted.
6. No subprocess, no `snp` invocation at runtime. The reader is this repository's.
7. Export is judged by re-importing to the same record set, not by byte equality.
8. Import never partially commits a record: a refused record is absent, not half-written.
9. The store is not a snip-it library file. There is no second writer and no path where `snp` writes these rows.

## 5. Scope

In:

- the pinned dependency in `codegg-core`;
- an import entry point and an export entry point, with a report type;
- the `/snippet import` and `/snippet export` forms, and their catalog entries;
- pinned fixtures for a `snp 1.3.2` library, a main-branch library, the mixed-container file and an over-bound record;
- the field-parity test over the eleven fields;
- the docs and the receipt.

Out:

- sync, encryption, `snip-proto` and library registry management;
- a live `snp` dependency in CI;
- rewriting the store from a file that snip-it also writes;
- a third TOML dialect.

## 6. Required production changes

- `crates/codegg-core/Cargo.toml` — the pin, with the comment style the existing pin uses.
- `crates/codegg-core/src/snippets/codec.rs` — new: read and write through `toml 0.8` over `snip_format::Snippets`, with the bounds and the refusal report.
- `crates/codegg-core/src/snippets/` — the import and export entry points that call the store.
- `crates/codegg-core/src/command_catalog.rs` — `import` and `export` forms on the `/snippet` descriptor, each with its path argument declared.
- `crates/codegg-tui/src/commands/snippet.rs` — the two dispatch arms and their report rendering.
- The daemon dispatcher — two arms, so the file is read by the process that owns the store.
- `tests/fixtures/` — the four pinned files.

## 7. Ordered work packages

### A. The dependency

Intent: the type is compiled in, and nothing else comes with it.

Changes: the pin.

Acceptance: `cargo tree -p codegg-core --edges normal` shows `snip-format` and `serde` and no TUI toolkit crate; `cargo check -p codegg-core` passes; a test names the type so the pin is exercised by the suite, not only by resolution.

### B. The reader

Intent: one reading of the file, strict where `snp` is silent.

Changes: the codec's read path and the report.

Acceptance: a `snp 1.3.2` fixture imports with all eleven fields; a main-branch fixture imports identically; a mixed-container fixture is refused with a sentence naming that `snp 1.3.2` fails silently on it; invalid TOML is refused with a sentence; an unknown key is ignored; a duplicate id is refused with the id.

### C. The writer

Intent: a file snip-it reads, judged semantically.

Changes: the export path.

Acceptance: an export of a three-record store re-imports to an identical record set, including ids, tags and tombstones; byte equality is never asserted; an export refuses to overwrite an existing file unless the path is confirmed.

### D. The entry points and the report

Intent: a user sees which records were refused and why, not a count.

Changes: the two daemon arms and the frontend rendering.

Acceptance: a partial import commits the accepted records and names every refusal with its field and bound; a failed read commits nothing; the report is bounded and says how many were imported, refused and skipped.

### E. The forms

Intent: both directions reachable from `/snippet`, with the path declared as an argument.

Changes: the catalog forms and the dispatch.

Acceptance: a catalog test that both forms exist with their hints; a test that a missing path refuses with a sentence rather than reading a default file.

### F. Docs and receipt

Changes: `docs/tui.md`, `docs/cli.md`, `architecture/session.md` (the codec's bounds and the semantic-round-trip rule), `docs/dependency-maintenance.md` (the pin's next review); the receipt.

Acceptance: a receipt with an isolated-HOME `snp` library imported and exported, and the report output.

## 8. Failure, cancellation, restart and contention semantics

- A refused record does not roll back its siblings; the import report lists it and the accepted records stay.
- A failed file read leaves the store unchanged.
- An export that cannot write leaves the store unchanged and reports the path.
- A restart loses nothing: the store is durable and the files are the user's.
- Import and export both go through the daemon, so they are serialised with the box's writes by the store's own compare-and-set.
- A file edited while it is being read is a file-level race the reader must report as a refusal, not as a partial import.

## 9. Compatibility and migration

- The pin moves only by a reviewed bump under `docs/dependency-maintenance.md`; a bump that changes the record shape is a migration, not a dependency refresh.
- `snip-format` is publishable and is published ahead of the snip-it root package; codegg's consumption is the pin, so codegg does not wait on a registry.
- The crate's declared `rust-version = "1.89"` matches this workspace's floor. It is **declared and not yet proven**: no 1.89 toolchain has been run against it. Closure evidence must record that as not verified rather than as passing.
- Export targets the dialect snip-it reads; a snip-it version that changes the container spelling is caught by the mixed-container fixture, not by a byte comparison.

## 10. Required tests

Focused:

- the field-parity test: for each of the eleven fields, a fixture that sets only that field, read into a stored row and back;
- the alias table: `description`/`name`, `command`/`cmd`, `tag`/`tags`/`Tags`, `output`, `id`/`Id`/`ID`;
- the mixed-container refusal, with the sentence;
- the duplicate-id refusal, with the id;
- the over-bound refusal by name with its siblings still imported;
- the unknown-key ignore.

Integration:

- import a `snp 1.3.2` fixture, restart the daemon, list, see the records;
- export, then re-import into an empty store, and compare the record sets;
- a partial import, with the report naming both outcomes.

Non-regression:

- P004's store tests unchanged;
- the catalog tests unchanged apart from the two new forms.

## 11. Required verification commands

    cargo test -p codegg-core --lib snippets
    cargo test -p codegg-core --lib command_catalog
    cargo test -p codegg-tui --lib snippet
    cargo tree -p codegg-core --edges normal
    cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc
    scripts/verify.sh quick
    scripts/verify.sh scoped

Report each command's actual result. A command not run is reported as not run. The upstream crate's own commands are snip-it's, not this repository's, and are reported separately.

## 12. Documentation updates

- `docs/cli.md` — the import and export forms, the report, and what is refused.
- `docs/tui.md` — the same from the box, if the box reaches them.
- `architecture/session.md` — the codec's bounds, the semantic-round-trip rule and the strict-reader divergence from `snp`.
- `docs/dependency-maintenance.md` — the pin's review entry and its revision.
- `plans/adrs/ADR-0081-user-snippets-are-a-daemon-owned-store.md` — no edit; this milestone implements Decision 13 as written.

## 13. Acceptance criteria

1. A library written by `snp 1.3.2` imports with every one of the eleven fields preserved.
2. A library written by snip-it's main branch imports identically.
3. An unknown key is ignored rather than fatal.
4. Imported ids are unchanged, including a `legacy-` id.
5. Duplicate descriptions are accepted; a duplicate id is refused with the id.
6. A file mixing container spellings is refused with a sentence, where `snp 1.3.2` is silent.
7. An over-bound record is refused by name while its siblings import.
8. Export re-imports to an identical record set.
9. `cargo tree` shows `snip-format` with `serde` only.
10. The 1.89 floor is reported as declared and unproven unless a 1.89 toolchain has actually run.
11. No test or binary invokes `snp`.

## 14. Stop conditions

Report rather than proceed if:

- the pin cannot resolve without a credential or a network the build does not have. Stop and report the resolution error; do not vendor a copy.
- the crate's MSRV turns out to exceed this workspace's floor. Stop: that is an upstream change, not a codegg workaround.
- a field cannot round trip through codegg's `toml 0.8` without loss. Stop and quote the field and the value.
- the store's schema cannot represent a field the record carries. Stop and propose the migration rather than dropping the field.
- the owner asks for a version dependency instead of the pin. Stop this plan's dependency package and take the supersession first.

## 15. Closure evidence required

- the test names and results for §10 with the exact commands from §11;
- the upstream receipt: the crate's revision, its test count and `cargo tree` output, quoted from snip-it's own run;
- the 1.89 question answered as measured, including "not run" if it was not;
- a stored receipt of one import and one export from an isolated daemon home;
- a closure record at `plans/closure/session-panel-information-and-snippet/005-status.md`.

## 16. Handoff notes

- The crate is a type definition, not a library: it has no I/O, no TOML call and no id repair. Do not add any of those to it; the repair snip-it performs at load is *its reader's* behaviour, and this reader is deliberately strict.
- The orphan rule is why `to_proto_snippet` exists upstream. Do not reintroduce a `From` impl for a foreign type here either.
- `docs/PUBLIC_API.md` is snip-it's statement about its root package, not about `snip-format`.
- Run the upstream commands in snip-it's own checkout, with its own toolchain, and report them as upstream evidence. Do not run `cargo publish` from this repository.
