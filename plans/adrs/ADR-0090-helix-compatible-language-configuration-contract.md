# ADR-0090: A Helix-compatible language-configuration contract

Status: accepted

Date: 2026-12-11

Accepted: 2026-12-11

Decision owners: repository owner (David Bowman), who chose Option A on 2026-12-11.

Related specification sections:

- `plans/000-long-term-specification.md` §4 — an execution node is authoritative for
  its own LSP servers and its own workspace paths. This decision changes how a
  language and its server are *declared*; it moves no execution and no root.
- `plans/000-long-term-specification.md` §24 — protocol and storage requirements. This
  decision adds no wire surface and no storage surface.
- `plans/001-terminology-and-domain-model.md` §3 — deployment terms, where an execution
  node owns its LSP servers, and §9 — asset and interoperability terms.

Affected subsystem roadmaps:

- `plans/subsystems/config-declared-languages-roadmap.md`

## Context

CodeGG ships 42 language-server definitions as compile-time data in
`crates/egglsp/src/server.rs`, and every resolution step is written against that data's
**shape**, not merely its content:

- `server::find_server`, `find_server_for_language`, `servers_for_extension` and
  `find_server_for_extension` all return `&'static LspServerDef`.
- `language::extension_to_language_id` is a long `match`, `detect_language` returns
  `Option<&'static str>`, and `language_id_to_server_id` answers only for built-ins.
- `service::resolve_launch_spec` takes `server: &'static LspServerDef` and reads
  `server.args`, `server.languages` and `server.extensions` from it.
- `root::ROOT_MARKERS` is one static list shared by every language.

A user therefore cannot add a language at all — neither a language CodeGG does
not know, nor a new file type for one it does. `LspRule::Active` carries an
`extensions` field in both `crates/egglsp/src/config.rs` and
`crates/codegg-config/src/schema.rs`, `docs/LSP.md` tells operators to set it, and no
production code reads it. The evidence for that statement is the read-only LSP
review delivered against `58a98df44`.

The repository already contains the shape this decision adopts. The editor's
keymap is a **Helix-format TOML file** — `editor.toml`, with
`[keys.normal.space.q]`-style nested tables — parsed by
`crates/codegg-config/src/editor.rs`, discovered by
`paths::global_editor_config_path` and `paths::find_project_editor_config_from`,
layered shipped defaults → global → project, and merged with per-key
replacement. A layer that fails to parse is **reported** in
`LoadedEditorConfig::problems` and never raised, so a broken file degrades to
the defaults with a message instead of taking the surface down. A language file
is the same kind of artifact, and Helix's own name for it is `languages.toml`.

## Decision drivers

- A user must be able to add a language, and a file type, without a rebuild.
- A file a Helix user already has must load. Sharing "some of the syntax" is not
  sharing: a half-compatible grammar produces files that parse and do nothing.
- Which server handles a given file must have exactly one authority. A second
  extension table beside the compiled one is the defect, not the fix.
- A declaration that does not take effect must say so. The compiled-table path is
  silent today, and `AssetRegistry::build`'s double-join — where a missing root was
  skipped with no diagnostic and every global skill vanished — is the same class
  of failure.
- The project layer is untrusted input.

## Considered options

### Option A — a Helix `languages.toml`, three layers, Helix merge semantics

A separate TOML file, in Helix's grammar, at
`<config dir>/codegg/languages.toml` and `.codegg/languages.toml`, layered over a base
layer built from the compiled definitions.

Benefits: the operator's mental model and their existing files transfer; the
loader mirrors `editor.rs`, so the editor-adjacent surface has one configuration
idiom rather than two; the daemon's YAML/JSONC schema gains no untagged-shape
risk; and the merge rule is decided by an external implementation rather than
invented here, which is what makes the compatibility claim checkable.

Costs: two configuration formats in the product (YAML/JSONC for the daemon, TOML
for the editor-adjacent files) — a real cost, and the reason Option B was
considered; a new `globset` edge in two crates; and the merge-by-name rule means
an operator extending a built-in language restates the field they touch.

### Option B — Helix-shaped keys in the daemon configuration

`languages:` and `language-servers:` keys in the YAML/JSONC configuration, using the
same words.

Benefits: one file, one format, and the existing layer merge.

Costs: the daemon schema carries untagged enums whose wrong shape silently
discards the whole file — `codegg.example.jsonc` warns about exactly this — so a
Helix-shaped table with one mistyped field fails worse than a parse error, which
is the opposite of what a compatibility contract should do. It also cannot be
expressed so that a Helix file can be pasted in, and it restates the layering
rule `editor.rs` already implements. Rejected.

### Option C — make `LspRule::Active.extensions` work and change nothing else

The smallest change that makes `docs/LSP.md` true.

Benefits: no new file, no new format, no new dependency.

Costs: it attaches a file type to a **server**, so it cannot express a language
CodeGG does not know, a language id distinct from the server, or root markers;
and it creates a second declaration place for file types the moment a language
file exists. It fixes a documentation lie and answers none of the request.
Rejected as a stand-alone option; the field is deleted under the Decision
instead.

## Decision

Adopt **Option A**. The contract, as numbered rules:

**R1 — File and layers.** Language configuration lives in `languages.toml`. Three
layers, in increasing priority: the compiled base layer,
`<config dir>/codegg/languages.toml`, `.codegg/languages.toml`. A layer that cannot be
read is reported and skipped; it never prevents another layer from applying. The
base layer is **not** converted into a shipped TOML asset: it stays the existing
42 definitions, because they carry a download specification the format has no key
for and because they are the layer the compatibility profiles and guards already
pin.

**R2 — Grammar.** The accepted grammar is Helix's: `[[language]]` with `name`,
`language-id`, `file-types`, `roots`, `shebangs`, `comment-tokens`,
`block-comment-tokens` and `language-servers`; and
`[language-server.<name>]` with `command`, `args`, `config`, `timeout`,
`environment` and `required-root-patterns`. The historical spelling
`comment-token` (singular) is accepted as an alias, because Helix accepts it.

**R3 — Merge.** Helix's own semantics, which are a depth-limited TOML merge
(`helix-loader`'s `merge_toml_values`, applied at depth 3): `[[language]]` entries are
matched **by `name`**; a matched pair merges field by field; a field the higher
layer states **replaces** the lower layer's value, and that includes an array
such as `file-types`, which is therefore replaced rather than appended to.
`[language-server.<name>]` merges the same way. A language or server that no lower
layer names is added.

**R4 — Identity.** `name` is the language's identity: what detection answers,
what the catalog is keyed by, and what every report names. `language-id` is the
string sent as `textDocument/didOpen`'s `languageId`, defaulting to `name`. These
are two facts, and the current code conflates them:
`extension_to_language_id` returns the wire id and
`language_id_to_server_id` then finds a server by it. The split is a correctness
change and must be asserted by a test rather than assumed from the type.

**R5 — File types.** A `file-types` entry is either an extension string or a
table `{ glob = "..." }`. Precedence is Helix's: **globs first, matched against
the whole path**, then extensions. Globs are Unix-style on every platform, and a
relative glob that does not already begin with a glob prefix is treated as
`*/<glob>` so it matches at any depth. Extensions match case-insensitively, as
`extension_to_language_id` already does.

**R6 — Roots.** A language's `roots` are marker names consulted for that language
ahead of the shared `ROOT_MARKERS` list. Root selection stays "nearest ancestor
containing a marker", unchanged.

**R7 — Server binding.** `language-servers` is an ordered list whose entries are
a server name or `{ name = "...", only-features = [...] }` /
`{ name = "...", except-features = [...] }`. Until milestone M002, the first
entry naming a declared, enabled server is the language's server and the
remaining entries are **reported as unused** — using the first silently would be
the same defect as a dead field. Where a language declares
`language-servers`, that order is authoritative for its file types; where no
order is declared, today's behaviour including the `Ambiguous` verdict is
unchanged.

**R8 — The project layer cannot change how a process runs.** A
`.codegg/languages.toml` may declare languages, and may add or change
`file-types`, `roots`, `comment-tokens` and `block-comment-tokens` on any
language, including a built-in one. It may **not** state `command`, `args`,
`environment`, `config`, `timeout` or `required-root-patterns` on any server:
such a key is refused with a report naming the file, the server and the key, and
the remainder of the layer still applies. Naming a server that the global or base
layer declares is allowed, because its command did not come from the project.
This is narrower than Helix, which gates its whole project layer behind workspace
trust; CodeGG has no local workspace-trust mechanism today — S002 of the
sessionless-IDE line is planning a durable per-project `agent_trust` field — so
the rule is stated as a refusal rather than as a promise to gate the layer later.
Widening it is a new decision, not an edit to this one.

**R9 — Accepted and unused keys.** Helix keys that CodeGG has no subsystem for
are **accepted and reported as unused**, never errors: `scope`, `grammar`,
`injection-regex`, `formatter`, `auto-format`, `code-actions-on-save`,
`soft-wrap`, `text-width`, `rulers`, `path-completion`,
`workspace-lsp-roots`, `persistent-diagnostic-sources`, `diagnostic-severity`,
`indent`, and the `format` sub-table of `config`. `shebangs` is accepted and
reported as unused in this line, because detection is path-only today and reading
a file's head on every detection call is a separate decision. A key that is
neither implemented nor on that list is reported as **unknown**. The list is the
difference between "a Helix key we ignore" and "a typo", and without it a
misspelled key would disable a language silently.

**R10 — One authority.** The compiled definitions and the static extension table
become the **base layer of one catalog**, built once. Every resolution —
detection, server lookup, launch specification, root markers — reads that
catalog. No free function may answer "which server handles this file" outside it,
and no second extension table may appear.

**R11 — `extensions` is deleted.** `LspRule::Active.extensions` is removed from both
`crates/egglsp/src/config.rs` and `crates/codegg-config/src/schema.rs`, and
`docs/LSP.md` stops advertising it. Only that field is removed:
`FormatterRule::extensions` lives in the same schema file, belongs to the
formatter, and is untouched. The test fixture that sets the LSP field is updated with
it. It never worked; a configuration that states
it keeps parsing, because `LspRule` is untagged and ignores fields it does not
know, so nothing breaks and nothing is left claiming a capability that does not
exist. Adding a file type is `file-types` in `languages.toml`.

**R12 — No hot reload.** A change to `languages.toml` takes effect on the next
service construction. Reloading a live catalog would have to reconcile running
servers, cache keys and in-flight reads, which is a different decision.

## Consequences

### Positive

- A language can be added without a rebuild, which is the whole request.
- A Helix file loads, so the shared syntax is a contract rather than an
  aspiration.
- Detection, launch and roots answer from one place, which removes the class of
  defect where the report, the tool and the editor disagree about a file.
- `docs/LSP.md` stops promising a capability that does not exist.
- No storage migration and no wire change: the catalog is built from files and
  passed through the existing construction seam.

### Negative

- Two configuration formats in the product. Justified by `editor.toml` already
  existing, and recorded so that a later reader does not "unify" them without
  first noticing that the merge semantics are Helix's, not the daemon's.
- An operator extending a built-in language must restate the field they change,
  because `file-types` replaces. The mitigation is that the report prints the
  **effective** file types, so the result is visible rather than inferred.
- `globset` becomes a dependency of `egglsp` and of `codegg-config`. It is
  already a workspace dependency used by the permission matcher and the glob
  tool.
- `detect_language` and its callers stop being `&'static`. The ripple is real and
  is the largest part of milestone M001.

### Neutral or deferred

- Multiple servers with per-feature narrowing (M002); comment tokens reaching the
  editor's comment toggle (M003); `shebangs` detection; `timeout`;
  `required-root-patterns`; `workspace-lsp-roots`; and hot reload are each
  deferred and named.
- Widening the project layer behind a trust field waits on S002.

## Compatibility and migration

- The `lsp` key keeps exactly its present meaning: `false`, or a map keyed by
  built-in server id, with `command`, `env`, `initialization`,
  `workspace_configuration`, `restart` and `disabled` behaving as they
  do today. A `languages.toml` need not exist, and its absence changes nothing.
- With no `languages.toml` present the catalog must be behaviourally
  indistinguishable from today's. The strongest available evidence is to declare
  an already-supported language through the new file and prove identical
  real-server behaviour, which is required of M001.
- `extensions` is removed, not deprecated. A configuration that states it
  parses and is ignored, exactly as it is ignored today.
- No migration is required for any file, database or protocol version.

## Security and reliability implications

- The project layer names no executable (R8). Without that rule, cloning a
  repository could start a process; with it, the only thing a repository can
  change is which existing server sees its files.
- Command resolution is unchanged: `resolve_configured_command` and
  `download::ensure_server_binary`. A configured server is still launched by the
  daemon or the standalone process, never by a frontend.
- An LSP server is not a tool call, so a configured language creates no
  permission prompt and no approval record. The report is therefore the only
  place an operator can see what their file did, which is why R9 and the report
  work package are part of the contract rather than polish.
- The catalog is immutable after construction: no new lock ordering, and no new
  failure mode inside a running turn.
- A malformed glob is refused at parse time rather than compiled per call, so a
  bad pattern cannot become a per-file cost.

## Verification

- A test declares a language CodeGG does not know, through a `languages.toml`, and
  obtains a launch specification for its server.
- A test declares a language CodeGG does know with a changed `file-types` list
  and asserts the field replaced rather than appended to the base list.
- A test asserts glob-over-extension precedence and the `*/` prefix rule, using
  the three glob forms Helix documents.
- A test asserts the project layer's `command`/`args`/`environment` refusal,
  and that the other keys of the same layer still apply.
- A test asserts an unknown key and a known-unused key produce different
  reports.
- A test asserts `name` and `language-id` diverge on the wire.
- A real-server test proves a built-in language declared through the new file
  behaves exactly as before.
- The report answers, for one file, the language resolved, the file type that
  matched, the server, and every unused or refused key.

## Acceptance record

Decision: **Option A accepted**, 2026-12-11, by the repository owner (David
Bowman), recorded immediately after the roadmap and the plan that depend on it
were written and reviewed.

The review performed before acceptance, against `58a98df44`, corrected three
things that this record now states:

- The compiled table holds **42** definitions, counted in
  `server_definitions` rather than recalled.
- `crates/codegg-config/src/schema.rs` carries **two** `extensions` fields.
  The one on `FormatterRule` belongs to the formatter and is not part of
  R11; only `LspRule::Active`'s field and the one `egglsp` fixture
  that sets it are removed. Without this note an implementer would delete the
  wrong field and break formatters.
- `ADR-0090` was unused on every local branch — `git log --all --
  plans/adrs/ADR-0090*` is empty — so the number is allocated rather than
  shared.

It authorizes **M001** at
`plans/implementation/config-declared-languages/001-languages-toml-and-the-language-catalog.md`
and nothing else. It does not authorize M002 (ordered multi-server routing) or
M003 (comment tokens in the editor), which were defined in the roadmap and, when
this record was written, deliberately undrafted; it does not widen the project layer, which still waits on
a per-project trust mechanism; it does not permit hot reload; and it does not
retire the compiled table in favour of a shipped asset.

**Amendment, 2026-12-11.** After this record was written the owner asked for both
milestones to be drafted, and they are:
`plans/implementation/config-declared-languages/002-ordered-servers-and-per-feature-routing.md`
and
`plans/implementation/config-declared-languages/003-comment-tokens-in-the-editor.md`,
each at status `proposed — blocked on M001`. Drafting is not authorization, and
that is why both plans say so in their status lines: this ADR still authorizes M001
and nothing else, neither plan may be handed off on the strength of its plan
existing, and neither may start until M001 is implemented **and** a later decision
authorizes it. The sentence above is read in the past tense because it describes
what was true when the owner accepted the contract, not what is true now.

Acceptance is of the **contract**, not of an implementation. Every rule above
still needs its own evidence, and the plan's stop conditions are live.

## Supersession

None. This decision does not amend ADR-0056 (the daemon LSP command and runtime
control surface), ADR-0012 (the native LSP read surface), ADR-0008 (preview apply
authorization and runtime ownership), ADR-0034 (the editor syntax-tree
dependency) or ADR-0084 (config-declared provider connections), and it does not
make any of their contracts a configuration concern.

## Source verification

Re-verified 2026-12-11 while accepting: the 42-definition count in `server_definitions`,
that the two `extensions` fields belong to different structs, and that no branch
allocates ADR-0090.

**2026-12-11** — read-only against the working tree at `58a98df44`:

- The compile-time shape is verified at source: `crates/egglsp/src/server.rs`
  (`server_definitions`, `find_server`, `servers_for_extension`),
  `crates/egglsp/src/language.rs`, `crates/egglsp/src/service.rs`
  (`resolve_launch_spec` and the two `language_id_to_server_id` call
  sites) and `crates/egglsp/src/root.rs` (`ROOT_MARKERS`).
- `LspRule::Active.extensions` is present at
  `crates/egglsp/src/config.rs` and `crates/codegg-config/src/schema.rs` and is
  read by no production path; `docs/LSP.md` advertises it.
- The layered-TOML precedent is verified at
  `crates/codegg-config/src/editor.rs` (`parse_editor_config`,
  `load_editor_config`, `LoadedEditorConfig::problems`) and its shipped
  default `crates/codegg-tui/assets/editor.toml`.
- The single construction seam is verified at `src/lsp/mod.rs`
  (`config_lsp_to_egglsp`, `configured_service`) and its four call sites in
  `crates/codegg-cli/src/main.rs`.
- Helix's merge semantics are verified in Helix's own source
  (`helix-loader/src/lib.rs`, `merge_toml_values`, applied at depth 3 by
  `user_lang_config`), and its grammar and file-type precedence in
  `https://docs.helix-editor.com/languages.html`.
- Not re-checked: `architecture/lsp.md` was not re-read for this record, so this
  ADR makes no claim about its current text beyond the sections named above.
