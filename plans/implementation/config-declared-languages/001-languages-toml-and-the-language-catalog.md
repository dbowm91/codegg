# Config-Declared Languages Milestone 001 — `languages.toml` and the language catalog

Status: implemented

Repository baseline: `58a98df44`

Source roadmap:

- `plans/subsystems/config-declared-languages-roadmap.md` §7, Milestone 1

Long-term requirements:

- `plans/000-long-term-specification.md` §4 — an execution node owns its LSP
  servers; this milestone moves no execution.
- `plans/000-long-term-specification.md` §24 — no wire and no storage
  requirement is added.

Applicable ADRs:

- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md` —
  **accepted 2026-12-11** (Option A), and this milestone's hard dependency.
  Every rule below is one of its rules.
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md`,
  `plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md`
  and the ADR-0088 family for project-scoped LSP reads — unchanged. This
  milestone adds no request, no capability and no descriptor.
- `plans/adrs/ADR-0034-editor-syntax-tree-dependency.md` — untouched; no
  syntax facts are added here.

Primary class: capability, carrying most of the line's infrastructure

## 1. Objective

Make a language a configuration artifact: an operator writes a Helix-format
`languages.toml` naming a language CodeGG does not ship, and gets a working
language server for it — detection, launch, and a report that says what the file
did — while every existing configuration keeps behaving exactly as it does today.

## 2. Why this milestone is ready

The hard dependency is closed: ADR-0090 was **accepted 2026-12-11** by the
repository owner, choosing Option A, and its acceptance record authorizes this
milestone and nothing else. `plans/implementation/README.md`'s vocabulary is
`ready for handoff | active | blocked | implemented | superseded`, and this is the
first.

Acceptance changed none of this document. Every rule below was written to
implement the contract rather than to propose it, so the gate lifted rather than
the plan being rewritten.

Closed and stable inputs it relies on:

- The construction seam `src/lsp/mod.rs::configured_service` exists and is
  the only production construction, enforced by
  `scripts/check_lsp_service_identity.py`.
- `crates/codegg-config` already parses layered TOML with a problems list
  (`crates/codegg-config/src/editor.rs`) and already owns the config-path
  helpers (`crates/codegg-config/src/paths.rs`).
- The real-server lane exists and runs rust-analyzer and pyright locally.
- `globset` is already a workspace dependency.

## 3. Current implementation evidence

Read-only, at `58a98df44`.

**Compiled definitions.** `crates/egglsp/src/server.rs::server_definitions`
returns `&'static [LspServerDef]`; `LspServerDef` carries
`id`, `languages`, `extensions`, `repo`,
`command`, `args` and
`download: Option<DownloadSpec>`. `find_server`,
`find_server_for_language`, `servers_for_extension` and
`find_server_for_extension` all answer `&'static`. The doc comment
on `servers_for_extension` already explains why a list exists — two warm
servers claiming one extension is an honest `Ambiguous` rather than a guess
— so the multi-candidate concept is present and unordered.

**Detection.** `crates/egglsp/src/language.rs::extension_to_language_id`
is a `match` over extensions;
`language_id_to_server_id` resolves through
`find_server_for_language`; `detect_language` splits the path,
checks `SPECIAL_FILENAMES` (`Dockerfile`, `Makefile`,
ASCII case-insensitive) and falls back to the extension. Two behaviours must
survive: extensions are case-insensitive, and a special filename is authoritative
over an extension.

**Root markers.** `crates/egglsp/src/root.rs::ROOT_MARKERS` is one static
list; `find_project_root` walks ancestors;
`collect_root_markers` and `profile_for_language` consume it.

**Launch resolution.** `crates/egglsp/src/service.rs::resolve_launch_spec`
takes `server: &'static LspServerDef` and `config: &LspConfig`,
and builds
`LspLaunchSpec::new(id, command, args, env, languages, extensions)`. When
a matching `LspRule::Active` exists it resolves the configured command
through `resolve_configured_command`; otherwise it calls
`download::ensure_server_binary(server)`. The readiness profile falls
back to `InitializedIsReady`.

**Service seams.** `service.rs` calls
`language_id_to_server_id` at two sites, and `client.rs` has its
own `detect_language_id` returning `plaintext` when the
extension is unknown — a third, private detector.

**The dead field.** `LspRule::Active.extensions` exists at
`crates/egglsp/src/config.rs` and again at
`crates/codegg-config/src/schema.rs`; `docs/LSP.md` tells
operators they may set it; one test fixture in `egglsp` sets it; no
production path reads it.

**The construction seam.** `src/lsp/mod.rs` holds
`config_lsp_to_egglsp` — a serde round-trip whose only test asserts the
default round-trips — and `configured_service`, which wraps the launcher
in the process-authority chain and calls
`LspService::new_arc_with_process_authority`. Four call sites in
`crates/codegg-cli/src/main.rs`: the standalone TUI and three daemon
transports.

**The blind doctor.** `src/tool/mod.rs::with_config` leaves
`lsp_service` as `None`, so `codegg doctor lsp`
registers a disabled stub and reports `backend=native, kind=unavailable`.
The real report, `egglsp::doctor::build_doctor_report`, takes explicit
arguments rather than a catalog and is reached only through the model-gated
`lsp` tool.

**Measured baseline for the suites this milestone must not break.** During the
review, `cargo test -p egglsp --lib --locked` gave 1033 passed and 1
ignored; the real-server suite gave 44 passed and 2 failed under default
parallelism, both failures being the resource matrices, which pass when run
`--exact` with `--test-threads=1` (rust-analyzer 1/3 roots to
1/3 children, pyright likewise). `gopls` and
`typescript-language-server` are absent on this host and skip.

## 4. Invariants that must not regress

- **I1** one authority: no second extension-to-language table, and no answer about
  which server handles a file outside the catalog.
- **I2** no silent declaration: every key is implemented, accepted-and-unused, or
  unknown, and the last two are reported.
- **I3** with no `languages.toml` the behaviour is indistinguishable
  from the baseline.
- **I4** the project layer names no executable, no argument and no environment
  value.
- **I5** one construction seam; `check_lsp_service_identity.py` stays
  green with no new reviewed construction.
- **Case-insensitive extensions and authoritative special filenames** keep working
  exactly as asserted today.
- **The `extensions` deletion does not break parsing**: an untagged
  `LspRule` ignores unknown fields, so a configuration that states
  `extensions` must still load.
- **No new request, capability, descriptor or tool.** ADR-0056, ADR-0012 and the
  ADR-0088 family are untouched.

## 5. Scope

### In scope

- `crates/codegg-config/src/languages.rs`: the TOML grammar, three layers,
  problems list, R8 refusals, R9 key classification, and the path helpers beside
  `editor.rs`.
- A catalog type in `egglsp` whose base layer is the compiled
  definitions, with merge-by-name, detection, roots and launch resolution.
- Retiring `&'static` from the resolution path, and the private third
  detector in `client.rs`.
- The identity split: `name` for detection, `language-id` for
  the wire.
- `src/lsp/mod.rs`: conversion and construction.
- The report, including making `codegg doctor lsp` construct a real
  service.
- Deleting `LspRule::Active.extensions` from both crates and from
  `docs/LSP.md`, together with the `egglsp` fixture that sets it. The
  `LspRule` field only: `FormatterRule::extensions` is a different
  field in the same file and stays.
- Docs and a shipped, commented `languages.toml` example.

### Explicitly out of scope

- Multiple servers for one language,
  `only-features`/`except-features`, and feature merging —
  M002.
- Comment tokens reaching the editor's toggle — M003.
- `shebangs`, `timeout`, `required-root-patterns`,
  `workspace-lsp-roots` — accepted and reported as unused.
- Tree-sitter, grammars, formatters, editor layout keys.
- Hot reload; admission; the live-server budget; idle retirement.
- Any workspace-trust UI. S002 of the sessionless-IDE line owns the trust field
  this line would eventually need.
- Any model-facing tool change.

## 6. Required production changes

### Core and domain

A catalog module in `egglsp` that owns language identity and the
declaration's effective values. It must expose the effective file types, roots,
comment tokens and server binding for one language, because the report needs to
print effective values rather than declared ones.

### Storage and migrations

None. No table, no layout version, no file written.

### Protocol and DTOs

None. The only externally visible new artifact is a file the daemon reads and a
report a CLI prints.

### Runtime and concurrency

The catalog is built once in `configured_service` before the service
accepts work, and is immutable afterwards. Detection and lookup take it by
reference. Nothing is added to the service's mutable state.

The project layer uses the project directory each existing caller already
resolves: `run_daemon`'s `project_dir` (from `daemon.project_scope` or the
launch cwd), the standalone TUI's `project_dir`, `run_core_stdio`'s and
`cmd_server`'s cwd, and the doctor's cwd. `configured_service` takes that
project root as a parameter and builds base + global + project layers once;
no per-workspace catalog or service is added, and no caller constructs a
second service.

### Frontend or operator surface

`codegg doctor lsp` must construct a real service rather than a stub.
The report names, per file or per language: the language resolved, the file type
that matched and whether it was a glob or an extension, the server, the layer each
effective value came from, and every accepted-unused, refused or unknown key.
Prefer extending `egglsp::doctor`'s existing report shape over inventing
a second structure.

### Security and authorization

The R8 refusal is implemented in the loader, not in the catalog, so a refused key
never becomes a launch input. Refusals are reports: a repository cannot deny
service by shipping a bad file. Command resolution keeps
`resolve_configured_command`'s existing rules for a path or a PATH name.
No approval path is created, because no tool call is created.

### Documentation and static guards

`docs/LSP.md` first, then `architecture/lsp.md` and
`.opencode/skills/lsp-ide/SKILL.md` in the same change, then
`docs/configuration.md` and `codegg.example.jsonc`. New
comments must fit `docs/comment-budget.toml`; the budget is re-banked
with `python3 scripts/check_comment_budget.py --bank`, never by raising
a ceiling. No guard is weakened. A new guard is added only if work package F
concludes a silent defect remains possible after the report exists, and then it
carries `--self-test` and is wired into `run_guards()`.

## 7. Ordered work packages

### Work package A — the declaration file and its loader

Intent: the file exists, layers correctly, and refuses what it must refuse.

Required changes:

- `crates/codegg-config/src/languages.rs` beside `editor.rs`:
  parse TOML into typed declarations, merge by `name` with field
  replacement (ADR-0090 R3), and collect a problems list rather than raising.
- Path helpers beside `global_editor_config_path` and
  `find_project_editor_config_from`, in the same style, for
  `<config dir>/codegg/languages.toml` and
  `.codegg/languages.toml`.
- The R8 refusal and the R9 classification, with the accepted-unused list as a
  named constant so a reader can see the boundary between an ignored Helix key
  and a typo.
- Validate the glob form at parse time so a malformed pattern is a message with a
  location rather than a per-file failure.

Acceptance evidence: unit tests in `codegg-config` for layering, field
replacement, the three refusal cases, the two key classes and a malformed glob,
plus one test proving a layer that fails to parse does not prevent another layer
from applying.

### Work package B — the catalog and its base layer

Intent: one catalog answers detection, roots and binding, and the compiled table
is its lowest layer rather than a parallel path.

Required changes:

- A catalog module in `egglsp` holding owned entries built from
  `server_definitions()` and the static extension table, then merged
  with the declaration layers.
- Detection: globs against the whole path first, then extensions
  case-insensitively, with the relative-prefix rule applied and the special
  filenames preserved as globs of the base layer so nothing regresses.
- Per-language root markers over `ROOT_MARKERS`.
- The language-id split (ADR-0090 R4) represented in the type, not by convention.
- Add `globset` to `egglsp` and `codegg-config`.

Acceptance evidence: unit tests for glob precedence using Helix's three
documented forms; the relative-prefix rule; case-insensitivity; special filenames
still authoritative; `name` and `language-id` diverging; a
language present in no layer being absent rather than defaulting.

### Work package C — resolution and the retirement of `&'static`

Intent: every consumer answers from the catalog, and no third detector survives.

Required changes:

- `resolve_launch_spec` takes an owned catalog entry.
  `download::ensure_server_binary` keeps its role for an entry that
  carries a download specification and is not reached for a configured server.
- The two `language_id_to_server_id` sites in `service.rs`.
- `client.rs`'s `detect_language_id` is replaced by the
  catalog's answer, so `plaintext` becomes a real fallback rather than a
  third table's default.
- `root.rs`'s profile lookup takes the catalog.

Acceptance evidence: unit tests at each retired function; one test proving a
language in no layer still yields `plaintext` on the wire and no server,
which is today's behaviour for an unknown extension.

### Work package D — construction and conversion

Intent: the daemon, the standalone TUI and the desktop all get the catalog through
the seam they already use.

Required changes:

- `src/lsp/mod.rs`: convert the parsed declarations into
  `egglsp`'s catalog types, load the layers for the caller's project root,
  and pass the catalog into `LspService::new_arc_with_process_authority`.
  Every production caller passes the `project_dir` it already computes; the
  doctor path passes its cwd.
- Keep `config_lsp_to_egglsp`'s loud-failure behaviour: a conversion
  mismatch logs rather than silently defaults, because a silent default is "LSP
  does not work" with no cause.
- Do not add a second construction site.

Acceptance evidence: `check_lsp_service_identity.py` passes with an
unchanged reviewed set; a test proves a service constructed from a configuration
with a declaration resolves that language.

### Work package E — the report, and the doctor that can see

Intent: an operator can verify their own file.

Required changes:

- Make the doctor path construct a real service, or give the report an explicit
  catalog so it does not depend on the tool registry's stub.
- Extend `egglsp::doctor`'s report with the language, the matching file
  type and its kind, the server, the source layer and the key reports.
- Keep the existing answers for missing files, unsupported languages and
  outside-root paths; the new fields are additive.

Acceptance evidence: a test asserting the report for a declared language, one for
an unknown extension, and one for a file whose language is declared but whose
server is refused. The last is the case a user will actually hit.

### Work package F — documentation, the example, and the guard question

Intent: claims, and a considered answer on whether a guard is needed.

Required changes:

- `docs/LSP.md`: replace the false `extensions` sentence with
  the file, its layers and a worked example.
- `architecture/lsp.md` and
  `.opencode/skills/lsp-ide/SKILL.md` updated together, each with a
  fresh dated `## Source verification` for what was re-checked.
- `docs/configuration.md`: the file's location and its relation to the
  `lsp` key, which keeps its present meaning.
- `codegg.example.jsonc`: stop implying a language can be added there.
- A shipped, commented example file in the style of `assets/editor.toml`.
- Run `check_first_party_skills.py` if the skill changes, and
  `check_comment_budget.py` with `--bank` after trimming.
- Decide the guard question with a written reason, either way. The candidate
  silent defect is a second extension table appearing later; if the report makes
  that visible, say so and add nothing.

Acceptance evidence: the documents' claims match the implementation, and the
guard decision is recorded in the closure record rather than left implicit.

## 8. Failure, cancellation, restart, and contention semantics

- **Malformed file**: reported, layer skipped, the other layers apply. Never a
  startup failure.
- **Refused key**: reported, key dropped, the rest of the layer applies.
- **Unknown key**: reported. Never silently dropped.
- **No language resolved**: a typed "no language" answer — not an empty hover and
  not an empty diagnostic set.
- **Language resolved, no server**: reported at resolution, and reads answer the
  existing not-ready shape rather than pretending.
- **Duplicate delivery, restart, cancellation**: unchanged. The catalog is
  immutable and adds no retry, no lease and no in-flight state. A request already
  in flight keeps the catalog it started with.
- **Concurrent readers**: the catalog is shared by reference; no lock is added to a
  hot path.

## 9. Compatibility and migration

- No file, database or protocol migration.
- The `lsp` key is unchanged in meaning and shape.
- A configuration that states `extensions` parses exactly as today, which
  is to say the field is ignored; the difference is that no document claims
  otherwise.
- The removal criterion for the compiled table is **not** met by this milestone: it
  stays the base layer, per ADR-0090 R1.
- Rollback is deleting the catalog wiring and the file; nothing durable is written.

## 10. Required tests

### Focused unit tests

Merge by name; append-versus-replace for file types; glob precedence and the
relative-prefix rule; case-insensitive extensions; special filenames
authoritative; `name` and `language-id` divergence;
per-language roots; R8's three refusals and the remainder applying; R9's two key
classes; malformed glob; a layer failing to parse while another applies.

### Integration tests

A declared language end to end through the service against the fake-LSP harness:
resolve, launch, hover, diagnostics. One test that a service built without a
declaration is behaviourally identical to the baseline.

### Restart and recovery tests

A server that fails to start for a declared language reports through the existing
failure path and does not poison the catalog for the next file.

### Contention and cancellation tests

Two concurrent reads for two languages in one catalog; a cancelled read leaves no
state. No new contention is expected, and the test exists to prove that rather
than to discover it.

### Security and negative tests

The project layer naming `command`, `args` and
`environment`; naming an undeclared server; a glob that would escape the
workspace root as written; a declaration that would let a project file select an
arbitrary binary.

### Migration and compatibility tests

No declaration present; a declaration matching a built-in language with one field
changed; a declaration for a language the compiled table knows under a different
`language-id`.

## 11. Required verification commands

```bash
# loader
cargo test -p codegg-config --lib -- languages

# catalog and resolution
cargo test -p egglsp --lib --locked

# the decisive compatibility evidence: a built-in language declared in the file
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke --locked

# the two resource matrices require serial exact execution on this host
cargo test -p egglsp --features lsp-real-server-tests --test real_server_smoke --locked rust_analyzer_same_root_and_multiworktree_resource_matrix -- --exact --test-threads=1 --nocapture

# construction seam and policy
python3 scripts/check_lsp_service_identity.py

# comments, legibility, and the quick gate
python3 scripts/check_comment_budget.py
python3 scripts/audit_legibility.py
cargo fmt
scripts/verify.sh quick
```

The two matrix tests fail under default parallelism on this host because of the
shared child-process count, so a red default run is not a regression. Report each
command's actual outcome; a command not run is not evidence.

## 12. Documentation updates

- `docs/LSP.md` — how to add a language, the three layers, a worked
  example, and the `extensions` removal.
- `architecture/lsp.md` — the catalog's ownership, the identity split and
  the refusal rule; the matching skill in the same change.
- `.opencode/skills/lsp-ide/SKILL.md` — where a language now comes from.
- `docs/configuration.md` — the file's location and its relation to the
  `lsp` key.
- `codegg.example.jsonc` — the corrected scope of the `lsp`
  map.
- A shipped example `languages.toml`.

## 13. Acceptance criteria

Externally observable:

1. With a `languages.toml` declaring a language CodeGG does not ship,
   that language's files get a running server, diagnostics and hover.
2. With no `languages.toml`, behaviour is indistinguishable from the
   baseline, including in the real-server lane.
3. The three glob forms Helix documents —
   `{ glob = "Makefile" }`, `{ glob = ".git/config" }` and
   `{ glob = ".github/workflows/*.yaml" }` — each match what that
   documentation says they match.
4. A `.codegg/languages.toml` that names a command is refused with a
   message naming the file, the server and the key, and its other keys still
   apply.
5. A misspelled key is reported as unknown; a real Helix key CodeGG does not
   implement is reported as unused; neither is silent.
6. `codegg doctor lsp` answers for a real configuration, naming the
   language, the matching file type, the server, the layer and the key reports.
7. `extensions` is absent from both schema types and from every document
   that advertised it.
8. `check_lsp_service_identity.py` passes with an unchanged reviewed set.

## 14. Stop conditions

Stop and report rather than improvise when:

- The accepted ADR and this plan disagree about a rule. The plan is corrected, or
  the milestone stops; the accepted text is not reinterpreted to fit the code.
- The `&'static` retirement reaches a consumer whose ownership genuinely
  cannot hold a catalog reference — that is an architecture question, not a
  mechanical edit.
- A rule in ADR-0090 turns out to contradict repository evidence. The rule is not
  quietly narrowed to keep going; the contradiction is reported.
- `resolve_launch_spec` cannot express a declared server without a
  download specification, or a download specification cannot be expressed for a
  declared one.
- Making the doctor construct a real service requires a second construction site
  that the identity guard rejects.
- Scope drifts into M002's multi-server routing or M003's comment tokens.
- The real-server lane cannot prove the compatibility property within the
  milestone's budget, and the milestone would then be closing on a weaker claim.

## 15. Closure evidence required

- The accepted ADR-0090, with its acceptance record.
- A requirement-to-evidence matrix mapping each of §13's eight criteria to a named
  test, command output or report transcript.
- The measured behaviour of the real-server compatibility test, with the exact
  command and whether it ran serially.
- The baseline and post-change output of `cargo test -p egglsp --lib`.
- `scripts/verify.sh quick`'s output.
- `check_lsp_service_identity.py`'s output, and the unchanged reviewed
  set.
- The guard decision from work package F, with its reason.
- The documentation diff, naming which documents were re-checked and which were
  not.
- Any known limitation, classified — in particular a declared language with no
  server, and the still-deferred `shebangs`, `timeout` and
  `required-root-patterns` keys.

## 16. Handoff notes

- **Read ADR-0090 first.** Every rule this plan implements is one of its rules, and
  several are counter-intuitive on purpose: file types replace rather than append,
  and the project layer's refusals are reports rather than errors.
- **The `&'static` ripple is the milestone's real size.** Enumerate every
  caller before editing: `egglsp::language`,
  `egglsp::client::detect_language_id`, `egglsp::service`'s
  two sites, `egglsp::root` and `egglsp::doctor`. A partial
  change leaves two answers in the tree.
- **Never regex-scan Rust.** Use `scripts/rust_test_scan.py` if a scan is
  needed; a regex misreads lifetimes and undercounts `tests/`.
- **Isolate the environment** for any manual run: `HOME` and
  `CODEGG_DAEMON_HOME` under a scratch directory. Never touch the
  owner's catalogs, stores or session database.
- **Do not run `scripts/verify.sh full`.** `quick` is this
  change's gate; a broader sweep is a deliberate decision, not a default.
- **Preserve the two detection behaviours** a refactor is most likely to drop:
  case-insensitive extensions, and a special filename winning over an extension.
- **The report is the deliverable**, not a nicety. The defect this line inherits is
  a capability that could not be seen; a milestone that adds a capability and not
  its visibility repeats it.
