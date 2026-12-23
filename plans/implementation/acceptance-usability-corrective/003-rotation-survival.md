# Acceptance and Usability Corrective A003 — A rotation keeps the sessions that pinned it

Status: ready for handoff
Repository baseline: `88e3a79ba` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/acceptance-usability-corrective-addendum.md#5-milestones`
Long-term requirements:

- `plans/000-long-term-specification.md` (provider identity, durable session selection)
- `plans/001-terminology-and-domain-model.md` (provider connection identity)

Discovered by: the 2026-12-09 acceptance review of `current_issues.md`; not named by A001.
Depends on: A002 (interface — a connection is addressable by name). The repair does not require
A002 to land first, but the refusal text and the re-point both read better once a name exists.

Applicable ADRs: none new. The decision this milestone records is a lifecycle rule inside the
identity model the addendum already fixes: one connection, one name, one endpoint.

Primary class: capability (durability of a user's selection across a credential rotation)

## 1. Objective

A successful re-key under an existing connection name leaves every session that pinned that
connection able to run its next turn without a manual re-selection, and a rotation that cannot be
followed safely refuses with a sentence that names the connection's display name instead of its UUID.

## 2. Why this milestone is ready

- The identity that makes a re-point safe is already exact: `create_connection` refuses a name that
  points at a second endpoint (`EggpoolError::NameTaken`), so a rotation under one name cannot move
  the endpoint, the TLS policy or the scope.
- The session row already carries everything needed to re-point: `provider_connection_id`,
  `provider_connection_revision` and `model_catalog_revision`.
- The classification that today refuses is already typed and centralized in
  `classify_durable_model_selection`, so one production site decides.

## 3. Current implementation evidence

- `EggpoolProvisioner::create_connection` (`src/core/eggpool.rs`) mints a new
  `ProviderConnectionId` on every connect, writes the new row, and retires the superseded row as
  `state = 'disabled', revision = revision + 1`. It then calls `prune_superseded_credential`, which
  deletes the retired secret once no other connection binds it.
- `ProviderConnectionStore::update` (the same module) rewrites endpoint, TLS policy, display name
  and secret reference in place and bumps `revision` on the same id.
- `classify_durable_model_selection` (`src/core/session_selection.rs`) returns
  `DurableModelSelection::ConnectionNotSelectable { connection_id, state }` for a disabled pin and
  `RevisionMoved { connection_id, current_revision }` for a stale revision. Its documentation says
  it "never mutates the session row or substitutes another model", and it does not.
- `src/core/daemon_turns.rs` builds `durable_provider` and `pinned_credential_locator` only for
  `DurableModelSelection::Live`. Every other classification falls back to the pool locator set.
- `connection_credential_locators` (`src/core/session_selection.rs`) emits no entry for a provider
  with more than one active connection. After a rotation that leaves a sibling active, the fallback
  set has no entry for the rotated kind and the turn reaches the ambiguity path.
- The refusal text is built from the connection id, e.g.
  `Connection '<uuid>' is in state '<state>' and cannot be selected.`
- The 2026-12-07 re-key lane (`plans/closure/session-panel-information-and-snippet/receipts/`,
  frames `proof-rekey-alpha-*.png`) ends with the session pinned to the new connection
  `e3032038…`. That is what a manual `/models` selection leaves behind; nothing records whether the
  pre-rotation pin would have continued untouched. No JSON receipt exists for that lane.

## 4. Invariants that must not regress

- A turn never runs against a connection the session did not choose.
- A re-point happens only when the connection's endpoint, TLS policy and scope are unchanged.
- A session pinned to a connection with no successor is refused, never moved to a sibling.
- `classify_durable_model_selection` stays read-only for callers that only classify.
- No `#[allow]`, no weakened guard, no removed or ignored test.

## 5. Scope

In: the rotation and in-place-update write paths, one re-point rule, the refusal text, the tests
that pin both, one receipted live lane.

Out: A002's grammar and registry; A004's presentation; any schema migration; changing what
`NameTaken` permits; a rename migration for model strings.

## 6. Required production changes

### Decision D1 — re-point where the identity is unchanged (recommended), refuse where it is not

Recommended: re-point in the transaction that changes the connection, because the move is provably
identity-only (same name, endpoint, TLS policy and scope; only the credential and the id differ).
Two cases must not be re-pointed:

1. an in-place `update` that changed the endpoint, TLS policy or scope — the pinned model may no
   longer exist and the destination was never chosen by the user; refuse typed and name the
   connection;
2. a rename — sessions pinned by id stay valid, but any string naming the old name stops resolving
   and must say so (`unknown_connection_name`), never follow the rename silently.

Alternative, if the owner prefers no write on rotation: emit a typed `connection_rotated` notice and
re-bind at turn admission when the same name has one active successor at the same endpoint. Stop and
report before taking this route: it puts a write on the turn path and needs its own authority review.

### Storage and transaction

- In `create_connection`'s publish transaction, after the new row is active and the superseded row is
  disabled, update `session.provider_connection_id`, `provider_connection_revision` and
  `model_catalog_revision` for every session whose pin is the retired id **and** whose connection
  endpoint, TLS policy and scope are unchanged. One statement, same transaction, no new table.
- In `update` with an unchanged endpoint/TLS/scope, update the pinned sessions' revision and catalog
  revision. With a changed endpoint/TLS/scope, leave the pins untouched.

### Classification and turn admission

- `ConnectionNotSelectable` and `RevisionMoved` keep their meaning; after the re-point they are
  reached only when the repair did not apply.
- `daemon_turns` gains one explicit sentence for the unrepaired cases: the connection's display name
  and state, with the UUID kept as a detail rather than the whole message.

### Observability

- Log one line per re-pointed session with the retired and the new connection id and the name. No
  credential material.

## 7. Ordered work packages

### A — The re-point rule

Intent: rotation and in-place credential update re-point only when identity is unchanged.
Acceptance evidence: tests for a rotation (new id, disabled old, sessions moved), an in-place
credential update (same id, revision bumped, sessions moved), an endpoint change (pins untouched),
and a sibling rotation that must not touch sessions pinned elsewhere.

### B — The named refusal

Intent: an unrepaired session is refused with the connection name.
Acceptance evidence: a message test asserting the display name and the state, and that no message
is only a UUID.

### C — The live lane

Intent: a pinned session survives a re-key with no manual selection.
Acceptance evidence: a receipt under `plans/closure/acceptance-usability-corrective/receipts/`
recording: a turn on `alpha`, a `/connect` re-key of `alpha`, the *same* session's next turn
completing with no `/models` or `/connections`, and the durable pin reading the new connection id;
frames at 150x45. A second run with an endpoint edit must refuse, naming `alpha`.

## 8. Failure, cancellation and restart semantics

A rotation that fails its probe leaves the old row active and the pins untouched, because the new row
only becomes the replacement after a successful probe. A daemon restart changes nothing: the pin is
durable and the repair is a write, not process state. Concurrent sessions on the rotated connection
are all re-pointed by the same statement.

## 9. Compatibility and migration

No schema change. The re-point writes existing columns. Sessions pinned to a connection that was
retired before this repair landed stay on `ConnectionNotSelectable` and need one manual selection;
the closure record must state that a back-fill is out of scope, or include a bounded one-shot
statement if the owner asks for it.

## 10. Required tests

Rotation, in-place update, endpoint change, rename, sibling rotation, no-successor refusal, and a
read-only classification test proving `classify_durable_model_selection` still writes nothing. Each
new test must be shown able to fail against the unfixed tree. The storage suite runs against
`isolated_pool()`.

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 scripts/verify.sh quick
CARGO_BUILD_JOBS=2 scripts/verify.sh full
cargo test -p codegg-core --lib
cargo test -p codegg --lib
```

## 12. Documentation updates

`architecture/provider.md` (rotation and pin lifecycle), `architecture/session.md` (a durable
selection survives a rotation), `docs/providers.md` (what a re-key does to running sessions).

## 13. Acceptance criteria

1. A re-key under an existing name leaves a session pinned to it able to run its next turn with no
   manual selection, proven live.
2. An endpoint, TLS or scope change does not re-point a session; it refuses with the connection's
   display name.
3. A rotation of one name does not touch sessions pinned to another connection of the same kind.
4. A rename makes the old string refuse as unknown; it does not follow.
5. One receipt records the pre-rotation turn, the re-key, the post-rotation turn and the durable pin.

## 14. Stop conditions

Report rather than improvise when: the repair needs a schema migration or a back-fill the owner has
not asked for; the owner chooses D1's alternative; a rename would have to rewrite model strings; or a
live run needs a model outside the authorized set.

## 15. Closure evidence required

`plans/closure/acceptance-usability-corrective/003-status.md` with the matrix, the receipt path and
the registry row updated in the same commit.

## 16. Handoff notes

This touches the transaction that creates a connection, which is the one write the credential probe
gates. Read `create_connection` end to end before editing: the re-point must sit after the new row is
published and must not run on the compensating path. Batch the build.
