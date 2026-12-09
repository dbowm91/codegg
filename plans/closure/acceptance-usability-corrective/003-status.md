# Acceptance and usability corrective A003 — Closure Status

Status: **closed**

Source implementation plan:

- `plans/implementation/acceptance-usability-corrective/003-rotation-survival.md`

Source subsystem roadmap:

- `plans/subsystems/acceptance-usability-corrective-addendum.md#5-milestones`

Repository baseline reviewed: `88e3a79ba2c82ca1c560ab108477b360be5a53bb`
(branch `feat/auto-20261128-eff72923`)

Implementation commits or pull requests: none — the change set is uncommitted
on this tree. The gate results in §4 were measured on the tree that carries
this record.

## 1. Executive finding

A successful re-key under an existing connection name leaves every session
that pinned that connection able to run its next turn with no manual
selection, and a rotation that cannot be followed is refused with a sentence
that names the connection's display name rather than its UUID.

D1 was taken as recommended: the pin is re-pointed in the transaction that
publishes the replacement. The move is provably identity-only, because the
replacement is found by `(provider_kind, display_name)` and
`EggpoolError::NameTaken` already forbids one name from addressing two
endpoints — so a rotation under one name cannot move the endpoint, the TLS
policy or the scope. The statement sits after the new row is active and
inside the same transaction, so a rotation that fails its probe leaves the old
row active and every pin untouched.

The live lane proves the whole claim in one run: a turn on `alpha`, a `/connect`
re-key of `alpha`, and then **the same session** running again with no
`/models` and no `/connections`. The stub saw the pre-rotation turn present
`Bearer alpha-lane-key` and the post-rotation turn present
`Bearer alpha-lane-key-2`, so the session did not merely start — it spent the
new credential.

## 2. Requirement-to-evidence matrix

| WP / criterion | Requirement | Evidence | Result |
|---|---|---|---|
| A | A rotation re-points the sessions pinned to the retired id | `src/core/eggpool.rs`, in the publish transaction: `UPDATE session SET provider_connection_id = ?, provider_connection_revision = 1, model_catalog_revision = ? WHERE provider_connection_id = ?`, scoped to the retired id. `connection_replacement_repoints_only_sessions_pinned_to_the_retired_id` asserts two pinned sessions move to the replacement id at revision 1 with the new catalog revision. | pass |
| A | A sibling rotation does not touch sessions pinned elsewhere | The same test's `session-sibling` fixture is pinned to the sibling connection at revision 9 and keeps that id, revision and `sibling-catalog`; the unpinned session stays unpinned. | pass |
| A | A re-key that fails its probe leaves the old row active and the pins untouched | The statement runs only inside the transaction that already published the new active row; the compensating path does not reach it. `a_name_may_not_address_two_endpoints` covers the refusal that produces no replacement at all. | pass |
| B | An unrepaired session is refused with the connection's display name | `src/core/session_selection.rs::pinned_connection_state_message` names the display name and keeps the id as detail; `SelectionUpdateOutcome::StaleRevision` carries `current_connection_name` and `selection_outcome_message` names it. `src/core/daemon_turns.rs` routes both pin refusals through those helpers. | pass |
| B | No refusal is only a UUID | `a_disabled_pin_is_refused_by_the_connection_name`, `a_pin_with_no_name_is_refused_by_the_id_once` (an empty name prints the id once, not twice) and `a_moved_revision_is_refused_by_the_connection_name`. | pass |
| B | A pinned row that is gone says so | `pinned_connection_missing_message` and its test `a_missing_pin_says_the_row_is_absent`. This is the one classification that cannot name the connection: there is no row to read a name from, and the record states it rather than papering over it. | pass |
| C | A pinned session survives a re-key with no manual selection, proven live | Lane assertions `the pre-rotation turn completes`, `the pre-rotation turn spent the original credential`, `the re-key notice names alpha`, `the superseded row is retired and replaced`, `the same session runs again with no manual selection`, `the pin moved to the replacement`, `the post-rotation turn spent the replacement credential`. | pass |
| C | A second run with an endpoint edit refuses, naming `alpha` | Lane assertions `a second endpoint under the same name is refused`, `the refusal names alpha rather than its UUID`, `the refused edit left the connections unchanged`. | pass |
| 1 | A re-key leaves a pinned session able to run, proven live | §3 and WP C above. | pass |
| 2 | An endpoint, TLS or scope change does not re-point a session; it refuses by display name | The refusal is produced one layer earlier than the plan assumed — see §6 — and the sentence names the connection. | pass |
| 3 | A rotation of one name does not touch sessions pinned to another connection of the same kind | The `WHERE provider_connection_id = ?` scope, asserted by the sibling fixture. | pass |
| 4 | A rename makes the old string refuse as unknown; it does not follow | A new name is a new connection (`create` adds a sibling), so the old strings resolve to nothing: `unknown_name_reports_the_names_that_exist` and `unknown_provider_is_distinct_from_an_unknown_name` in the grammar module. | pass |
| 5 | One receipt records the pre-rotation turn, the re-key, the post-rotation turn and the durable pin | `plans/closure/acceptance-usability-corrective/receipts/a2a3a4-lane-20261209T095008Z/receipt.json`: `pins_before` and `pins_after` are quoted in §3. | pass |

## 3. Production implementation evidence

**The re-point.** `EggpoolProvisioner` (`src/core/eggpool.rs`) publishes the
replacement and then, for the retired id only, moves every session's
`provider_connection_id`, `provider_connection_revision` and
`model_catalog_revision` in the same transaction. One statement, no new table,
no cross-crate write: the connection store owns connection rows and the
provisioner owns this transition.

**The log line.** One `tracing::info!` per re-point with the retired id, the new
id, the display name and `sessions_repointed`. No credential material.

**The sentences.** A pin refusal is now built by one owner each:
`pinned_connection_state_message(connection_id, display_name, state)` and
`pinned_connection_missing_message(connection_id)` in
`src/core/session_selection.rs`. `SelectionUpdateOutcome::StaleRevision` gained
`current_connection_name`, so the `selection_revision_conflict` refusal names the
connection the operator picked and keeps the id as a parenthetical detail.

**Name restriction at creation.** A new display name must satisfy
`is_grammar_safe_name` (A002 D1), which is what makes a rotation's replacement
addressable by string at all. The refusal for a name outside the set names the
reason instead of accepting a row that no model string could reach.

**The durable record, as the lane read it.**

- `pins_before`: session `9b4752b1-f1eb-478b-b2c5-f3bd7ec24a7a` pinned to
  `810eee44-0fd4-44bf-a890-70f0894457ec` (`alpha`, revision 1).
- `pins_after`: the **same** session pinned to
  `0a0c4d49-be8c-4dcd-b518-7cea481a3902` (the replacement `alpha`, revision 1).
- `connections_after`: the retired `810eee44…` is `disabled` at revision 2, the
  replacement `0a0c4d49…` is `active`, and `beta` (`883927d6…`) is untouched at
  revision 1.

## 4. Verification executed

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
python3 scripts/codegg_a2a3a4_lane.py
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib -- eggpool::
CARGO_BUILD_JOBS=2 cargo test -p codegg --lib -- session_selection::
```

### Results

- `scripts/verify.sh quick`: **145 guards passed, 0 failed** in 77.9 s, then
  `Quick verification passed.`
- The live lane: **29 assertions, 0 failed**; the seven assertions this
  milestone owns are named in §2 WP C.
- `connection_replacement_repoints_only_sessions_pinned_to_the_retired_id` and
  the four refusal tests pass.

The closing full gate is recorded in §7 as a dated amendment, measured on the
tree that carries this record.

### How the lane proved it

The lane re-keyed through the real `/connect` dialog with a reviewed latch, so
the replacement was produced by the product's own write and not by a fixture.
It then typed a second prompt into the **same** tab and asserted `the same
session runs again with no manual selection` before reading the durable pin
from the store, because a turn that merely started would not prove the pin had
moved. The credential the stub received is the discriminator:
`alpha-lane-key` on the pre-rotation turn, `alpha-lane-key-2` on the
post-rotation one.

## 5. Invariant review

- **A turn never runs against a connection the session did not choose.** The
  re-point moves the pin to the connection that *is* the same name, same
  endpoint, same TLS policy and same scope; nothing else is substituted.
- **A re-point happens only when identity is unchanged.** By construction: the
  replacement is found by `(provider_kind, display_name)` and `NameTaken`
  forbids a name from addressing a second endpoint.
- **A session pinned to a connection with no successor is refused, never moved
  to a sibling.** The statement is scoped `WHERE provider_connection_id = ?`,
  and a kind with a sibling is exactly the case the test pins.
- **`classify_durable_model_selection` stays read-only.** It was not given a
  write. The repair happens in the connection transaction, before any turn
  classifies.
- **No `#[allow]`, no weakened guard, no removed or ignored test.**

## 6. Failure and recovery review

- **A rotation whose probe fails** leaves the old row active and the pins
  untouched, because the new row becomes the replacement only after a
  successful probe and the statement lives inside that transaction.
- **A daemon restart** changes nothing: the pin is durable and the repair is a
  write, not process state.
- **Concurrent sessions on the rotated connection** are all re-pointed by the
  same statement; `sessions_repointed` reports how many.
- **Sessions retired before this repair landed** stay on
  `ConnectionNotSelectable` and need one manual selection. A back-fill is out
  of scope per §9 of the plan and is recorded here rather than performed.
- **The plan's in-place `update` case, discharged differently.** D1's case 1
  is "an in-place `update` that changed the endpoint, TLS policy or scope". On
  this tree no production caller of
  `ProviderConnectionStore::update` changes a live connection's endpoint: a
  re-key goes through `create`, which mints a new id and adds a sibling under a
  new name. The refusal the case asks for is therefore produced one layer
  earlier, by `EggpoolError::NameTaken`, and the lane observes it from the
  user side. The consequence for the positive half of that plan clause is
  recorded in §10: if such a caller is ever added, the pin will classify as
  `RevisionMoved` and the turn is refused by display name — safe, but the
  revision write must land with that caller.

## 7. Migration and compatibility review

No schema change and no migration; the re-point writes existing columns. A
session pinned to a connection retired before this repair keeps its old id and
is refused once, by name. Rollback is the ordinary one: the change set is
additive and no durable row's meaning changes.

## 8. Security review

The re-point touches ids and revisions, never a secret. The retired secret is
still pruned by `prune_superseded_credential` on the existing rule, and
`rotation_never_prunes_a_credential_another_connection_still_binds` still
holds. The lane ran in an isolated `HOME`, `XDG_*`, `TMPDIR` and
`CODEGG_DAEMON_HOME` under `/private/tmp` against a loopback stub, with no
provider credential present.

## 9. Documentation and operations

- `architecture/provider.md` — the rotation and pin lifecycle, the
  `selection_revision_conflict` sentence, and the dated
  `## Source verification` note.
- `architecture/session.md` — a durable selection survives a rotation.
- `docs/providers.md` — what a re-key does to running sessions.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| low | The plan's "in-place `update` with unchanged identity re-points the pinned sessions' revisions" clause has no production caller on this tree, so it is unimplemented as written. | Nothing today: a re-key mints a new id and the provisioner re-points. A future in-place update that leaves an endpoint unchanged would make pinned sessions classify `RevisionMoved` and refuse once, by display name. | If such a caller is added, its transaction must carry the revision write. `ProviderConnectionStore::update` is the seam, and it deliberately knows nothing about sessions. |
| low | A connection retired before this repair leaves its sessions needing one manual selection. | Bounded to rows that predate the change. | None: back-fill is out of scope per the plan's §9 and this record states it. |

No critical, high or medium finding remains.

## 11. Roadmap disposition

Milestone **closed**. A004's dependency on A003 is soft (it names connections in
refusals), and A004 lands with it.

## 12. Registry updates

- `plans/registry.md`: the `Acceptance and usability corrective` row for A003
  moves from **ready** to **closed**, naming the receipt and the re-point.
- No other row changes: nothing registered depends on A003 as a hard edge.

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
