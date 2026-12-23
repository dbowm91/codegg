# Acceptance and Usability Corrective A002 — Qualified model addressing and per-connection registration

Status: ready for handoff
Repository baseline: `88e3a79ba` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/acceptance-usability-corrective-addendum.md#5-milestones`
Long-term requirements:

- `plans/000-long-term-specification.md` (provider identity, user-visible surfaces)
- `plans/001-terminology-and-domain-model.md` (provider connection identity)

Carried from: `plans/implementation/acceptance-usability-corrective/001-remaining-acceptance-items.md`
§7 work package A, whose §3 evidence about the replacement key is stale and is corrected here.

Applicable ADRs: none new. The grammar implements the invariant the addendum §2 already declares
("a connection name addresses exactly one connection") and the decision A001 §2 records as closed.
This milestone records the concrete spelling; it does not reopen the identity model.

Primary class: capability

## 1. Objective

A model string names exactly one connection on every surface that accepts one — `/models`,
`ModelSelect`, config `model`, `codegg exec --model`, `codegg models`, headless — and two active
connections of one provider kind are both live in one process, listed and callable, without a
session pin being the only way to reach the second.

## 2. Why this milestone is ready

- The storage identity is already name-scoped. `EggpoolProvisioner::create_connection`
  (`src/core/eggpool.rs`) looks up the replacement by `(provider_kind, display_name)` at the same
  endpoint, adds a sibling for a new name, and returns `EggpoolError::NameTaken` when one name
  would point at two endpoints. A001 §3's "kind + endpoint" description predates that change.
- The session-scoped path already proves the shape: `classify_model` reports
  `DurableModelSelection::Live`, and `daemon_turns` builds the turn's `TurnCredentialLocator` from
  the pinned connection. What is missing is the same authority expressed in a string.
- No schema change is needed. `provider_connections` already distinguishes same-kind rows by
  display name, and `provider_connection_models` is keyed by connection.
- The two remaining collapse points are local and named in §3: the resolver has no name segment,
  and the registry and its pin lookup key on the implementation id.

## 3. Current implementation evidence

- `crates/codegg-core/src/session/legacy_resolution.rs::resolve_legacy_model_string` (with
  `split_legacy_string`) treats the text before the first `/` as a provider kind and matches it
  against `ProviderKind`. There is no name segment, so `opencode_go:work` matches no kind.
- `src/core/session_selection.rs::runtime_model_provider_segment` strips `other:` and splits at
  `/`; it would return `opencode_go:work` as a provider id that does not exist.
- `src/core/session_selection.rs::resolve_turn_provider` splits on `/` only and maps two active
  same-kind connections to `ModelSelectResolveError::AmbiguousProvider { count }`.
- `src/core/daemon_turns.rs` tolerates that ambiguity only while the session's pin classifies as
  `Live`; an unpinned session with two active same-kind connections has no string that names one.
- `crates/codegg-providers/src/provider_core.rs::ProviderRegistry::register` inserts into a
  `BTreeMap` keyed by `Provider::id()`, so a second connection of one kind replaces the first.
  `register_builtins_with_store` selects a pin with `pins.iter().find(|pin| pin.provider_id ==
  provider_id)`, so even two pins for one kind cannot both apply.
- `src/core/session_selection.rs::connection_credential_locators` emits no entry for a provider
  with more than one active connection, by design. Process-wide surfaces
  (`exec.rs`, `headless.rs`, `daemon_commands.rs::cmd_models`, `work_order_coordinator.rs`,
  `daemon_editor_inline.rs`) therefore fall back to the credential store, where two usable records
  are ambiguous; the provider disappears from those surfaces.
- `scripts/check_model_select_convergence.py` pins the `ModelSelect` -> `resolve_model_select_target`
  -> `service.update` path. It does not pin any model-string grammar.
- `display_name_for` (`src/core/eggpool.rs`) refuses only an empty name, a name over 200 bytes, and
  control characters, so a name may contain `:` or `/`.

## 4. Invariants that must not regress

- `Provider::id()` stays implementation identity; a connection is never smuggled into it (A001 §4).
- A name resolves to at most one connection, and a name that points at another endpoint is refused
  rather than re-pointed (`NameTaken`).
- Legacy `provider/model` keeps working, and `other:` keeps its storage meaning and its precedence.
- The turn path never substitutes a different connection for a refused name.
- No `#[allow]`, no weakened guard, no removed or ignored test.

## 5. Scope

In: the qualified grammar and its single resolver; the registry registration key, the pin match
and the locator set; the five call sites A001 §7 A names; `codegg models` and `/models` listing both;
a guard that pins the grammar; one receipted live lane.

Out: rotation survival (A003); the notice and picker display work (A004); any schema migration; new
providers; the ConnectionSelectionDialog redesign; changing `/connections` binding semantics.

## 6. Required production changes

### Decision D1 — how a name is spelled (recommended: grammar-safe names)

The model string splits the qualifier at the first `/` and the kind from the name at the first `:`
that is not part of a leading `other:`. A name containing `:` or `/` therefore cannot be carried,
so new names must be restricted to a grammar-safe set (letters, digits, `.`, `_`, `-`). Existing
rows with other characters stay usable through the session pin and `/connections`; the resolver
reports them as unaddressable by string with a sentence that names the reason, rather than guessing
a split. If the owner prefers escaping over restriction, stop and report: the alternative changes
the parser shape and needs its own plan.

### Core/domain

- A `QualifiedModel` parser beside `legacy_resolution.rs`, one implementation, with precedence
  `other:<id>/<model>` -> `<kind>:<name>/<model>` -> `<kind>/<model>` -> bare `<model>`.
- Typed refusals: `unknown_connection_name`, `connection_name_not_selectable { name, state }`,
  `model_required`. A name that matches no active connection of that kind is never retried against
  another kind.
- `resolve_legacy_model_string` keeps its current behaviour; the new resolver is what
  `resolve_turn_provider`, `resolve_model_select_target`, `ExecMode::parse_model`,
  `headless::split_model_selection` and `cmd_models` call.
- A grammar-aware sibling of `runtime_model_provider_segment` returns the provider segment for a
  qualified string without reading `kind:name` as a provider id.

### Providers

- `ProviderRegistry` gains a registration key distinct from `Provider::id()`: `register` keeps its
  signature and stores under the id; a new `register_as(key, provider)` stores under the qualified
  key. `get` tries the exact key, then scans by `id()` and refuses if that scan would be ambiguous.
- `TurnCredentialPin` matching uses the registration key, so a second pin for one kind is applied
  instead of shadowed by the first.
- `connection_credential_locators` emits one entry per active connection under its registration key;
  `turn_registry_locators` keeps putting the pinned connection first.
- `register_builtin_with_config_connections` applies every pin it is given.

### Runtime

- `ModelSelect` and turn admission resolve the qualified string through the new resolver; a pinned
  session keeps its authority; an unpinned session with a qualified string is not ambiguous.

### CLI and headless

- `codegg models` lists both connections of a kind under their names; `--model kind:name/model`
  works in `exec` and in headless `split_model_selection`.

### Frontend

- `/models` Enter keeps submitting the focused connection id; the picker can be pointed at either
  connection. Naming the connection in the header belongs to A004 and is not duplicated here.

### Docs

- `architecture/provider.md` records the grammar, the precedence rule and the registry key.
- `docs/cli.md` records the accepted model string; `docs/providers.md` and the `provider-auth` skill
  record how a name is chosen and what a name may contain.

## 7. Ordered work packages

### A — The parser and its refusals

Intent: one parser, one precedence table, typed refusals.
Acceptance evidence: a table test covering `other:` precedence, a known name, an unknown name, a
disabled name, a name that needs a model, and the legacy form unchanged.

### B — Registry, pins and locators

Intent: two active same-kind connections are both live in one process.
Acceptance evidence: `ProviderRegistry` holds both under distinct keys and `get` answers each; a
pin for the second is applied; `connection_credential_locators` returns two entries for two active
connections and one for one; a disabled connection contributes none.

### C — The five call sites

Intent: every surface that accepts a model string uses the same resolver.
Acceptance evidence: focused tests at `resolve_turn_provider`, `resolve_model_select_target`,
`ExecMode::parse_model`, `headless::split_model_selection` and `cmd_models`; a `codegg models` run
naming both connections.

### D — Guard and docs

Intent: the grammar cannot silently revert.
Acceptance evidence: `scripts/check_model_select_convergence.py` extended to assert the qualified
path reaches `resolve_model_select_target` (or a companion check with its own `--self-test` if the
existing guard's shape does not fit), proven able to fail by injection; the four documents updated.

### E — The live lane

Intent: two keys of one provider kind, both usable, by string.
Acceptance evidence: one receipt under
`plans/closure/acceptance-usability-corrective/receipts/` recording two named connections, a turn on
each selected by `kind:name/model`, each turn's durable `provider_connection_id`, and `codegg models`
naming both; frames at 150x45.

## 8. Failure, cancellation and restart semantics

A resolver that cannot name exactly one connection refuses with its typed code and leaves the
previous durable selection untouched. A restart changes nothing: the resolver reads the connection
store, and no process state is cached across it. A name that is disabled between argument parse and
turn admission is refused at admission, not replaced.

## 9. Compatibility and migration

No schema change and no migration. Legacy strings are unchanged. The qualifier is additive:
`kind/model` still resolves exactly as before when one connection speaks for the kind. New names are
restricted at creation (D1); existing names outside that set are listed and reachable through
`/connections`, and their string form is refused with the reason named.

## 10. Required tests

The parser table; registry and pin tests; locator tests; the five call-site tests; a `codegg models`
integration test with two connections; the guard extension with its self-test; the existing suites
for `codegg-core`, `codegg-providers` and `codegg-tui`. Every new test must be shown able to fail
against the unfixed tree.

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
CARGO_BUILD_JOBS=2 scripts/verify.sh full
cargo test -p codegg-core --lib
cargo test -p codegg-providers --lib
cargo test -p codegg-tui --lib
python3 scripts/check_model_select_convergence.py
```

## 12. Documentation updates

`architecture/provider.md` (grammar, precedence, registry key), `docs/cli.md` (accepted string),
`docs/providers.md` and `.opencode/skills/provider-auth/SKILL.md` (choosing and spelling a name).

## 13. Acceptance criteria

1. `kind:name/model` resolves to exactly one connection; each refusal has its own code; a name that
   points at two endpoints cannot exist.
2. Two active connections of one kind are both listed by `codegg models` and both callable, proven
   live with one turn on each.
3. Legacy `provider/model` and `other:` behaviour is unchanged and the existing suites stay green.
4. `Provider::id()` still returns the implementation id for every provider, asserted by a test.
5. One receipt records the two names, both turns' durable `provider_connection_id`s, and a
   `codegg models` listing that names both.

## 14. Stop conditions

Report rather than improvise when: the work needs a schema migration; the owner rejects D1's
restriction; a guard has to be weakened to pass; a live run needs a model outside the authorized
set; or the grammar turns out to need an escaping rule to cover an existing name in use.

## 15. Closure evidence required

`plans/closure/acceptance-usability-corrective/002-status.md` with a requirement-to-evidence matrix
naming each test, each command result and each receipt entry, plus the registry row updated in the
same commit.

## 16. Handoff notes

Batch the code changes and build once: a release `codegg-cli` build costs 13-47 minutes. The live
lane is the isolated `HOME` under `/private/tmp` with `Library/Caches` and
`Library/Application Support`; judge daemon liveness by log growth, not by `ps`.
