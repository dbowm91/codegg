# Daemon LSP Corrective M001 — One Language-to-Server Authority

Status: draft — not ready for handoff
Repository baseline: `77f32ebed072dcbd58ae9981c7983eb50494a538`

Source roadmap: `plans/subsystems/daemon-lsp-corrective-addendum.md#m001`
Long-term requirements: `plans/000-long-term-specification.md` §§13, 24
Applicable ADRs: ADR-0012 (native LSP reads), ADR-0056 (typed daemon LSP operations)
Primary class: invariant

## 1. Objective

Make the language→server mapping a projection over `server_definitions()` so it cannot drift
from the definitions, and replace the count-only test with a parity test that fails on an
injected rename.

## 2. Why this milestone is ready

No hard dependencies. The lookup it needs already exists (`find_server_for_language`), the
change is confined to one crate, and it needs no owner decision beyond D1 (the three missing
definitions), which is bounded and reversible in one entry each.

## 3. Current implementation evidence

- `crates/egglsp/src/language.rs` — a hand-written 53-entry `language_id_to_server_id`, plus
  `extension_to_language_id` (78 extensions) and `detect_language`.
- `crates/egglsp/src/server.rs` — 39 `LspServerDef` entries, `find_server`, and
  `find_server_for_language`, which already searches definitions by declared language.
- Measured: a projection over the definitions reproduces 48 of the 53 map entries. The five
  that differ are `swift` (map `sourcekit-lsp`, definition `swift-sourcekit`), `sass` (mapped
  but not declared by the CSS definition), and `xml`, `cmake`, `makefile` (mapped to servers
  that have no definition at all).
- Callers of `language_id_to_server_id`: the client-acquisition path and the language→root
  helper in `crates/egglsp/src/service.rs`, `crates/egglsp/src/root.rs`, and two assertions in
  `language.rs`'s own tests.
- `crates/egglsp/tests/phase6_regression.rs` asserts only `defs.len() == 39`.

## 4. Invariants that must not regress

1. `detect_language` keeps its current extension coverage; this milestone changes where the
   server id comes from, never which language a file has.
2. `language_id_to_server_id` keeps returning `Option<&'static str>`, so no caller changes
   shape.
3. A language may be claimed by exactly one definition. `servers_for_extension` deliberately
   allows several servers to claim one **extension**; that is not true of languages, and the
   projection depends on it.
4. No language silently loses support: every entry that disappears from the old map is either
   re-declared by a definition or recorded as an intentional removal.

## 5. Scope

In: `language_id_to_server_id`'s body; the definitions needed to keep the four affected
languages; the CSS definition's language list; the parity test; the docs that state a server
count or a supported-language list.

Out: `detect_language` coverage beyond `sass` (that is M005); profiles (M006); the daemon read
resolver (M002); Windows (deferred).

## 6. Required production changes

**Core (`crates/egglsp`).** Replace the hand-written match with a projection:

```rust
pub fn language_id_to_server_id(lang_id: &str) -> Option<&'static str> {
    crate::server::find_server_for_language(lang_id).map(|def| def.id)
}
```

Delete the now-unused arm list. Keep the function (four call sites and both tests depend on
its name and signature) rather than making callers reach into `server`.

**Definitions.** Per D1, one entry each for the languages that keep support. Every new
definition needs `id`, `languages`, `extensions`, `repo`, `command`, `args` and
`download: None` — a definition without a `DownloadSpec` still resolves through PATH, which is
what 34 existing entries already do.

Add `"sass"` to the CSS definition's `languages` (it already declares the language in the
map and already handles the extensions).

**Tests.** Replace the count assertion with parity; the count test may stay as a docs-count
tripwire, but it is no longer the guard.

## 7. Ordered work packages

**A — the projection.** Replace the body; delete the arms; run the crate's tests. Acceptance:
`language_id_to_server_id` returns the same id for 48 languages and differs for exactly the
five recorded ones.

**B — the five differences.** Swift needs no map edit once projected (the definition's id
wins). `sass` needs the definition change. The three D1 languages each get a decision: a
definition, or removal from `extension_to_language_id` so detection cannot produce a language
with no server.

**C — the parity test.** In `crates/egglsp/tests/`, assert: every value of
`extension_to_language_id` resolves through `language_id_to_server_id` to an id that
`find_server` returns; every definition id is reachable from at least one language it
declares; no language is declared by two definitions; every definition has a non-empty
`languages`, `extensions` and `command`. Acceptance: injecting a rename (or deleting a
definition) makes the test fail.

**D — docs.** Update every place that states the server count or a supported-language list:
`architecture/lsp.md`, `architecture/overview.md`, the `lsp-ide` skill, and the
`phase6_regression` comment that lists them.

## 8. Failure, cancellation, restart semantics

Unchanged. A language with no definition resolves to `UnsupportedLanguage` at acquisition
instead of `ServerNotFound`, which is the intended outcome of a removal and must be asserted
so it reads as a decision rather than a regression.

## 9. Compatibility and migration

No storage, protocol or config change. A user config rule keyed on a server id that no longer
exists (for example a rule for `sourcekit-lsp`) stops matching; record that in the plan's
handoff notes and in the docs change, since `[lsp.<server>]` keys are user-visible.

## 10. Required tests

Focused: the parity test above; a test that `sass` still resolves to the CSS server; a test
that each D1 language either resolves or is absent from detection. Property: for every
language id produced by the extension table, `find_server(language_id_to_server_id(id))` is
`Some`.

## 11. Required verification commands

```bash
cargo test -p egglsp
scripts/verify.sh quick
```

## 12. Documentation updates

`architecture/lsp.md` (server count, Tier tables stay as they are), `architecture/overview.md`
counts, `.opencode/skills/lsp-ide/SKILL.md`, and the audit record in `agentfindings.md` marked
as corrected.

## 13. Acceptance criteria

1. `language_id_to_server_id` contains no language table of its own.
2. Every language the extension table can produce resolves to an existing definition.
3. Every definition is reachable from a declared language.
4. The parity test fails on an injected defect.
5. `cargo test -p egglsp` and `scripts/verify.sh quick` pass.

## 14. Stop conditions

- Two definitions declare the same language — report; do not pick a winner.
- A D1 language has no agreed disposition — implement the projection, leave that language
  reporting `UnsupportedLanguage`, and report.
- The measured diff exceeds the five recorded languages — stop and report, because the audit
  baseline has moved.

## 15. Closure evidence required

The diff of the old map against the projection, with each of the five differences and its
disposition; the parity test's failing-on-injection run; `cargo test -p egglsp` output;
`scripts/verify.sh quick` output.

## 16. Handoff notes

Do not "fix" the Swift mismatch by editing the definition id to `sourcekit-lsp`: the
definition id is the launch identity and appears in client keys, config rules and the
`/lsp-servers` surface. Project the map instead. Keep `find_server_for_language` as the only
lookup; do not add a second accessor.