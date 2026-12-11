# Config-Declared Languages Roadmap

Status: **ready** — ADR-0090 was accepted on 2026-12-11 (Option A), and M001 is
ready for handoff. M002 and M003 were **drafted** on 2026-12-11 at the owner's
request and both remain `proposed`: each is blocked on M001, and ADR-0090
authorizes M001 only, so drafting is not authorization.

Repository baseline reviewed: `58a98df44`.

Long-term references:

- `plans/000-long-term-specification.md` §4 — an execution node is authoritative
  for its own LSP servers, paths and caches. This line changes how a language is
  declared; it moves no execution.
- `plans/000-long-term-specification.md` §24 — protocol and storage requirements.
  This line adds neither.
- `plans/001-terminology-and-domain-model.md` §3 and §9 — deployment and
  interoperability terms.

Related ADRs:

- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md` —
  **proposed**, and the gate for every milestone here.
- `plans/adrs/ADR-0084-config-declared-provider-connections.md` — **accepted**
  2026-12-09. The sibling precedent: a declaration moves out of a database and
  into a file, keeping in the database only what is not configuration.
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md` and
  `plans/adrs/ADR-0012-native-lsp-read-surface-delivery-and-authorization.md` —
  the request surface and its authorization. Untouched: this line adds no request
  and no capability.
- `plans/adrs/ADR-0034-editor-syntax-tree-dependency.md` — the editor's syntax
  facts. M003 must not imply tree-sitter exists where it does not.

## 1. Purpose and ownership boundary

This line makes a language a **configuration artifact** rather than a compile-time
one, in the grammar the editor already borrows from Helix.

It owns: the language declaration schema; the file's layering, merge and refusal
rules; the language catalog inside `egglsp` — language identity, file-type
detection, per-language root markers, server binding, and launch-specification
resolution from a catalog entry rather than a `&'static` one; and the report that
shows an operator what a declaration produced.

It does not own: process admission or the live-server budget (the closed
`daemon-lsp-frontend-convergence` line owns those); the daemon's LSP request
surface and its authorization (ADR-0056, ADR-0012, ADR-0088); preview apply
(ADR-0008, ADR-0089); the editor's text model, syntax highlighting, keymap or
comment-toggle machinery beyond the language facts M003 supplies; the daemon's
YAML/JSONC schema; provider or agent configuration; or any LSP **server**
implementation.

It also does not move execution. The spec's rule stands: the node that owns the
workspace runs the server. A declaration is read where the service is
constructed, and a construct is where it is today.

## 2. Work classification

### Invariants

- **I1 — one authority.** Detection, server lookup, launch specification and root
  markers read one catalog. A second extension→language table is the defect this
  line exists to remove.
- **I2 — no silent declaration.** Every key is either implemented, reported as an
  accepted-but-unused Helix key, or reported as unknown. A misspelled key must
  never behave like an absent one.
- **I3 — the compiled table is the base layer.** No existing configuration changes
  meaning, and with no `languages.toml` present the behaviour is
  indistinguishable from the baseline.
- **I4 — the project layer names no executable.** A repository may change which
  existing server sees its files, and nothing else.
- **I5 — one construction seam.** The catalog is loaded where the service is
  constructed. `scripts/check_lsp_service_identity.py` must remain green
  without widening its reviewed set.

### Capabilities

- **C1** — declare a language CodeGG does not know, and its server, in Helix's
  grammar. *(M001)*
- **C2** — glob file types with Helix's glob-over-extension precedence. *(M001)*
- **C3** — per-language root markers. *(M001)*
- **C4** — an ordered `language-servers` list with
  `only-features`/`except-features` narrowing and merged
  diagnostics/code-action/completion/symbol results. *(M002)*
- **C5** — `comment-tokens` and `block-comment-tokens` reaching the TUI
  editor's comment toggle for a language the highlighter does not know. *(M003)*
- **C6** — a report that answers "why did my file resolve to this, or to
  nothing". *(M001, extended by each later milestone)*

### Infrastructure

- **N1** — the catalog and its compiled base layer.
- **N2** — the TOML declaration loader, its layering and its problems list,
  beside `crates/codegg-config/src/editor.rs`.
- **N3** — launch-specification resolution from an owned catalog entry, retiring
  `server: &'static LspServerDef`.
- **N4** — the language-id/wire-id split that R4 of ADR-0090 requires.
- **N5** — the report surface, including the doctor path that is structurally
  blind today.

### Polish

- **P1** — a shipped, commented `languages.toml` example, in the style of
  `codegg.example.jsonc` and `assets/editor.toml`.
- **P2** — messages that name the file, the layer and the key rather than a
  parsed position.

## 3. Non-goals

- **No TOML in the daemon configuration.** `languages.toml` is a separate file,
  for the reasons ADR-0090's Option B records. This line does not introduce a
  second parser into the daemon's own schema, and it does not move the editor's
  keymap.
- **No tree-sitter, no grammar fetching, no `scope` semantics.** The editor's
  syntax dependency is ADR-0034's concern.
- **No formatter execution.** `formatter`, `auto-format` and
  `code-actions-on-save` are accepted and reported as unused; CodeGG's formatter
  is a separate configuration key with its own contract.
- **No editor layout keys.** `soft-wrap`, `text-width` and `rulers` are
  accepted and unused; the editor owns its layout.
- **No shebang detection in this line.** Accepted and unused, because detection is
  path-only today and reading a file head on every detection call is its own
  decision.
- **No auto-download for a configured server.** Only the compiled definitions
  carry a download specification; a configured server is one the operator
  installed or named.
- **No change to admission, the live-server budget, or idle retirement.** The
  closed convergence line owns those, and M006 there recorded that automatic idle
  retirement is not required.
- **No new model-facing tool and no change to `experimental.lsp_tool`.** The
  `lsp` tool's surface is a separate, already-planned concern.
- **No workspace-trust UI.** S002 of the sessionless-IDE line owns a per-project
  trust field; this line refuses the project layer's dangerous keys rather than
  inventing a trust dialog.
- **No hot reload.** ADR-0090 R12.
- **No LSP server implementation.** Unchanged: CodeGG is a client.

## 4. Current state

The read-only LSP review at `58a98df44` established the following, and ADR-0090's
`## Source verification` records where each was checked.

**The block is a type shape.** 42 `LspServerDef` values are compiled into
`crates/egglsp/src/server.rs`; `find_server` and its siblings return
`&'static`; `resolve_launch_spec` takes `&'static` and reads
`args`/`languages`/`extensions` from it;
`extension_to_language_id` is a `match`, `detect_language` returns
`Option<&'static str>`, and `ROOT_MARKERS` is one static list.

**A documented field is dead.** `LspRule::Active.extensions` is parsed in two
crates, advertised in `docs/LSP.md`, and read by no production path.

**The one existing "add a language" instruction is inert.** Because the config
cannot add a language, the only lever an operator has is a per-server
`command` override for a server that already exists.

**The verification surface is blind.** `codegg doctor lsp` is what
`docs/LSP.md` and `docs/TROUBLESHOOTING.md` tell an operator to run, and
`ToolRegistry::with_config` leaves `lsp_service` as `None`, so the
doctor registers a disabled stub and prints `unavailable` regardless of the
configuration. The real `egglsp::doctor` report exists but is reachable only
through the model-gated `lsp` tool.

**A sibling capability already landed the pattern.** `editor.toml` is a
Helix-format TOML file with three layers, merged per key, with a problems list
instead of a raised error. ADR-0084 landed the same *idea* for provider
connections: a declaration belongs in a file, and the database keeps only what is
not configuration.

## 5. Target architecture

One `LanguageCatalog`, built once at service construction:

```
compiled definitions + static extension table   (base layer, unchanged data)
        |
        +  <config dir>/codegg/languages.toml      (global layer)
        |
        +  .codegg/languages.toml                  (project layer, R8-restricted)
        v
   LanguageCatalog  ---- Arc ---->  LspService
        |
        +--> detect_language(path)        language identity (name)
        +--> wire_language_id(language)   textDocument/didOpen.languageId
        +--> resolve_server(language)     the declared server, or a reported miss
        +--> resolve_launch_spec(entry)   command, args, environment
        +--> root_markers(language)       per-language markers over the shared list
```

Three properties make this the target rather than a wish:

1. **The base layer is data, not code.** The 42 definitions become entries of the
   catalog's lowest layer. There is no "static path" and "config path" for
   anything to disagree about.
2. **The catalog is immutable.** It is constructed before the service accepts
   work, so no lock ordering changes and no running turn can observe a half-built
   catalog.
3. **The seam is the existing one.** `src/lsp/mod.rs` already converts
   `schema::LspConfig` into `egglsp::LspConfig` and builds the
   service; the catalog is loaded and converted there, so
   `check_lsp_service_identity.py`'s reviewed set does not grow.

The one structural cost is honest and must not be hidden: `detect_language`
stops answering `&'static str`. Every caller either borrows from the catalog
for the service's lifetime or takes a catalog handle. The work packages in M001
name each call site.

## 6. Dependency graph

```
M001  declare a language and its server
  |
  +--> M002  ordered servers and per-feature narrowing      (hard: needs the catalog)
  |
  `--> M003  comment tokens and the editor's language facts  (hard: needs the catalog)
```

- **M001 → M002** is **hard**: narrowing presupposes an ordered list and a
  resolved language.
- **M001 → M003** is **hard**: the editor needs the language facts the catalog
  holds.
- **M002 and M003 are independent of each other**, so either may run first.
- **ADR-0090 → M001** was **hard** and is discharged: the ADR was accepted
  2026-12-11.
- **S002 (sessionless IDE) → project-layer widening** is soft and out of this
  line: nothing here waits for it.

## 7. Milestones

### Milestone 1 — Declare a language and its server

Class: capability (with heavy infrastructure)

Objective: an operator writes `languages.toml` for a language CodeGG has never heard
of, and gets a working language server — detection, launch, diagnostics — plus a
report that names what their file did.

Dependencies: ADR-0090 — **closed 2026-12-11**. Nothing else; the construction
seam, the real-server lanes and the compiled definitions all exist.

Deliverable boundary: the declaration loader and its layers; the catalog and its
base layer; detection with glob precedence; per-language root markers; launch
specification from a catalog entry; the language-id split; the report; the
deletion of `LspRule::Active.extensions`; documentation.

User or operator value: a new language without a rebuild, and a Helix file that
works.

Exit conditions:

- A language absent from the compiled table resolves to a server from a
  `languages.toml`, and a real-server test shows the server answering.
- A built-in language declared through the file behaves identically to the
  baseline, proved in the real-server lane rather than argued.
- Glob precedence and the `*/` rule are asserted with Helix's own three
  examples.
- The project layer's executable-bearing keys are refused, with the remainder of
  the layer applying.
- An unknown key and an accepted-unused key report differently.
- `doctor lsp` names the language, the matching file type, the server and
  every unused or refused key for a given file.
- `extensions` no longer exists in either schema and no doc advertises it.

Deferred work: M002, M003, shebang detection, `timeout`,
`required-root-patterns`, `workspace-lsp-roots`, hot reload.

### Milestone 2 — Ordered servers and per-feature narrowing

Class: capability

Objective: a language may be served by more than one server, and the declaration
says which one answers which request, in Helix's grammar.

Dependencies: M001 **hard**.

Deliverable boundary: the full entry grammar
(`{ name, only-features, except-features }`), per-feature routing in
list order, the five merged features (diagnostics, code action, completion,
document symbols, workspace symbols), and the retirement of M001's
"first entry wins, rest reported unused" rule. The existing `Ambiguous`
verdict stays for languages that declare no order.

User or operator value: a formatter server and a language server for one
language, and honest per-feature selection instead of a guess.

Exit conditions: two servers declared for one language serve two different
feature families, proved against two real servers; a request for a feature the
first server lacks falls through to the second; the five merged features return
the union; and a declared order resolves what `Ambiguous` reports today.

Deferred work: `workspace-lsp-roots`, per-server feature policy that
Helix does not have.

### Milestone 3 — Comment tokens and the editor's language facts

Class: capability

Objective: the TUI editor can comment and uncomment a line in a language it has
never known, using the language's own tokens from `languages.toml`.

Dependencies: M001 **hard**. Independent of M002.

Deliverable boundary: `comment-tokens` and `block-comment-tokens`
carried from the catalog to the editor's comment toggle; the toggle's existing
syntax-derived behaviour kept as the fallback so no supported language regresses.

User or operator value: `space c` works on a configured language, which is
exactly the case where the highlighter has no grammar.

Exit conditions: the toggle uses configured tokens for a configured language;
it still uses the highlighter's tokens where no tokens are configured; a
configured language with no comment tokens says so rather than guessing.

Deferred work: tree-sitter scopes, block-comment nesting depth beyond what the
tokens express.

## 8. Cross-cutting requirements

### Storage and migration

None, and that is a deliberate property: the catalog is built from files. No
database schema, layout version or migration is touched. If a later milestone
finds it needs durable state, that is a new decision.

### Protocol and compatibility

No wire change. TUI, desktop and standalone inherit the capability through the
daemon's service, because they all consume the same requests. The compatibility
surface is the **file contract**, which is why ADR-0090 pins merge semantics and
the accepted-unused key list rather than leaving them to implementation taste.

### Security and authorization

The project layer is untrusted (I4, R8). The refusal is a report, not a parse
failure, so a repository cannot deny service by shipping a bad file — it can only
fail to change anything. No new request, capability or approval path is created;
an LSP server is not a tool call and produces no permission prompt.

### Concurrency, cancellation, and recovery

The catalog is immutable after construction, so no shared mutable state is added
and no new cancellation path exists. A read in flight keeps the catalog it
started with. A server that fails to start reports through the existing failure
path; the new failure mode this line adds is "no language resolved", which must be
a typed answer and not an empty result.

### Observability and audit

The report is the contract (I2, C6). It must be reachable without the model-gated
`lsp` tool, because the operator editing the file is the person who needs
it. It names layers, effective values and every refused or unused key. Plan 001
carries the doctor blindness fix as a work package rather than leaving it as a
known defect, because a capability nobody can verify is not delivered.

### Performance and resource use

Catalog construction is once per service: 42 entries plus whatever the layers
add, all owned and small. Detection changes from a `match` to an ordered
scan over compiled glob matchers — the workload M001 must measure rather than
assume, with the existing per-read figures (the memoized PATH resolution and the
per-read client-map clone work in the closed convergence line) as the comparison
point. No per-file compilation and no per-call allocation of the catalog.

### Documentation and operations

`docs/LSP.md` first (a user-facing claim belongs there first, then the
architecture doc for the contract behind it), then `architecture/lsp.md` and
`.opencode/skills/lsp-ide/SKILL.md` together, because a contract change
updates both. `docs/configuration.md` gains the file's location and its
relation to the `lsp` key; `codegg.example.jsonc` stops implying that a
language can be added there. Each edited document carries a fresh dated
`## Source verification` note only for what was actually re-checked.

## 9. Verification strategy

- **Unit**: merge by name; field replacement versus append; glob precedence and
  the `*/` rule; the identity split; the project-layer refusal; the
  unknown-versus-unused distinction; per-language root markers.
- **Integration**: a configured language end to end through the service, with the
  fake-LSP harness for determinism.
- **Real server**: the decisive evidence for I3 — declare an already-supported
  language through `languages.toml` and prove the same behaviour the
  compiled path produces. The `lsp-real-server-tests` lane already runs
  rust-analyzer and pyright locally, and those matrix tests require
  `--test-threads=1 --exact` under default parallelism, which the plan must
  state so a red run is not misread.
- **Negative**: a project layer that tries to name a command; an unknown key; a
  malformed glob; a language with no server.
- **Guards**: `scripts/check_lsp_service_identity.py` must stay green with
  no new reviewed construction. A new guard is warranted only if a silent defect
  remains possible after I2's report exists; if one is added it carries
  `--self-test` and is wired into `run_guards()`.

## 10. Risks and decision points

**Decided by ADR-0090, not by an implementation.** The file and its layers; the
merge rule; the identity split; file-type precedence; the project-layer refusal;
the accepted-unused list; the deletion of `extensions`; no hot reload.

**Left to implementation, within the decision.** How the catalog represents a
borrowed language id; whether detection is a linear scan or an index; the exact
report wording; whether the report renders in the TUI, the CLI, or both.

**Open, and needing an owner answer before the milestone that raises it.**

- Whether the project layer widens when S002's per-project trust field lands. Not
  decided here; the roadmap records it so the question is not silently answered by
  an implementation.
- Whether `timeout` and `required-root-patterns` are honoured. Both
  are accepted-and-unused until a milestone adopts them; `timeout`
  collides with the pinned 30-second initialize timeout, which is why it is not
  quietly mapped.
- Whether a shipped `languages.toml` asset should replace the compiled table
  later. ADR-0090 R1 keeps the table as the base layer now; the reverse move is a
  separate decision with its own cost.

**Risks.**

- **The `&'static` ripple is wider than it looks.** `detect_language`
  feeds `client.rs`'s `detect_language_id`, two
  `language_id_to_server_id` sites in `service.rs`, and
  `root.rs`'s profile lookup. M001 must change them together or not at all.
- **A half-compatible grammar is worse than none.** If a real Helix file is
  rejected because of `scope`, the compatibility claim is false while
  appearing true in a changelog. R9 exists for this.
- **The report can be built and not reached.** The doctor path is blind today;
  a new report behind the same gating would repeat the defect.
- **Two formats invite unification.** A later reader may fold the file into the
  daemon config; the merge semantics are the reason not to.

## 11. Completion definition

The line is closed when a language CodeGG does not ship can be declared, served,
diagnosed and commented with no rebuild; when a real Helix `languages.toml`
language block loads with its unsupported keys reported rather than rejected; when
the project layer's executable-bearing keys are refused; when every existing
configuration behaves identically with no file present; and when none of the 42
compiled definitions is a special case in the resolution path.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| 1 — declare a language and its server | **ready for handoff** | `plans/implementation/config-declared-languages/001-languages-toml-and-the-language-catalog.md` | — | none; ADR-0090 accepted 2026-12-11 |
| 2 — ordered servers and per-feature narrowing | **proposed** — drafted 2026-12-11; not authorized | `plans/implementation/config-declared-languages/002-ordered-servers-and-per-feature-routing.md` | — | M001; ADR-0090 authorizes M001 only |
| 3 — comment tokens and editor language facts | **proposed** — drafted 2026-12-11; not authorized | `plans/implementation/config-declared-languages/003-comment-tokens-in-the-editor.md` | — | M001; ADR-0090 authorizes M001 only |

## Source verification

**2026-12-11** — read-only against the working tree at `58a98df44`:

- §4's statements about the compiled shape, the dead `extensions` field,
  the construction seam and the blind doctor were verified at source during the
  LSP review and are itemized in ADR-0090's `## Source verification`. This
  roadmap does not repeat the check.
- §4's claim that `editor.toml` is a three-layer Helix-format TOML file is
  verified at `crates/codegg-config/src/editor.rs` and
  `crates/codegg-tui/assets/editor.toml`.
- Not re-checked: the real-server lanes' current wall-clock behaviour, and the
  TUI editor's comment-toggle implementation beyond the fact that it exists.
  M003's plan must verify the toggle against source before changing it.
