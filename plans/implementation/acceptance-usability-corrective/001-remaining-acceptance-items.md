# Acceptance and Usability Corrective A001 — Remaining acceptance items

Status: active
Repository baseline: `7a55ed6d4` plus the uncommitted Session-panel cache fix and
the `config.model` seeding fix on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/acceptance-usability-corrective-addendum.md`
Long-term requirements: `plans/000-long-term-specification.md` (user-visible
surfaces), `plans/001-terminology-and-domain-model.md` (provider connection identity)
Applicable ADRs: none
Primary class: capability

## Status amendment 2026-12-09

The 2026-12-09 acceptance review of `current_issues.md` re-measured this plan against `88e3a79ba`.
Work packages B, C and D are landed: the `session` section is `default_on: false` and no `Session`
header paints above the name, `/connect` filters on `i` and returns on `Esc` (frames
`proof-connect-ins-filter-150x45.png` and `proof-connect-nor-after-esc-150x45.png`), and the
provential frames exist. Work package A is not: §3's replacement-key sentence is stale
(`EggpoolProvisioner::create_connection` now keys the replacement on provider kind and display name,
not endpoint), while §13 criteria 1 and 2 remain unmet — no model string carries a connection name,
and the registry still collapses two connections of one kind.

Work package A is carried to **A002** (`002-qualified-model-addressing.md`), which owns the grammar
and the per-connection registration. The same review found two defects this plan never named, now
**A003** (a rotation retires the pinned row and prunes its secret, so a session pinned to it cannot
run until it is re-selected) and **A004** (the `/connect` notice paints OSC-8 debris, so the endpoint
reads twice — the "incorrect URL" half of the acceptance document's item 3). This plan stays `active`
until A002 lands; §7 A is carried, not weakened, and §13 criteria 1–2 are discharged there.

## 1. Objective

Close the production items the acceptance document `current_issues.md` still
names — connection addressing and re-keying, Session-panel conformance to its
references, and `/connect` keyboard filtering — and record live proof for each
on an authorized model.

## 2. Why this milestone is ready

The provider-connection identity model is decided and shipped: a connection's
display name is its identity within its provider (`EggpoolProvisioner::
create_connection`), and the typed connection picker already submits a
connection id plus a model id. What is missing is that the *string* surfaces
— `ModelSelect`, config, `exec`, the footer projection — cannot name which
same-kind connection they mean. No architectural decision is open.

## 3. Current implementation evidence

- `crates/codegg-core/src/session/legacy_resolution.rs::resolve_legacy_model_string`
  accepts `provider` or `provider/model`, matches the prefix against
  `ProviderKind::as_str`, and treats two active matches as ambiguous. There is no
  name segment.
- `src/core/session_selection.rs::runtime_model_provider_segment` strips the
  `other:` storage prefix, so `opencode_go:work` would be read as a provider id
  that does not exist. `PROVIDER_KIND_OTHER_PREFIX` is the same module's constant.
- `crates/codegg-providers/src/provider_core.rs::ProviderRegistry` is a
  `BTreeMap` keyed by `Provider::id()`; registering a second connection of one
  kind replaces the first, so two keys of one provider cannot both be live.
- `crates/codegg-tui/src/components/session_sections.rs::SPECS` already leaves
  `git` and `config` `default_on: false`; the `session` section is still
  `default_on: true` and paints a ` Session ` header directly under the vitals
  rows that already open with the session name.
- `crates/codegg-tui/src/components/session_vitals.rs::SessionVitals::paint`
  hardcodes the cache write column to `–` because `CacheVitals` carries no
  write count.
- The panel's population cache omitted the reasoning label, so a panel could
  paint the previous level while the footer painted the new one; fixed in this
  pass's first commit.
- `/connect` opens a provider list with no insert/normal mode and no `i`
  filter; `/models` has both.

## 4. Invariants that must not regress

- A connection name addresses at most one connection; a name that already
  points at another endpoint is refused, never silently re-pointed.
- A durable selection names one connection, and the runtime model string it
  produces resolves back to that connection.
- A reasoning label the panel paints is the label the footer paints.
- `Provider::id()` stays implementation identity; connection identity is never
  smuggled into it.
- No `#[allow]`, no weakened guard, no removed or ignored test.

## 5. Scope

In: the `provider_kind:connection_name/model` grammar and its resolver, the
`other:` precedence rule, the registry's ability to hold two live connections of
one kind, the `/models` Enter path when a named connection exists, the panel's
duplicate section header and cache write column, `/connect` insert/normal mode
with an `i` filter, and live proof for each.

Out: new providers, schema migration, the ConnectionSelectionDialog redesign,
the credential-bound screenshot description, and the closure-evidence milestones
E008–E011 (owned by the closure-evidence subsystem).

## 6. Required production changes

- **Core**: a qualified-string resolver that reads `other:` first, then
  `kind:name`, then the legacy `kind/model` form, and refuses a duplicate name.
- **Providers**: per-connection registration so two credentials of one provider
  kind are both live, keyed so a turn reaches the right one.
- **Daemon**: `ModelSelect` resolves the qualified string through that resolver
  instead of the legacy one alone.
- **Frontend**: the panel drops the duplicate header and paints a real write
  column when one exists; `/connect` gains insert/normal mode and an `i` filter.
- **Docs**: `architecture/provider.md` and the `provider-auth` skill record the
  grammar; `docs/cli.md` records the accepted model string.

## 7. Ordered work packages

### A — Connection addressing (capability)

Intent: `opencode_go:work/deepseek-v4.1-flash` names one connection, and the
same provider's second key stays reachable.

Required changes: the resolver named in §6, wired into
`resolve_model_select_target`, `resolve_turn_provider`, `ExecMode::parse_model`,
`headless::split_model_selection` and `cmd_models`, one implementation.

Acceptance evidence: unit tests for `other:` precedence, a name that resolves,
a name that does not, a duplicate name refused, and the legacy form unchanged;
a live `/connect` twice with two keys of one provider, both connections listed,
a turn on each.

### B — Session panel conformance (capability)

Intent: the panel matches `session_panel_reference_1.png` and `_2.png` and no
longer prints `Session` above the session name.

Required changes: `session` section `default_on: false`; the cache row shows a
write count when `CacheVitals` carries one, and drops the column when it does
not rather than printing a permanent dash; any header the references show and
the panel lacks.

Acceptance evidence: focused render tests; frames at 150x45 and 240x45 next to
the references, with Git and Config absent by default and present after
`/panels`.

### C — `/connect` insert/normal mode (capability)

Intent: `i` filters providers and `Esc` returns to normal mode, as `/models` does.

Required changes: the same dialog-mode machinery `/models` uses, applied to the
provider list; filter matches name, kind and label.

Acceptance evidence: a dialog test for mode transitions and filtering; a live
frame in normal mode, in insert mode, and filtered.

### D — Live proof for the acceptance document

Intent: one recorded run per remaining critical item and per provential item,
under `/Users/davidbowman/projects/screenshots/`.

Acceptance evidence: toast (upper right, over a panel, row unchanged); terminal
after `/panels` → terminal → `shift+h`; re-keying; reasoning levels per model in
`/models`; the panel frames above; the `/connect` frames above; a single-file
HTML site built by a live agent through the browser; snippets added, edited,
deleted and used from the panel and `/snippet`; a skill loaded from the panel
and `/skill`; a session reopened with its transcript and file state intact.

## 8. Failure, cancellation and restart semantics

A resolver that cannot name one connection refuses with its typed error; it
never falls back to another connection. A refused `/models` Enter leaves the
previous durable selection untouched. A lane that cannot boot, or a model call
that would need a non-authorized model, stops the work package and is reported
rather than substituted.

## 9. Compatibility and migration

The legacy `provider/model` form keeps working unchanged; `other:` keeps its
storage meaning. No schema change and no migration: the connection table's
UNIQUE constraint already distinguishes two same-kind rows by their secret
references.

## 10. Required tests

Focused unit tests per work package, each proven able to fail; the panel render
family; the `/connect` dialog family; `scripts/check_model_select_convergence.py`
extended if the accepted grammar changes; `check_comment_budget.py`,
`check_test_assertion_quality.py` and `check_test_duplication.py`.

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
CARGO_BUILD_JOBS=2 scripts/verify.sh full
cargo test -p codegg-core --lib
cargo test -p codegg-tui --lib
python3 scripts/check_model_select_convergence.py
```

## 12. Documentation updates

`architecture/provider.md` and `.opencode/skills/provider-auth/SKILL.md` for the
grammar; `docs/cli.md` for the accepted model string; `architecture/tui.md` for
the panel's section defaults.

## 13. Acceptance criteria

1. Two connections of one provider kind are both listed and both usable, proven
   live with two keys.
2. `kind:name/model` selects exactly one connection; an ambiguous or unknown
   name is refused with its own code.
3. The panel prints no `Session` header above the session name, and Git and
   Config stay hidden until `/panels` adds them.
4. `/connect` filters on `i` and returns on `Esc`.
5. Every item listed in §7 D has a frame or text dump recorded, and each frame
   shows the behaviour rather than merely being named for it.

## 14. Stop conditions

Report rather than improvise when: a live run needs a model outside the
authorized set; a guard has to be weakened to pass; a fix would require a
schema migration; or an acceptance item turns out to need an owner decision.

## 15. Closure evidence required

A closure record at `plans/closure/acceptance-usability-corrective/001-status.md`
with a requirement-to-evidence matrix naming each frame, each test and each
verification command's result, and the registry row updated in the same commit.

## 16. Handoff notes

Batch the code changes and build once: a release `codegg-cli` build costs
13–47 minutes. The live lane recipe is the isolated `HOME` under
`/private/tmp` with `Library/Caches` and `Library/Application Support`;
`ps` and `pgrep` are unusable in this sandbox, so judge liveness by log growth.
