# ADR-0088 — LSP reads are project-scoped, not session-scoped

Status: **accepted** — 2026-12-11, on the repository owner's instruction in the session-independent-surface work order, answering the design question "How should LSP work before any session?" with "Project-scoped LSP". The answer is the owner's acceptance, recorded here with that attribution; it was not self-accepted by this document's author.

Date: 2026-12-11

Decision owner: repository owner (David Bowman), answered 2026-12-11.

Related specification sections:

- `plans/001-terminology-and-domain-model.md` — project, workspace, session.
- `plans/003-planning-process.md` — the authority a contract change needs.

Affected subsystem roadmaps:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` — the line that carries the work.
- `plans/implementation/sessionless-ide-surface-corrective/001-no-action-waits-for-a-session.md` — §18.

## 1. Context

`CoreRequest::LspReadGet` and `CoreRequest::LspCompletionGet` are `ViaSession` + `file.read`: their
DTOs name only a `session_id`, and the daemon derives the workspace root from the session row in
`lsp_workspace_binding`. A project-scoped read therefore cannot be expressed at all, and the editor
refuses before a session with `LSP is unavailable: select a session-bound workspace document first`.

Everything else about the read is already a project fact:

- `LspService` is daemon-wide and keyed by `"{project_root}:{server_id}"`, and FullHost turns share it.
- `CoreRequest::DocumentOpen` is project-scoped and publishes its `didOpen` through the daemon-owned
  managed publication under the interactive policy, which starts a client for that root. A server
  already warms with no session.
- `CoreRequest::LspDiagnosticsGet` is authorized by a direct `project_id`; only reads are not.

Goal 1 of the work order forbids any action that awaits a session, and it requires the action to
function rather than merely lose its refusal sentence. The session is the only missing locator.

## 2. Decision drivers

- LSP is a property of the project's code, not of a conversation. Hovering a symbol does not depend
  on a chat that happens to exist.
- A session already carries a workspace identity; a project can own several workspaces, so the
  locator must name the workspace when the caller knows it.
- Authorization stays one decision with one locator: a read is admitted by the project it reads.
- Warm-only reads are structural and must not become a frontend-polled start.

## 3. Considered options

(a) **Bind a session on demand for LSP.** Rejected: it creates a conversation from a hover, and the
session is then a proxy for the project with none of the project's identity.

(b) **Keep `ViaSession` and reword the refusal.** Rejected: the action still cannot run, which is the
exact defect Goal 1 names.

(c) **Project-scoped locator, exact workspace when carried.** Accepted.

## 4. Decision

1. `LspReadRequestDto` and `LspCompletionRequestDto` gain `project_id` and `workspace_id` direct
   locators. `session_id` stays for turn-scoped callers and an empty value names no session
   (`#[serde(default)]`, wire-compatible in both directions).
2. The daemon resolves the root in this order: an exact `workspace_id` through `workspace_root_for`;
   else the project's bound workspace root; else the session row, unchanged.
3. `resolve_authorization_project` reads the direct locator, so a read is `direct_project`; and
   `session_id_for_request` returns `None` for an empty id rather than `Some("")`.
4. Reads stay warm-only. The warm-up stays the daemon's document publication on open, and the
   model-facing `lsp` tool keeps its session locator and keeps starting servers through
   `get_or_create_client_for_file`.
5. `EditorLspScope` no longer requires a session. It still requires an attached document, project and
   workspace, because those are what a read is about.
6. No user-facing copy names a session as a precondition for an LSP read or for completion.

## 5. Consequences

A multi-workspace project resolves the exact workspace the editor holds, which a project-only
locator could not: the catalogue's first root is the documented fallback and stays a named risk for
callers that carry no workspace. Constrained Linux turns are unchanged — they keep their session and
their M004 scope, and a project locator never routes a constrained turn around it. Preview apply
stays ADR-0008's `via_session` + `file.modify` write; this ADR does not widen it.

## 6. Compatibility and migration

Both locators are additive and optional, and an empty `session_id` is the only new shape the daemon
accepts. An older daemon ignores the two fields and refuses a sessionless read with its own typed
denial, so version skew fails closed rather than reading an unrelated project. No stored row, config
key or protocol version changes.

## 7. Security and reliability implications

The direct locator is untrusted input: it is parsed as an identifier, resolved through durable
catalogues, and never treated as a path. The read still runs against the canonical workspace root
that the project or workspace row owns, so it cannot read outside it. A team principal without the
project's `file.read` is denied for a missing grant, and a request that names nothing is denied for a
missing scope rather than admitted.

## 8. Verification

`scripts/check_no_session_named_refusals.py` gains the `session-bound` fragment with its
`--self-test`; `scripts/check_lsp_service_identity.py --self-test` still passes, because no service
is constructed by this change. Daemon tests cover the locator order, the empty-session fallback and a
team-principal denial. A `tui-test` receipt in a never-seen directory shows hover and completion
reaching the daemon with no session, and the two old warnings absent from every frame.

## 9. Supersession

None. This ADR does not supersede ADR-0008 (preview apply), ADR-0012 (diagnostics resynchronisation)
or ADR-0065 (managed document publication); it cites them.

## Source verification

Verified 2026-12-11 against `e58f60f87`: `src/core/daemon.rs` (the `ViaSession` comment and
`resolve_authorization_project`), `src/core/daemon_lsp.rs` (`lsp_read_get`, `lsp_workspace_binding`,
`lsp_control`), `crates/codegg-protocol/src/lsp.rs` (`LspReadRequestDto`),
`crates/codegg-client/src/lsp.rs` (`LspRequestScope`), `crates/codegg-tui/src/editor_lsp.rs`
(`EditorLspScope`), `crates/codegg-tui/src/commands/editor.rs` (`current_lsp_scope`), and
`src/core/daemon_documents.rs` (`schedule_managed_publication`). Re-verify these symbols before
relying on a line number.
