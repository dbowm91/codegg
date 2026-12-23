# CLI Session Surface Corrective L002 — Import with a daemon contract

Status: blocked
Repository baseline: `1f654c6fc` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/cli-session-surface-corrective-addendum.md#5-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md` (one durable answer per question; user-visible surfaces)
- `plans/001-terminology-and-domain-model.md` (project and session identity)

Applicable ADRs: none yet. D1 option (a) introduces a daemon request, which the planning
process requires to be decided in an ADR before implementation. Option (b) needs no ADR.

Primary class: capability

## 1. Objective

`codegg import` has one truthful contract: it either restores a session into the daemon catalog
with its messages, or it is an explicitly local operation that the command and its documentation
both say is local. It never writes a session into a store the TUI does not read while appearing
to succeed.

## 2. Why this milestone is blocked

- D1 is unanswered: daemon-side import versus `--local`-only import. The two outcomes differ in
  protocol, authorization and scope, so no bounded work package can be written first.
- Option (a) needs an ADR (a new daemon request and a new daemon write path).
- No message-append request exists on the wire, so option (a) cannot be assembled from existing
  requests.

## 3. Current implementation evidence

- `cmd_import` (`crates/codegg-cli/src/main.rs`) builds `CreateSession` with `agent: None`,
  `model: None`, `tags: None`, `provider_connection_id: None`, `provider_connection_revision:
  None`, `model_catalog_revision: None` and `selected_model_id: None`, discarding fields the
  exported `Session` carries.
- `SessionExport.version` is written as `"1"` and never read, so a future format would be
  accepted silently.
- `CoreRequest::SessionCreate { directory, title, project_id, workspace_id }` exists and creates
  a session; there is no request that appends messages to an existing session.
- `cmd_import` opens `init_migrated_legacy_project_store(env::current_dir())`, so the imported
  session lands in the workspace store the daemon does not read.
- L001 ships `export` at envelope version `"2"` with the wire session DTO and message DTOs, so
  the reader must accept both versions.
- A message is passed through as `serde_json::Value`; the store's create path is the only thing
  that decides what a restored message looks like.

## 4. Invariants that must not regress

- No invisible import: after a successful command, the session is in the store the default
  runtime reads, or the command said it was local.
- One transaction: a session and its messages are written together or not at all.
- Bounded: a maximum message count and byte budget are named and enforced before the write.
- Fresh identity: the imported session gets a new id and records its origin; no existing id is
  overwritten.
- No turn interaction: import never starts a turn, emits no approval request and mutates no
  other session.
- The same authorization capability the existing session-create path uses; no new broad grant.

## 5. Decision D1 — which contract `import` has

**(a) A bounded `SessionImport` request.** Carries the envelope's session metadata and messages;
the daemon resolves the directory to a project and workspace, writes the session and messages in
one transaction, and emits one projection event. Symmetric with `export`, but it is a protocol
addition and needs an ADR, a body bound and an authorization decision.

**(b) `--local`-only import.** Document that import restores into the workspace store, that the
daemon does not read it, and require `--local` so the command cannot be mistaken for a catalog
write. Smaller, honest, and asymmetric with `export`.

**Recommendation: (a)** if the owner wants export/import symmetry; **(b)** is acceptable if the
owner accepts that asymmetry and the documentation says so plainly. The plan must not implement
a silent middle: writing to the legacy store while calling the command successful is the defect
this milestone exists to end.

## 6. Required production changes

### If D1 is (a)

- ADR: the request's shape, its authorization class, its bounds, and its failure semantics.
- Protocol: a bounded `SessionImport` request and response with explicit refusal codes.
- Daemon: resolve the directory to a project and workspace through the existing resolver; write
  one closed session plus its messages in one transaction; emit the projection event the TUI
  already handles for a created session.
- CLI: read and validate the envelope (`version` in `{1, 2}`), enforce the bounds before
  sending, map refusals to sentences.
- Tests: protocol round trip, transaction rollback on a mid-write failure, bound refusals,
  duplicate-run behavior, and a live lane that exports then imports and finds the session in
  the catalog.

### If D1 is (b)

- CLI: require `--local`; refuse without it with a sentence that names the reason.
- Docs: `docs/cli.md` `import` states the store and the consequence.
- Tests: the refusal, the `--local` success, and the version gate.

### Documentation and static guards

- `docs/cli.md` `import`; `architecture/storage.md` if the legacy store keeps a documented
  import role.
- Extend `scripts/check_cli_session_store.py` (L001) so `cmd_import` is covered by the same
  recorded rule.

## 7. Ordered work packages

### Work package A — decide D1

Intent: settle the contract before any code.

Acceptance evidence: the decision recorded in this plan and, for (a), an accepted ADR.

### Work package B — envelope reader

Intent: one parser for versions 1 and 2 with an explicit refusal for anything else.

Acceptance evidence: unit tests for both versions and one unknown version.

### Work package C — the write path (option-dependent)

Intent: the chosen contract, bounded and transactional.

Acceptance evidence: the tests named in §10 for the chosen option.

### Work package D — CLI wiring and refusals

Intent: the command says what it did.

Acceptance evidence: a successful run names the destination; a refusal exits non-zero.

### Work package E — docs, guard, receipt

Intent: legibility and drift protection.

Acceptance evidence: the guard covers `cmd_import`; the receipt shows export then import and
the session's presence in the catalog (option a) or the explicit local sentence (option b).

## 8. Failure, cancellation, restart and contention semantics

- Mid-write failure: nothing is committed; the command reports the failure.
- Duplicate run: a second import creates a second session; it never overwrites.
- Concurrent imports: independent transactions; no shared lock beyond the store's own write
  discipline.
- Daemon restart during import: report the transport failure; do not retry within the command.

## 9. Compatibility and migration

- The reader accepts envelope versions `1` and `2`; unknown versions are refused by name.
- New session ids are always minted; the exported id is recorded as origin, never reused.
- No migration of existing workspace-store sessions; that would be its own bounded import.

## 10. Required tests

- Envelope parsing: version 1, version 2, unknown version.
- Bounds: too many messages, message too large, total budget exceeded.
- Transaction: a forced failure after the session row leaves no row and no message.
- Duplicate: two imports produce two sessions with distinct ids.
- Contract: option (a) round trip through the daemon; option (b) refusal without `--local`.

## 11. Required verification commands

```bash
cargo test -p codegg-cli --test cli_protocols -- session_reads
cargo test -p codegg --test core_daemon -- session_import
python3 scripts/check_cli_session_store.py --self-test
scripts/verify.sh quick
scripts/verify.sh full
```

Adjust the member names to the families that exist at handoff; report only commands that ran.

## 12. Documentation updates

- `docs/cli.md` `import`.
- `architecture/storage.md` legacy-store import role (option b) or the new request (option a).
- `architecture/session.md` for the import write path (option a).

## 13. Acceptance criteria

1. After a successful `import`, the session is visible to `codegg sessions` from the same
   working directory, or the command was `--local` and said so.
2. The exported session's model/agent/tags are preserved where the envelope carries them.
3. An unknown envelope version is refused by name with a non-zero exit.
4. A failed write leaves no session and no messages.
5. The bounds are enforced before the write, not after.
6. The drift guard covers `cmd_import`.
7. `scripts/verify.sh full` is green on the closing tree and the receipt exists.

## 14. Stop conditions

- D1 is not answered.
- Option (a) is chosen without an accepted ADR.
- The message-append contract cannot be bounded without a design the owner has not accepted.
- The authorization class for the write cannot be named from existing capabilities.

## 15. Closure evidence required

The decision record (and ADR for option a), the failing-before/passing-after outputs, the
transaction-failure test, the guard self-test, the `verify.sh` results, and the receipt.

## 16. Handoff notes

- Do not run the live lane against the owner's catalog; use an isolated daemon home.
- `SessionExport` version `1` files exist on this machine only in the sense that the code writes
  `"1"` today; L001 changes the writer, so both must stay readable.
