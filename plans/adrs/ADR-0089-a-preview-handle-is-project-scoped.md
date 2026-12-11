# ADR-0089 — A preview handle is project-scoped, and its write still binds a session

Status: proposed
Date: 2026-12-11
Decision owners: repository owner (David Bowman). This ADR is proposed; it is not accepted until the owner chooses an option.
Related specification sections:
- `plans/001-terminology-and-domain-model.md` — project, workspace, session identity
- `plans/002-long-term-roadmap.md` — the IDE surface
Affected subsystem roadmaps:
- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` (S004)

## Context

ADR-0088 made an LSP **read** a project fact: `LspReadRequestDto` and `LspCompletionRequestDto` carry optional `project_id` and `workspace_id`, authorization resolves the direct project, and the daemon resolves one root (exact workspace, then the project's bound root, then a turn-scoped caller's session row). S001 WP-G–L landed that contract, including for the `/lsp` command family.

Three read operations mint a **preview candidate** — format preview, rename preview and code-action list. The candidate is material the daemon keeps so a later read or apply can name it by id. That store is still keyed on the session:

- `CoreDaemon::register_preview_candidate` passes `request.session_id` (`src/core/daemon_lsp.rs`);
- `LspPreviewStore` matches an entry on `(session_id, preview_id)` (`src/core/lsp_preview_store.rs`);
- `LspPreviewRead` rejects an empty session outright (`src/core/daemon_lsp.rs`);
- the frontend's `build_apply_request` binds the apply to the active session and workspace, and defers through `DeferredAction::ApplyChangeReview` when no session is active (`crates/codegg-tui/src/commands/session_seam.rs`).

So a read issued with no session — the case ADR-0088 exists to support — mints a candidate under `session_id = ""`. The candidate is returned inline and can be carried by the editor, but it cannot be **read back by id**, and a registry-style apply cannot find it. The read succeeds and its preview handle dangles.

This is not an authorization hole: nothing is disclosed that the read did not already return. It is an identity question — is a preview handle the project's, or the session's?

## Decision drivers

1. A read is a project fact (ADR-0088). A handle minted by a read inherits that.
2. A **write** is not widened by this ADR. ADR-0008 owns the apply as `via_session` + `file.modify`. Preview apply must keep requiring a session.
3. The frontend already binds a session on demand for an apply (`DeferredAction::ApplyChangeReview`), so deferring the write costs nothing.
4. A handle that cannot be resolved by the caller that just minted it is a defect, not a design choice.

## Considered options

### Option A — keep previews session-bound and never read one back

The frontend carries the candidate from the read result and never asks the daemon for it by id; applying still binds a session through the seam.

- Benefit: no protocol or store change; nothing to migrate.
- Cost: the review surface loses the digest-checked read-back path for any sessionless read, and a "review this preview" action on a candidate the daemon holds returns "no pending preview with that id".
- Failure mode: a user sees a preview and cannot reopen it; the id is valid but unnameable. That is the defect this milestone exists to remove, merely moved.

### Option B — project-scope the handle; keep the write `via_session` (recommended)

The candidate is keyed on `(project_id, workspace_id, preview_id)`, minted from the same locators the read resolved. `LspPreviewRead` takes the read's optional locators and resolves them with the same order as `lsp_read_root`; the session is recorded as provenance, not as the key. Apply is unchanged: `LspPreviewApply` stays `ViaSession` + `file.modify`, and the frontend's seam binds a session when the user applies.

- Benefit: a handle minted by a project read is resolvable by the same project; ADR-0088 and ADR-0008 stay coherent — the read is a project fact, the write is a session act.
- Cost: a store key change and two DTO fields; the store's eviction order must be re-stated in project terms.
- Failure mode: a caller supplies a project it does not own. Authorization resolves the direct project before the store is consulted, so this fails closed in the same place the read does.

### Option C — project-scope the handle **and** the write

Apply would no longer need a session.

- Benefit: one identity for the whole preview path.
- Cost: it widens a write past ADR-0008 for no user-visible gain — the seam already supplies a session at the moment of applying — and it would need the write's own authority review.
- Rejected: it is a larger decision than the defect requires.

## Decision

Adopt **Option B**, pending owner acceptance.

## Consequences

Positive: a preview handle is resolvable by whatever minted it; the read and the apply keep the scopes their own ADRs assigned them; no write is widened.

Negative: two DTOs gain optional fields, and `LspPreviewStore` must keep a session as provenance while keying on the project — a second identity in one entry, which the store's doc comment must state.

Neutral: the frontend's carried-candidate path is unchanged; the registry path gains a locator.

## Compatibility and migration

Both locators are additive and optional with `#[serde(default)]`. A caller that sends only `session_id` (the model-facing `lsp` tool, and every pre-change client) resolves through its session row exactly as before. An entry minted with a session is readable by the project that session belongs to. No stored data migrates: the store is in-memory and bounded, and a daemon restart already drops it.

## Security and reliability implications

The read discloses source content and stays gated at `FileRead`; the direct project is resolved by `resolve_authorization_project`, so a caller cannot name a project it has no grant for. The store is consulted **after** authorization, never as a lookup oracle: a miss and a denial share one non-enumerable answer, as `LspReadDenial::LocatorNotFound` does today. Apply keeps the digest re-verification over the patches the daemon receives, so a candidate altered in transit still fails rather than being applied.

## Verification

1. A read issued with `project_id`/`workspace_id` and no session mints a candidate that `LspPreviewRead` returns for the same locators.
2. The same candidate is not returned to a project the caller has no grant for.
3. `LspPreviewApply` without a session is still refused (proving ADR-0008 is unchanged), while the frontend seam defers it.
4. A caller that sends only `session_id` still resolves the candidate it minted.

## Supersession

None. This ADR cites ADR-0008 (preview apply) and ADR-0088 (a read is a project fact) and changes neither.

## Source verification

Verified 2026-12-11 against `4c8c5bcec`: `src/core/daemon_lsp.rs` (`register_preview_candidate`, `lsp_preview_read`, `lsp_read_root`), `src/core/lsp_preview_store.rs` (`register`, `get`), `src/core/daemon.rs` (`resolve_authorization_project`), `crates/codegg-core/src/authorization/policy.rs` (`lsp_preview_read`, `lsp_preview_apply`), and `crates/codegg-tui/src/commands/session_seam.rs` (`DeferredAction::ApplyChangeReview`) with `crates/codegg-tui/src/commands/change_review.rs` (`build_apply_request`). Re-verify these symbols before relying on a line number.
