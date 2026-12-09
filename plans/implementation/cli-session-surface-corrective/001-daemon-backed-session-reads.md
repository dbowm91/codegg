# CLI Session Surface Corrective L001 — Daemon-backed session reads

Status: ready for handoff
Repository baseline: `1f654c6fc` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/cli-session-surface-corrective-addendum.md#5-milestones`

Long-term requirements:

- `plans/000-long-term-specification.md` (one durable answer per question; user-visible surfaces)
- `plans/001-terminology-and-domain-model.md` (project and session identity)

Applicable ADRs: none new. The daemon catalog is already the session authority
(`architecture/session.md`, `architecture/project_catalog.md`, `architecture/core.md`); this
milestone changes which store the process CLI reads, not who owns session state.

Primary class: capability

## 1. Objective

`codegg sessions`, `codegg session <id>` and `codegg export <id>` answer from the running
daemon's catalog, so a session the TUI shows is a session the CLI shows. The workspace-local
legacy store stays reachable only through an explicit `--local`, never as a silent fallback.

## 2. Why this milestone is ready

- The daemon already serves every request the read path needs: `SessionList { project_id,
  show_archived, limit }`, `SessionLoad { session_id }` and `SessionMessagesLoad { session_id }`
  (`crates/codegg-protocol/src/core.rs`), with arms in `src/core/daemon_sessions.rs`.
- `DaemonHandler::resolve_session_list_project` (`src/core/daemon_refresh.rs`) accepts a
  directory as well as a `ProjectId`, so the CLI can send its working directory and needs no
  project lookup of its own.
- The CLI already owns the client pattern: `cmd_launch` connects with
  `DaemonPaths::resolve_for_endpoint` plus `SocketCoreClient::connect`, and
  `fetch_scratch_usage_report` shows the bounded `request_bounded` shape with a named timeout.
- `--cwd` is applied with `std::env::set_current_dir` before dispatch, so `env::current_dir()`
  is already the intended scope input.
- No schema change, no migration and no protocol change are required.

## 3. Current implementation evidence

- `cmd_sessions`, `cmd_session_view`, `cmd_export` and `cmd_import` (`crates/codegg-cli/src/
  main.rs`) all call `storage::init_migrated_legacy_project_store(Path::new(&project_dir))`
  with `env::current_dir()`. `cmd_import` is L002's; the other three are this milestone's.
- `SessionStore::list` and `list_with_offset` filter on `session.project_id = ?`. The catalog
  stores a canonical project UUID in that column and binds through `session_project_binding`,
  so passing the working-directory path could not match even against the right file.
- Measured 2026-12-09: the daemon catalog held 529 sessions and 291 messages; both
  `~/.codegg/sessions.db` and the workspace store held 0. `codegg sessions` printed
  `No sessions found.` and `codegg session <live-uuid>` returned `Storage(NotFound(...))`.
- `cmd_export` defaults to `session-<id>.json` in the working directory and always writes a
  file; `docs/cli.md` documents the command as exporting to stdout.
- `SessionLoad` is not a pure read: when the session has no explicit selection the daemon calls
  `apply_model_preference_best_effort`, which can write the principal's preference. A `session`
  command described as a view must not do that silently (D1).
- `cmd_sessions` and `cmd_session_view` slice `&s.id[..8]`; a short or non-ASCII persisted id
  panics instead of reporting.
- `crates/codegg-cli/tests/cli_protocols/` is the CLI protocol family. Its `.inc` members spawn
  the real binary through `env!("CARGO_BIN_EXE_codegg")` (see `node.inc`), which is the harness
  this milestone's tests extend.
- No guard covers the process CLI. `check_command_catalog_ownership.py` and
  `check_command_argument_contract.py` audit the daemon/TUI slash-command catalog, not
  `codegg <subcommand>`.
- `docs/cli.md` says the session commands use `<project>/.codegg/sessions.db` and that the
  daemon-backed TUI uses the catalog, but never states the consequence: the commands do not see
  daemon sessions.

## 4. Invariants that must not regress

- One durable truth per question: with a reachable daemon, a session list answers from the
  daemon catalog.
- A read never writes. `session <id>` must not change a session's model selection (D1).
- The legacy store is never a silent fallback. If the daemon is unreachable, the command refuses
  with both remedies rather than answering from another store.
- A persisted id never panics the CLI.
- Output shape for `sessions` stays the same four columns, so existing readers keep working.
- No `#[allow]`, no weakened guard, no deleted or ignored test.

## 5. Scope

### In scope

- `sessions`, `session` and `export` reading the daemon catalog.
- A single scope helper and a single `--local` switch.
- A bounded request with a named timeout, and typed refusals for every daemon error code.
- `docs/cli.md`, the architecture statement of the CLI-as-client rule, the storage doc's
  legacy-store scope, one drift guard, and one live receipt.

### Explicitly out of scope

- `import` (L002).
- Any protocol, DTO, storage or migration change.
- `codegg projects` and the `launch --project` discoverability gap (named follow-up).
- Provider/connection surfaces, config format, `/connect`.

## 6. Required production changes

### Decision D1 — what `session <id>` may read

(a) Project-scoped `SessionList { show_archived: false, limit: SESSION_LOOKUP_LIMIT }` with an
exact id filter, then a second bounded call including archived rows only if the first misses.
Read-only, mirrors what the TUI lists, but a session outside the bound cannot be found and the
refusal must say so. **(b)** `SessionLoad`, the daemon's open path, which may apply the
principal's model preference. **(c)** A new read-only `SessionGet` request, which is a protocol
change and therefore a stop condition for this milestone.

**Recommendation: (a)**, with a bounded constant and a refusal sentence that names the bound and
suggests a narrower scope. If the owner needs exact unbounded lookup, stop and report: (c) is a
separate protocol milestone, not a detail of this one.

### Decision D2 — what happens with no reachable daemon

(a) Refuse with a non-zero exit and a sentence naming `codegg daemon start` and `--local`.
**(b)** Fall back to the workspace store silently (rejected: it recreates the defect this line
exists to remove). **(c)** An environment-variable opt-in (rejected: hidden state decides which
truth the user sees).

**Recommendation: (a).**

### Decision D3 — how `export` delivers its envelope

(a) Stdout by default and a file only with `-o`, which is what `docs/cli.md` already documents
and what composition expects. **(b)** Keep the file default and correct the doc.

**Recommendation: (a)**, and the plan must state the compatibility break: a script that relied
on the implicit `session-<id>.json` must pass `-o`.

### Frontend or operator surface

- Add `session_core_client()` beside `cmd_launch`'s connection code, and `SESSION_QUERY_TIMEOUT`
  beside `SCRATCH_REPORT_TIMEOUT`; both are named constants, not inline literals.
- Add `session_scope()` returning `env::current_dir()` with a typed refusal when it is
  unavailable. Never send an empty scope: the daemon rejects it with
  `project_context_required`, which would be an opaque failure.
- `cmd_sessions`: one `SessionList` call; render id prefix, title, status and updated time from
  the DTO. Replace `&s.id[..8]` with a character-safe prefix.
- `cmd_session_view`: D1's route, then metadata only. Assert in a test that the session's
  `has_explicit_selection` state is unchanged.
- `cmd_export`: session metadata plus `SessionMessagesLoad`, serialized as
  `SessionExport { session, messages, version: "2" }` to stdout or to `-o`.
- Map daemon error codes to sentences: `project_context_required`, `project_context_archived`,
  `project_context_not_found`, and any transport error.
- `--local` on all three commands: the existing legacy path, unchanged, documented as the
  standalone/stdio store.

### Protocol and DTOs

None. `export` writes the wire `dto::Session` at version `"2"`; L002's reader accepts `1` and
`2`.

### Security and authorization

`SessionList`, `SessionLoad` and `SessionMessagesLoad` are served under the existing session
capability; no new request is introduced. `sessions` and `session` print metadata only, never
message bodies; `export` prints the body only because that is its documented purpose.

### Documentation and static guards

- `docs/cli.md`: the Sessions section states the daemon is the source, `--local` names the
  standalone store, and `export` names stdout and `-o`.
- `architecture/storage.md`: the workspace-local store's remaining role (standalone/stdio) and
  the fact that the process CLI no longer defaults to it.
- `architecture/session.md` or `architecture/client.md`: the rule that the CLI is a daemon
  client for session reads.
- New `scripts/check_cli_session_store.py` with `--self-test`, wired into `run_guards()`: the
  three read functions reach `init_migrated_legacy_project_store` only inside the `--local`
  arm. The self-test injects an unconditional call and must reject it.
- `docs/test-ownership.toml`: add the `session_reads` member to the `cli_protocols` target's
  rows if the guard requires an explicit entry.

## 7. Ordered work packages

### Work package A — the test must fail first

Intent: prove the defect before fixing it.

Required changes: add `session_reads.inc` to `crates/codegg-cli/tests/cli_protocols/mod.rs`;
spawn an isolated daemon on a temporary `CODEGG_DAEMON_HOME` and `HOME`, create one session
through `SessionCreate`, run the CLI with `cwd` at that project, and assert the session's title
appears.

Acceptance evidence: the member fails against the baseline binary with `No sessions found.`,
and the failure output is recorded in the closure record. A test that passes before the change
is not this work package.

### Work package B — `sessions` reads the daemon

Intent: the list command answers from the catalog.

Required changes: the scope helper, the client, `SESSION_QUERY_TIMEOUT`, the `SessionList` call,
DTO rendering, and the D2 refusal path.

Acceptance evidence: work package A goes green; a second member proves the refusal exit code
and both remedy words on stderr.

### Work package C — `session <id>` is a read

Intent: exact metadata without the write D1 rejects.

Required changes: D1's chosen route and the bounded refusal sentence.

Acceptance evidence: the metadata appears for a catalog session; a member asserts
`has_explicit_selection` is unchanged after the command; a session outside the bound is refused
by name rather than reported absent.

### Work package D — `export` to stdout

Intent: the documented delivery is the real one.

Required changes: metadata plus `SessionMessagesLoad`, envelope version `"2"`, stdout default,
`-o` file writes, and a non-zero exit on any failure.

Acceptance evidence: a member parses stdout as JSON, asserts `version == "2"` and the message
count, and asserts no `session-*.json` was created in the working directory.

### Work package E — `--local`

Intent: standalone sessions stay reachable without becoming the default.

Required changes: the flag on all three commands and one shared store-opening function.

Acceptance evidence: a member seeds the workspace store directly and lists it through
`--local`; the guard passes only with the legacy call behind that arm.

### Work package F — docs, guard and live receipt

Intent: the change is legible and cannot drift back.

Required changes: the documentation edits, the guard with `--self-test`, the ownership entry,
and one live receipt on an isolated daemon home.

Acceptance evidence: `--self-test` rejects the injected unconditional call; the receipt shows a
daemon-created session listed, exported to stdout, and the same store read through `--local`.

## 8. Failure, cancellation, restart and contention semantics

- No daemon: D2 refusal, exit non-zero, no store fallback.
- Transport error or timeout: report the endpoint and the error; never print an empty list.
- Daemon error codes: one sentence each, naming the scope.
- Empty catalog: exit 0 with the existing empty sentence, because an empty answer is a success.
- `cwd` unavailable: refuse before connecting.
- Daemon restart mid-command: report the transport failure; do not retry within the command.
- Concurrent CLI invocations are read-only and take no lock.

## 9. Compatibility and migration

- `sessions` keeps its four-column output; the only behavior change is the source of truth.
- `export` changes its default delivery from file to stdout (D3). `-o` restores the old shape
  and the plan records the break rather than hiding it.
- The envelope grows to `version: "2"`; L002's importer accepts `1` and `2`.
- `--local` is additive; no configuration key and no environment variable is introduced.
- No migration and no data move. Sessions already in the workspace store are not imported by
  this milestone; `--local` reads them where they are.

## 10. Required tests

### Focused unit tests

- Scope resolution: an unavailable `cwd` refuses; a present one is passed verbatim.
- Rendering: a short and a non-ASCII id produce a prefix without panicking.

### Integration tests (`cli_protocols::session_reads`)

- daemon session listed from the working directory (baseline-fails)
- no daemon: non-zero exit, both remedy words, no `No sessions found.`
- `session <id>` prints metadata and leaves `has_explicit_selection` unchanged
- `session <id>` outside the lookup bound is refused by name
- `export` writes version-2 JSON to stdout and creates no file; `-o` writes exactly one
- `--local` lists a seeded workspace store

### Restart and recovery tests

- The list command against a daemon that stops between connect and request reports the transport
  error rather than an empty catalogue.

### Contention and cancellation tests

- Two concurrent `sessions` invocations both answer; neither takes a lock or mutates the store.

### Security and negative tests

- `sessions` prints no message bodies.
- A daemon refusal never falls through to the workspace store.

### Migration and compatibility tests

- The version-2 envelope parses; version-1 handling is L002's.

## 11. Required verification commands

```bash
cargo test -p codegg-cli --test cli_protocols -- session_reads
python3 scripts/check_cli_session_store.py --self-test
scripts/verify.sh quick
scripts/verify.sh full
```

Report each command that actually ran, with its result, in the closure record.

## 12. Documentation updates

- `docs/cli.md` Sessions, `export`, and `--local`.
- `architecture/storage.md` legacy-store scope.
- `architecture/session.md` or `architecture/client.md` CLI-as-client rule.
- `docs/test-ownership.toml` if the new member needs an explicit row.

## 13. Acceptance criteria

1. With a reachable daemon whose catalog holds N sessions for the working directory's project,
   `codegg sessions` lists them; the same test fails against the pre-change binary.
2. `codegg session <id>` prints metadata for a catalog session and leaves the session's model
   selection unchanged.
3. `codegg export <id>` writes the version-2 envelope to stdout, creates no file, and `-o`
   writes exactly one file.
4. With no daemon, the command exits non-zero and names both remedies; it never prints
   `No sessions found.` for an unreachable daemon.
5. `--local` lists workspace-store sessions and is the only path that opens that store.
6. The guard rejects a reinstated unconditional legacy call in its self-test.
7. `scripts/verify.sh full` is green on the closing tree, and one live receipt exists on an
   isolated daemon home.

## 14. Stop conditions

- D1 (c) is chosen: a new request is a protocol milestone, not this one.
- D3 (b) is chosen: the milestone shrinks to documentation and the acceptance criteria change.
- The daemon refuses a legitimate directory scope, or `SessionList` is denied by authorization
  for the local owner.
- The baseline test cannot be made to fail, which means the defect was misdescribed.
- A change would require editing the workspace store's schema.

## 15. Closure evidence required

The failing-before/passing-after output, the test names, the guard self-test output, the
`verify.sh` results by stage, the live receipt path, and the documentation diff. A command that
was not run is recorded as not run.

## 16. Handoff notes

- Never run the live lane against the owner's catalog (`~/Library/Application Support/codegg/
  codegg.db`, 529 sessions). Use a temporary `CODEGG_DAEMON_HOME`, `CODEGG_DATA_HOME` and `HOME`.
- The 529/0 measurements in §3 are reads; do not copy or migrate that database.
- `cli_protocols` tests spawn the real binary; keep their temporary homes under the test's own
  temp directory and clean them up.
- No credential is needed: `sessions`, `session` and `export` do not resolve a provider.
- The daemon must be built from this tree; an older installed binary may not serve the same
  protocol version.
