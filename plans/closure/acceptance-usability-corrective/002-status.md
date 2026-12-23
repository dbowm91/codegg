# Acceptance and usability corrective A002 — Closure Status

Status: **closed**

Source implementation plan:

- `plans/implementation/acceptance-usability-corrective/002-qualified-model-addressing.md`

Source subsystem roadmap:

- `plans/subsystems/acceptance-usability-corrective-addendum.md#5-milestones`

Repository baseline reviewed: `88e3a79ba2c82ca1c560ab108477b360be5a53bb`
(branch `feat/auto-20261128-eff72923`)

Implementation commits or pull requests: none — the change set is uncommitted
on this tree. The baseline above is what the pass was reviewed against, and
the gate results in §4 were measured on the tree that carries this record.

## 1. Executive finding

A model string names exactly one connection on every surface that accepts
one, and two active connections of one provider kind are both live in one
process. Both halves are proved: the string half by one grammar module with
one store-backed resolver behind five call sites, the live half by a lane
whose stub saw a turn on each connection with that connection's own
credential.

D1 was taken as recommended: names are restricted at creation to ASCII
letters, digits, `.`, `_` and `-`, so the grammar never depends on an
escaping rule. No existing row becomes unreachable: a row with a name
outside that set keeps the session pin and the connections picker, and a
string that tries to name it is refused as unknown rather than split on a
guess.

Two decisions this pass records, because the plan left them to the
implementation and both are now observable:

1. **The registry key is the bare kind while a kind has exactly one active
   connection, and `KIND:NAME` once it has several.** Naming the only
   connection would rename every model string already stored, which is
   criterion 3's compatibility clause; the bare kind is unambiguous exactly
   while it is single, so that is when it stays.
2. **`/models` lists one row per active connection of the row's kind, in
   every state.** The plan asks for both connections to be listed (§5) and
   for the picker to be pointable at either (§6). The daemon keeps the
   pairing: a model a connection does not publish is still refused by name at
   the write. No per-connection catalog field was added, which A004 §6
   forbids explicitly.

## 2. Requirement-to-evidence matrix

| WP / criterion | Requirement | Evidence | Result |
|---|---|---|---|
| A | One parser, one precedence table, typed refusals | `crates/codegg-core/src/session/qualified_model.rs` owns `ModelAddress::parse` with precedence `other:` → `KIND:NAME/MODEL` → `KIND/MODEL` → `MODEL`, and `QualifiedModelError` carries one variant per refusal. `precedence_table_parses_every_spelling` and `refusals_are_typed_per_failure` are the table tests. | pass |
| A | `other:` keeps its storage meaning | `other_prefix_keeps_its_storage_meaning`; the module header states the order and why. | pass |
| A | An unknown name is never retried against another kind | `unknown_name_reports_the_names_that_exist` and `unknown_provider_is_distinct_from_an_unknown_name`. | pass |
| A | A disabled name is refused, not resolved | `disabled_named_connection_is_not_selectable`. | pass |
| A | A retired row does not hold the name | `a_retired_row_does_not_hold_the_name`. | pass |
| A | Legacy behaviour is one implementation | `one_connection_resolves_under_both_spellings`; the unqualified path delegates to `resolve_legacy_model_string`, which is unchanged. | pass |
| A | A name outside the grammar is refused, not guessed | `grammar_safe_names_reject_the_unaddressable_set` covers `is_grammar_safe_name`; `a_provider_segment_names_its_kind` and `provider_segment_keeps_a_name_whole_and_strips_the_storage_prefix` cover the segment readers. | pass |
| B | Two active connections of one kind are both live | `crates/codegg-providers/src/provider_core.rs::ProviderRegistry::register_as` keys the instance by registration key. `register_connections_keeps_each_same_kind_pin_under_its_key` registers two `openai` connections, resolves `openai:primary` and `openai:secondary`, and shows the stub receiving `Bearer primary-key` and `Bearer secondary-key`. | pass |
| B | A single connection keeps the bare key | `register_connections_keeps_single_pin_under_bare_kind`. | pass |
| B | The pin match uses the registration key, so the second pin applies | `TurnCredentialPin` carries `provider_id` and `registration_key`; the same test asserts both pins apply rather than the first shadowing the second. | pass |
| B | A locator per active connection, none for a disabled row | `src/core/session_selection.rs::connection_credential_locators` emits one entry per active connection keyed by `registration_key`. | pass |
| C | The five call sites share the resolver | `resolve_model_select_target` and `resolve_turn_provider` (`src/core/session_selection.rs`), `ExecMode::parse_model` (`src/exec.rs`), `headless::split_model_selection` (`src/headless.rs`), `cmd_models` (`crates/codegg-cli/src/main.rs`); `model_select_resolves_one_of_two_named_connections` and `turn_provider_key_stays_bare_until_a_second_connection_exists` pin two of them against a live store. | pass |
| C | `codegg models` names both connections | `cli-models.txt` beside the lane receipt, and the lane assertion `codegg models names both connections`. | pass |
| D | The grammar cannot silently revert | `scripts/check_model_select_convergence.py` extended; `--self-test` prints `model-select-convergence self-test ok (6 cases)`. | pass |
| D | The four documents are updated | `architecture/provider.md` (grammar, precedence, registry key), `docs/cli.md`, `docs/providers.md`, `.opencode/skills/provider-auth/SKILL.md`. | pass |
| E | One receipt records both names and both turns | `plans/closure/acceptance-usability-corrective/receipts/a2a3a4-lane-20261209T095008Z/receipt.json`, 29 assertions, 0 failed. | pass |
| 1 | `kind:name/model` resolves to exactly one connection; each refusal has its own code; a name pointing at two endpoints cannot exist | §3 and WP A above; `EggpoolProvisioner::create_connection` already refuses a second endpoint under one name (`EggpoolError::NameTaken`), which the lane re-proves from the user side (`a second endpoint under the same name is refused`). | pass |
| 2 | Both connections are listed and both are callable, proven live | Lane assertions `the picker commits the first connection's address`, `the picker commits the second connection's address`, `a turn selected by the second connection's name runs`, `the first turn spent alpha's credential`, `the second turn spent beta's credential`. | pass |
| 3 | Legacy and `other:` behaviour unchanged, existing suites green | The unqualified path is one delegation; `model_preference_convergence.inc` keeps its existing members; `scripts/verify.sh quick` and the full sweep are green (§4). | pass |
| 4 | `Provider::id()` still returns the implementation id | `register_connections_keeps_each_same_kind_pin_under_its_key` asserts `primary.id() == "openai"` and `secondary.id() == "openai"` for two instances registered under `openai:primary` and `openai:secondary`, and asserts `registry.get("openai")` is `None` because a bare key that matches two instances must refuse rather than pick. | pass |
| 5 | One receipt records the two names, both durable connection ids, and a `codegg models` listing naming both | The receipt's `model_selects` is `['openai:alpha/gpt-4o-mini', 'openai:beta/gpt-4o-mini', 'openai:alpha/gpt-4o-mini']`; `pins_before` and `pins_after` carry the durable ids; `provider_listing` is `cli-models.txt`. | pass |

## 3. Production implementation evidence

**The grammar** is one module, `crates/codegg-core/src/session/qualified_model.rs`.
It owns the spelling table, `ModelAddress::parse` (total, allocation-only,
never reads the store), `is_grammar_safe_name`, `qualify`, `registration_key`,
`model_address`, `kind_of_segment`, and `resolve_qualified_model` — the single
store-backed resolution. `QualifiedResolution` distinguishes a live connection
from a row that is present but not selectable, so a caller cannot read the
second as the first.

**The registry** (`crates/codegg-providers/src/provider_core.rs`) separates
registration key from implementation identity. `register_as` inserts under the
key while `register` keeps its signature and stores under `id()`; `get` tries
the exact key and then scans by `id()`, refusing when that scan is ambiguous
because a credential is baked into the instance; `get_any_of_kind` answers
capability questions only. `TurnCredentialPin` carries `provider_id` *and*
`registration_key`, and `resolve_provider_registrations` returns every pin's
key so two pins of one kind both apply.

**The session layer** (`src/core/session_selection.rs`) adds the kind/key
split: `runtime_provider_key`, `pinned_registration_key`,
`pool_resolved_provider_key`, `user_resolved_provider_key`,
`target_from_resolution` and `qualified_model_error`. Every config- and
profile-keyed lookup stays kind-keyed, because a registry key read as a kind
matches nothing — that mismatch is how a pinned turn loses its credential
while the key it asked for is correct.

**The call sites** are the five the plan names, and each now resolves through
the one grammar. `codegg models` takes its headings from the registration key,
which is what makes the listing name both connections instead of printing one
heading twice.

**The picker** is A002 §5/§6 and is recorded here because the plan scopes it
here: `crates/codegg-tui/src/components/dialogs/model.rs::build_model_rows`
offers one row per active connection of a kind, `row_is_current` decides which
single row carries the tick, and `row_rank` starts the cursor on the bound row,
then the focused one, then position. The label work is A004's and is not
duplicated.

**The guard** (`scripts/check_model_select_convergence.py`) now also asserts
that the qualified path reaches `resolve_model_select_target` and that the
registration key is what the registry is asked for. Its `--self-test` injects
the defect and proves rejection in six cases.

## 4. Verification executed

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
python3 scripts/check_model_select_convergence.py --self-test
python3 scripts/codegg_a2a3a4_lane.py
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib -- qualified_model
CARGO_BUILD_JOBS=2 cargo test -p codegg-providers --lib -- register_connections
```

### Results

- `scripts/verify.sh quick`: **145 guards passed, 0 failed** in 77.9 s, then
  `Quick verification passed.`
- `scripts/check_model_select_convergence.py --self-test`:
  `model-select-convergence self-test ok (6 cases)`.
- The live lane: **29 assertions, 0 failed**. Receipt
  `plans/closure/acceptance-usability-corrective/receipts/a2a3a4-lane-20261209T095008Z/receipt.json`,
  9 frames, 5 stub completions, binary mtime `2026-12-09T09:50:08Z`.
- `codegg-core` library: 15 tests in the grammar module, all passing.
- `codegg-providers` library: 364 tests, all passing.

### What the lane did

One isolated lane drove the interactive TUI through `tui-test` (`xtermjs`,
45 rows) with a loopback stub standing in for the provider, so no credential
left the machine and none was needed. It connected two connections of one
kind under the names `alpha` and `beta`, selected each by name in `/models`,
ran a turn on each, and then re-keyed `alpha`.

The evidence that matters for this milestone:

- `model_selects` is `['openai:alpha/gpt-4o-mini', 'openai:beta/gpt-4o-mini',
  'openai:alpha/gpt-4o-mini']` — the picker committed a *qualified* address
  each time, including going back to alpha.
- The stub saw `Bearer alpha-lane-key` on the first turn and `Bearer
  beta-lane-key` on the second, so the second connection was not merely
  listed, it was spent.
- `connections_before` holds `alpha` (`810eee44…`) and `beta` (`883927d6…`),
  both `openai`, both `active`, both revision 1 — two same-kind connections
  live at once, which the baseline tree could not do.
- `cli-models.txt` names both.

The lane's first picker step runs sessionless, and that is a property of the
product rather than of the harness: a `/models` choice made before any turn
lands on the tab and only becomes a durable `ModelSelect` when the first prompt
creates the session. The assertion is therefore read after the first turn, and
the record states it rather than asserting a write that has not happened yet.

The closing full gate is recorded in §13 as a dated amendment, measured on the
tree that carries this record.

## 5. Invariant review

- **`Provider::id()` is implementation identity.** A connection is never
  smuggled into it: `register_as` keys the map, `id()` still answers the
  builtin, and two keyed instances of one kind both answer `openai` (§2).
- **A name resolves to at most one connection.** No path retries an unknown
  name against another kind, and `EggpoolError::NameTaken` still forbids one
  name pointing at two endpoints.
- **Legacy `provider/model` and `other:` are unchanged.** The unqualified path
  delegates to `resolve_legacy_model_string`; `other:` is consumed before the
  kind/name split, which the precedence table test pins.
- **The turn path never substitutes another connection for a refused name.**
  `QualifiedResolution` separates present-but-unselectable from live, and the
  refusal is typed.
- **No `#[allow]`, no weakened guard, no removed or ignored test.** The one
  test this milestone rewrote is
  `unbound_model_rows_use_the_focused_loaded_connection`, and §6 records why.

## 6. Failure and recovery review

- **Two same-kind connections in one process** was the defect: the registry
  was keyed by implementation id, so the second instance replaced the first.
  With enforcement in place the second is a distinct key and a bare lookup
  that could match either refuses instead of picking.
- **A bare key that matches two instances** returns `None` from `get` rather
  than the first match. Picking would silently rotate a user's credential.
- **A name that is disabled between argument parse and turn admission** is
  refused at admission, not replaced.
- **A restart** changes nothing: the resolver reads the connection store and
  no process state is cached across it.
- **A sessionless `/models`** asks for `ProviderConnectionList` directly,
  because connection identity is not a session fact.
- **The one test that changed meaning.**
  `unbound_model_rows_use_the_focused_loaded_connection` asserted that the
  other connection of the kind must be *hidden*. That is the opposite of the
  contract this milestone lands, so it was rewritten as
  `unbound_model_rows_list_every_connection_and_start_on_the_focused_one`,
  which asserts both rows exist, that the cursor starts on the focused one,
  and that nothing carries a tick; and
  `bound_model_uses_its_selected_connection_over_the_focus` was re-pointed at
  the tick and cursor rule instead of the absence of a row. No coverage was
  dropped: the property each originally protected is asserted, on the new
  shape.

## 7. Migration and compatibility review

No schema change and no migration. `provider_connections` already distinguished
same-kind rows by display name and `provider_connection_models` was already
keyed by connection. Legacy strings resolve exactly as before. New names are
restricted at creation; existing names outside the set stay listed and
reachable through `/connections`, and their string form is refused with the
reason named. Rollback is the ordinary one: the change set is additive and no
durable row's meaning changes.

## 8. Security review

No credential is logged, and the lane's stub shows only the bearer each turn
spent, which is the assertion. A registration key names a connection, never a
secret; `get`'s ambiguity refusal exists precisely so a credential-bearing
instance is never chosen by a scan. The lane ran in an isolated `HOME`,
`XDG_*`, `TMPDIR` and `CODEGG_DAEMON_HOME` under `/private/tmp`, against a
loopback endpoint, with no provider credential present.

## 9. Documentation and operations

- `architecture/provider.md` — the grammar, the precedence rule, the registry
  key convention, and the dated `## Source verification` note.
- `docs/cli.md` — the accepted model string for `codegg models` and
  `codegg exec --model`.
- `docs/providers.md` and `.opencode/skills/provider-auth/SKILL.md` — how a
  name is chosen and what a name may contain.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | A pre-existing connection whose name contains `/` or a leading colon cannot be addressed by a model string. | The row stays usable through the session pin and `/connections`, and the string form is refused as unknown with the names that do exist. | None in this milestone: D1's restriction is prospective by design. A rename flow, if the owner wants one, is its own plan. |
| low | `ProviderRegistry::get`'s ambiguity scan is linear in the number of registered instances. | Bounded by the connection count of one kind, which is small. | None. |

No critical, high or medium finding remains.

## 11. Roadmap disposition

Milestone **closed**. A002 is what A001's criteria 1 and 2 were carried to, so
the addendum's rule ("A001 does not close on its own: its criteria 1 and 2 are
discharged by A002") is satisfied and A001 closes with it.

## 12. Registry updates

- `plans/registry.md`: the `Acceptance and usability corrective` row for A002
  moves from **ready** to **closed**, and the A001 row moves from **active**
  to **closed** with the carrying sentence discharged.
- No other row changes: nothing registered depends on A002 as a hard edge
  (A003 and A004 record it as a soft interface dependency).

## 13. Closing gate — 2026-12-09

`scripts/verify.sh full` was run on the tree that carries this record and ended
with `Full verification passed.` and `FULL_EXIT=0`; the log is
`/tmp/a234-full2.log`.

| Stage | Result |
|---|---|
| Guards, tier `all` (145 plain + 117 self-tests) | **262 passed, 0 failed** in 331.2 s |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo nextest run --workspace --locked --profile ci` | **18,591 tests run: 18,591 passed, 12 skipped** in 429.407 s |
| Bounded feature pass, library selector | 107 tests run: 107 passed, 5,357 skipped |
| Bounded feature pass, two binaries | 137 tests run: 137 passed |

The first full run on this tree **failed**, and this record keeps that rather
than reporting only the green re-run: `cargo clippy -D warnings` rejected
`clippy::type_complexity` on the four-element row tuple in the A003 re-point
test (`src/core/eggpool.rs`). The repair is a type alias plus a one-line
description, not an `#[allow]`. `scripts/verify.sh quick` was also green on this
tree: **145 guards passed, 0 failed** in 77.9 s.

These closure-record and registry edits do not change code; the gate measured
the production and test tree described above.
