---
name: lsp-ide
description: Change CodeGG language-server or IDE integrations while preserving bounded operations and explicit workspace authority
version: 1.0.0
tags: [lsp, ide, editor]
---

# LSP and IDE integration

CodeGG's LSP implementation lives in `crates/egglsp`; `src/lsp/` is a thin
shim. The server manager owns executable lifecycle, initialization, and
capability-gated requests. Keep the TUI and other frontends as consumers of
typed CodeGG operations rather than adding direct language-server processes
or transport-specific parsing to a renderer.

**A read is a project fact (ADR-0088).** The read and completion DTOs carry
`project_id` and `workspace_id`; the daemon resolves the exact workspace,
then the project's bound root, then a turn-scoped caller's session row. Do
not reintroduce a session requirement — the `/lsp` commands carry the same
locators — and never make a read start a server:
the warm-up is `DocumentOpen`'s publication.

Publish on the root the read will resolve. The client key is
`{root}:{server_id}`, so pass the workspace's canonical root to
`get_or_create_client_at_root` / `set_managed_document_at_root` /
`set_managed_document_interactive_at_root` / `schedule_managed_document_change(root, …)`
rather than letting the service derive a second root: a second guess warms one
key and the read resolves another, and the read finds the server cold with no
error to point at. The path-only forms stay for a caller that holds a file and
no workspace. `find_project_root` starts at the file's directory (a file is
never a root) and returns `None` for a path that does not exist, so a caller
refuses instead of launching a server somewhere unrelated. A configured
`command` is a name: resolve it on PATH before the spawn, and refuse an
unresolvable one with the command and the fix named.

Configured services build one immutable `LanguageCatalog` via
`src/lsp/mod.rs::configured_service_at_root`; use it for detection, roots, and
server bindings. The owned `LspLaunchSpec` carries file-type/language-ID rules
to the client for `didOpen` and restarts. See `architecture/lsp.md`.

For editor reads with extensions, the daemon still uses warm server extension
claims and preserves ambiguity when several warm servers claim one. For
extension-less recognized names such as `Dockerfile`, it uses the shared
language catalog.

Before changing behavior, read `architecture/lsp.md`,
`architecture/tui.md`, and `architecture/client.md`. Check the active LSP
capability and workspace-root contracts before adding an operation. Results
must remain bounded, and an unsupported server capability should produce the
existing typed unsupported result instead of an unqualified request.

For diagnostics, keep readiness separate from contents: `NotReady` is not an
empty clean set. Preserve the last complete view until a `Ready` pull arrives.
M013 gave the change publisher a **daemon-owned** driver
(`CoreDaemon::start_lsp_diagnostics_driver`), so push updates do arrive now. Do
not add implicit polling in a presentation-only change, and do not move the
cadence onto a frontend — a frontend-triggered poll would put the "may start a
server" decision on whichever client happens to be open.

The production TUI and desktop also subscribe to the daemon's project
diagnostics stream. Install the loss-aware event receiver before sending
`LspDiagnosticsSubscribe`; its snapshot has no readiness status and is only a
cursor/baseline. Follow it with the authorized `LspDiagnosticsGet` and render
that pull's `Ready` or `NotReady` status. `Ready(empty)` clears diagnostics;
`NotReady` keeps the last complete set. A sequence gap, receiver lag,
transport gap, or close marks the view stale and triggers a fresh subscription
and authoritative pull. Shared cursor/sequence logic belongs in
`codegg-client::LspDiagnosticsStream`; keep view wording frontend-specific.

Route native TUI and desktop diagnostics/read/completion gestures through
`codegg-client::LspRequestCoordinator`. Its key must retain attachment,
project/workspace/session, document/path/server, generation, operation, and
position/argument identity. Keep frontend rendering and status vocabulary
separate; discard a response when the ticket is superseded or the active
attachment/revision changed. Do not hold a renderer or route lock across an
await.

Reads resolve **which** warm server answers in four steps: an explicit
`server_id`, then an extension match (only when exactly one warm client claims
it), then the single warm client, then an `Ambiguous` result naming the
candidates. `Ambiguous` is not a readiness state — retrying cannot make it go
away. Warm-only is structural, not a pre-gate check: every daemon read path
goes through a `*_for_warm_client` entry point, and any new operation must have
one, or it will resolve a client of its own and can start a server.

The native TUI editor uses F2 diagnostics, F3 hover, F4 definition, F5
references, F6 document symbols and F7 workspace symbols — existing
`LspDiagnosticsGet`/`LspReadGet` operations, bound to the active editor
identity and generation. Helix leaves: `space k` hover, `space s` document
symbols, `space S` workspace symbols, `space d` active-file diagnostics,
`space D` the bounded workspace diagnostics view backed by the existing project
pull/stream, `space h`/`gr` references, `gd` definition, `gy` type definition,
`gi` implementation, `space r` rename preview
(the new name comes from the `:` line), `=` format preview, `space a` code
actions. A leaf that cannot run says so in the status row. A complete preview
opens the **change review** on its chord (`[a]pply` writes, `Esc` rejects); a
truncated, empty or oversized one stays a preview. Code actions are a
*choice*, so the panel is the picker. An action carrying a **command** is
never applied here, even with an edit: the specification applies the edit
*and then* the command.

**The write path is the daemon's, and it is ADR-0008's.** ADR-0008 is accepted
and owns it: `CoreRequest::LspPreviewApply` is authorized `via_session` +
`file.modify` and applies a digest-bound candidate through the change-review
surface or the model-facing preview-apply tool. The editor reaches it by
**carrying** the candidate — the daemon mints it into the read result, the
editor holds it, and the review's accept builds the request through
`build_apply_request`, the single place a `CoreRequest::LspPreviewApply` is
constructed (`scripts/check_tui_editor_apply_path.py` enforces that). Nothing
is registered: `apply_preview` recomputes the digest over the request's own
patches, so a candidate altered in transit fails the check. Do not describe
this as a missing ADR, and do not add a second apply path.
The **read-back** is the project's (ADR-0089): the session is provenance and
`preview_id` is guessable, so the scope authorization resolves is the
isolation. `CoreRequest::LspPreviewRead` is `direct_project` + `file.read`
(the sixth descriptor there); `/review <preview-id>` builds it. Never key the
handle on the session or read it back on id alone.
Semantic tokens are only a presentation overlay for the exact controller
revision that was queried; malformed UTF-16 ranges, overlap, unsupported types,
or revision changes fall back to plain text.

Diagnostics stay current for a **bound local workspace with no chat session**
as well as for a live session; a session-less update carries an empty
`session_id` and routes by `project_id` (`workspace_diagnostics_target` in
`src/core/daemon_lsp.rs`). Semantic-token refresh is ambient and waits while
a panel is open or a read is in flight (`request_editor_semantic_tokens`,
`read_opens_panel`, `apply_semantic_read` in `crates/codegg-tui/src/`).
Diagnostic newlines render as spaces (`single_line_diagnostic_message`),
hover markdown as plain rows (`hover_lines`), and narrow panels use a compact
title (`EditorWidget::lsp_panel_title`).

For location DTOs, preserve display `path` separately from optional
`workspace_relative_path`. Only the daemon derives this locator after
canonical containment under the session-authorized workspace. Treat it as
untrusted input and open targets only through `DocumentOpen`; a missing value
means display-only. Never infer a path from the basename or trust an LSP URI.

LSP servers are long-lived child processes in a daemon-owned service. The
service accepts one `LspProcessLauncher` at construction and routes initial
launches and restarts through it. FullHost turns retain the shared direct
launcher. On Linux, a constrained turn may receive only its own M004 service
scope, bound to the canonical workspace and daemon-resolved profile. The M004
launcher preserves supervised JSON-RPC pipes and retains the helper status
receipt through child exit. The turn owns launch, restart, and shutdown; it
cannot reuse a FullHost client. `lsp`, `lsp_read`, preview apply, and LSP
prompt-context collection stay unavailable if scope construction or launch
fails. Never accept profile selection from an LSP client payload.

Use the root package's `lsp-test-support` feature and its
`codegg-lsp-test-server` harness for deterministic integration scenarios.
The read-delivery family needs its fake server built first:
`cargo build -p codegg --features lsp-test-support --bin codegg-lsp-test-server`,
then `cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support`
(one member: `-- lsp_read_delivery_m013`).
The `egglsp` crate also builds a separate `egglsp-test-server` binary; they
are distinct targets. Real-server tests require separately installed servers
and are excluded from default workspace sweeps; follow the exact feature
guidance in `AGENTS.md`. Keep navigation and diagnostics read-only unless a
separately planned edit contract authorizes mutation.

## See Also

- `architecture/lsp.md` — authoritative LSP contract
- `architecture/ide.md` — the IDE-facing operations and their DTOs
- `architecture/tui.md` — the editor keymap and the change-review surface
- `architecture/client.md` — the frontend/client boundary the TUI consumes
- `architecture/agent.md` — tool dispatch for the model-facing preview-apply
  tool
- `architecture/security.md` — the daemon-owned sandbox and containment rules
  that bound an LSP server launch
- `.opencode/skills/tui/SKILL.md` — TUI command registration and async dispatch
- `.opencode/skills/tool-execution/SKILL.md` — the process-ownership rules that
  govern the LSP child processes
- `.opencode/skills/security-hardening/SKILL.md` — platform containment
  guarantees (Linux/macOS qualified, Windows backend absent)

## Source verification

Verified 2026-12-22 against `LanguageCatalog` and `resolve_launch_spec` in `crates/egglsp/src`, `configured_service_at_root` in `src/lsp/mod.rs`, `type_definition_for_warm_client` in `crates/egglsp/src/operations/navigation.rs`, `DiagnosticsTarget`, `workspace_diagnostics_target`, `diagnostics_targets` and `publish_changed_diagnostics` in `src/core/daemon_lsp.rs`, `projection_events_from_core` in `crates/codegg-core/src/projection_replay/publication.rs`, `service_editor_semantic_refresh`, `request_editor_semantic_tokens` and `read_opens_panel` in `crates/codegg-tui/src/commands/editor.rs`, `apply_semantic_read`, `single_line_diagnostic_message` and `hover_lines` in `crates/codegg-tui/src/editor_lsp.rs`, and `EditorWidget::lsp_panel_title` in `crates/codegg-tui/src/components/editor.rs`.
