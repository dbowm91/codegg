# ADR-0085 — An action that needs a session binds one on demand

Status: **accepted** — 2026-12-10, on the repository owner's instruction in the session-independent-surface work order ("accept any ADRs and promote plans from proposed") and the owner's answer "Create a session on demand" to the design question this ADR decides. The instruction is the owner's acceptance, recorded here with that attribution; it was not self-accepted by this document's author.

Date: 2026-12-10

Decision owners: repository owner (David Bowman), answered 2026-12-10 in the design questions for
the session-independent-surface work order: "Create a session on demand", and the model/reasoning
choice made before any session persists "on the project".

Related specification sections:

- `plans/000-long-term-specification.md` — the frontend surface exists independently of an agent run.
- `plans/001-terminology-and-domain-model.md` — session, turn, project.
- `plans/002-long-term-roadmap.md` — frontend surfaces.

Affected subsystem roadmaps:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` — the line that carries the work.
- `plans/subsystems/sessionless-workspace-authority-corrective-addendum.md` — closed; its C001–C006
  established that panels resolve from the project rather than the session. This ADR extends that
  authority to actions, and does not reopen a closed milestone.

## 1. Context

The frontend has two different kinds of "needs a session":

1. **A read that was routed through a session by accident.** The model picker's reasoning-capability
   catalog is the clearest case. `App::ensure_model_capabilities`
   (`crates/codegg-tui/src/app/modal.rs`) takes the session branch and calls `App::refresh_models`,
   which sends a unit `CoreRequest::ModelsRefresh` — a request that carries no session identity and
   whose daemon handler builds the provider registry from configuration. Without a session the same
   function sets `CapabilityCatalogState::NoSession` and returns, so the picker paints
   "reasoning capabilities unavailable: no active session" on every row while the data it needs is
   freely available.

2. **A write whose subject really is a session.** Submitting a prompt, `/stop`, `/queue`, `/share`,
   `/memory consolidate`, the Goal panel and the Control panel all address a session's own state.
   The daemon says so in its own command table (`NeedsSession` for several of these), and the
   request payloads carry `session_id`.

Today both kinds produce a refusal that names a session. A user who launches codegg in a fresh
directory therefore cannot pick a model, and a user who types a prompt is told the prompt "was not
submitted". The owner's directive is that no action may be refused for want of a session, and it
allows either a sessionless path or a temporary session.

## 2. Decision drivers

- A refusal must name missing data or a missing permission, never a missing session.
- The existing sessionless path must be used where it exists, rather than rebuilt.
- Session records are durable and appear in the session list; an action must not create list noise.
- The daemon's own session-scoped refusals are correct and must not be weakened into accepting an
  absent identity.
- A model chosen before any session exists must survive a restart and apply to the next session.

## 3. Considered options

**A. Route reads sessionlessly; bind a session on demand for writes (chosen).** Reads use the
project or the unit request. Writes call one binding seam that creates or reuses a session for the
active project. Benefits: no refusal names a session; the durable session is real when it exists;
the daemon contract is unchanged. Costs: a session can now be created by an action the user may not
think of as "starting" anything, so its listing rule must be explicit.

**B. Auto-create a session at startup.** Benefits: smallest change; every existing session-scoped
path works untouched. Costs: every launch writes a durable session row, so the session list fills
with empty sessions; the model picker's capability path would still be a session read, so the
architectural defect would be hidden rather than fixed; and a project with denied agent trust would
either get a session it may not have or need a special case at startup.

**C. Keep refusing, reworded.** Rejected by the owner's criteria, which state that removing the text
is not enough and the action must function.

**D. An ephemeral hidden session.** Benefits: no list noise. Costs: a second class of session with
different durability, invisible to `/sessions`, unreachable after a restart, and a second identity to
reason about in every log and projection — for no user-visible gain over A.

## 4. Decision

1. **One seam.** `App` gains a single operation — "ensure a session for this project" — that the
   action layer calls in place of a session check. It is idempotent, returns a bound session id or a
   typed refusal that never names a session (for example a denied agent trust, ADR-0086), and is the
   only place the frontend creates a session for an action.
2. **Reads are sessionless where the request already is.** The reasoning-capability path calls the
   existing `ModelsRefresh` route with no session. No new daemon request is introduced.
3. **Writes bind and proceed.** Prompt submission, `/stop`, `/queue`, `/share`, `/memory
   consolidate`, the Goal panel and the Control panel bind through the seam and then execute their
   existing request unchanged.
4. **Listing rule.** A session created by the seam is listed only once it holds content (a turn, a
   queue entry, a goal, a share). A bound-but-empty session is reachable for the current window and
   is not promoted into the list.
5. **A pre-session model choice persists on the project.** The chosen model and reasoning level are
   written as the project's default and every new session for that project starts with them. When a
   session is already bound, the choice remains a session selection as today.
6. **The daemon keeps its refusals.** `NeedsSession` stays for the forms that need it; the frontend
   no longer reaches them without an identity.

## 5. Consequences

Positive: the headline defects cannot recur, because the only code path that can answer "no
session" is the seam, and it is typed to refuse for other reasons. The model picker becomes a pure
catalog read. The session list stays meaningful.

Negative: an action can create durable state the user did not explicitly ask to create. That is the
owner's chosen trade-off, and the listing rule keeps it invisible until it holds something.

Neutral: the seam adds one synchronization point; rapid double submission must bind once.

## 6. Compatibility and migration

No storage migration. No protocol change. Existing sessions and their list order are untouched. A
project default model is a new optional field; absent, the current behaviour applies.

## 7. Security and reliability implications

The seam is the enforcement point for project agent trust (ADR-0086): a denied project cannot obtain
a session through any path, including a schedule or a subagent. Session creation stays
daemon-owned; the frontend never mints an id. The listing rule must not be implemented by deleting
or hiding rows — a session that holds content is always listed.

## 8. Verification

- A unit test that the model picker requests capabilities and never enters a session state.
- A unit test that prompt submission with no session creates one and submits exactly once.
- A unit test that a denied project's submission is refused with a trust reason, not a session one.
- A render test that no production string contains "no active session".
- A live `tui-test` receipt: fresh isolated home, fresh directory, pick a model and a reasoning
  level, type a prompt, observe a turn start.

## 9. Supersession

Supersedes nothing. Extends the authority established by
`plans/subsystems/sessionless-workspace-authority-corrective-addendum.md` from panels to actions.

## Source verification

Verified 2026-12-10 against `f930830ae`: `App::ensure_model_capabilities`, `App::refresh_models`,
`CapabilityCatalogState`, and the daemon `ModelsRefresh` mapping were read in source; the per-form
`NeedsSession` table was read in `src/core/daemon_commands.rs`.
