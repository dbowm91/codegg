# CLI Session Surface Corrective Addendum

Status: proposed

Long-term references:
- `plans/000-long-term-specification.md` (one durable answer per question; user-visible surfaces)
- `plans/001-terminology-and-domain-model.md` (project and session identity)

Related ADRs:
- None required. The daemon catalog is already the session authority (`architecture/session.md`,
  `architecture/project_catalog.md`, `architecture/core.md`). This pass changes which store the
  process CLI reads; it does not decide a new owner or a new identity.

## 1. Purpose and ownership boundary

A read-only audit at `1f654c6fc` found the CLI's session family answering from a different store
than the daemon the TUI talks to. `codegg sessions`, `codegg session <id>`, `codegg export <id>`
and `codegg import` all open `<cwd>/.codegg/sessions.db`; the daemon's catalog held 529 sessions
while that workspace store held 0, so `codegg sessions` printed `No sessions found.` and
`codegg session <uuid>` answered `Storage(NotFound(...))`.

This line owns the CLI's session read path, the import contract, and the drift guard that keeps
the CLI from silently returning to the workspace store. It does not own the daemon's session
semantics, the TUI's session list, the provider and connection surfaces (closed under the
acceptance and usability line), or the configuration format.

## 2. Work classification

- **Capability** — `sessions`, `session` and `export` answer from the daemon catalog; `import`
  restores into it.
- **Invariant** — one durable truth per question; a read never writes; the legacy store is never
  a silent fallback; a persisted id never panics the CLI.

## 3. Non-goals

- No schema change and no migration: the daemon already stores what these commands need.
- No `codegg projects` in L001. The missing project listing (the `launch --project` gap the audit
  recorded) is a named follow-up, not this line's scope.
- No change to config files, `/connect`, or provider connection management.
- No change to the TUI's session list or to daemon session semantics.

## 4. Current state

Measured 2026-12-09 at `1f654c6fc`:

- Daemon catalog `~/Library/Application Support/codegg/codegg.db`: 529 sessions, 291 messages.
- Workspace store `<cwd>/.codegg/sessions.db` and `~/.codegg/sessions.db`: 0 sessions.
- `codegg sessions` prints `No sessions found.`; `codegg session <live-uuid>` returns
  `Storage(NotFound(...))`.
- `cmd_export` writes `session-<id>.json` by default; `docs/cli.md` says the command exports to
  stdout.
- The daemon already serves `SessionList`, `SessionLoad` and `SessionMessagesLoad`, and
  `resolve_session_list_project` accepts a directory as well as a `ProjectId`.

Each milestone's §3 carries the evidence it acts on rather than repeating it here.

## 5. Milestones

| Milestone | Class | Goal |
|---|---|---|
| L001 | capability | `sessions`, `session` and `export` answer from the daemon catalog; `--local` keeps the workspace store an explicit choice; docs, guard and a live receipt |
| L002 | capability | `import` has one contract: a bounded daemon-side import, or an explicitly `--local`-only command |

## 6. Verification strategy

A baseline-fails test first: a daemon catalog holding one session must render that session, and
the test must fail against the pre-change binary. Request-shape coverage lives in
`crates/codegg-cli/tests/cli_protocols/`. Refusal and exit-code tests cover an unreachable
daemon. The live receipt runs against an isolated `CODEGG_DAEMON_HOME`/`CODEGG_DATA_HOME` so the
owner's 529-session catalog is never touched. `scripts/verify.sh full` is the repository gate.

## 7. Completion definition

L001 and L002 each have an accepted closure record, and the drift guard is wired into
`run_guards()` with its `--self-test` in `verify.sh full`.

## 8. Milestone status

| Milestone | Status | Implementation plan | Blockers |
|---|---|---|---|
| L001 | ready for handoff | `plans/implementation/cli-session-surface-corrective/001-daemon-backed-session-reads.md` | none |
| L002 | blocked | `plans/implementation/cli-session-surface-corrective/002-import-with-a-daemon-contract.md` | D1: import gains `SessionImport`, or becomes `--local`-only |
