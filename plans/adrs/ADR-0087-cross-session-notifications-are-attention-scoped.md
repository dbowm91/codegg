# ADR-0087 — Cross-session notifications are attention-scoped and on by default

Status: **accepted** — 2026-12-10, on the repository owner's instruction in the session-independent-surface work order ("accept any ADRs and promote plans from proposed") and the owner's answer "On by default, attention events only" to the design question this ADR decides. The instruction is the owner's acceptance, recorded here with that attribution; it was not self-accepted by this document's author.

Date: 2026-12-10

Decision owners: repository owner (David Bowman), answered 2026-12-10: cross-session notifications
are "On by default, attention events only".

Related specification sections:

- `plans/000-long-term-specification.md` — frontend notification surface.
- `plans/001-terminology-and-domain-model.md` — session, project, notification.

Affected subsystem roadmaps:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` — the line that carries the work.
- `plans/subsystems/tui-notification-surface-roadmap.md` — closed; its M001–M006 established the
  disposition manifest, the constructor set and the notification-history view. This ADR extends the
  surface across sessions and does not reopen a closed milestone.

## 1. Context

Notifications are currently local to the session the frontend is attached to. `GlobalEventBus`
publishes `AppEvent`; socket delivery filters by connection and session; `CoreEvent` is
session-scoped; and the TUI deliberately suppresses the background-job completion toast for a foreign
session. `ProjectionEvent` has question state but no generic notification variant.

The consequence is that a user running several sessions, or working in another project, learns that an
agent asked a question or stopped only by navigating to it. The owner wants those events to cross
sessions and projects, and has decided they are **on by default** and **attention events only**.

## 2. Decision drivers

- The value is attention: an agent waiting for an answer, or one that stopped or failed.
- The surface is already the thing the owner wants less of, so the crossing class must be narrow.
- A notification must carry enough identity to be actionable — which project, which session — without
  carrying transcript content.
- Delivery must not require the receiving frontend to open the other session.

## 3. Considered options

**A. A daemon-published attention notification event, fanned out to every attached frontend, gated by
one config key that defaults to on (chosen).** Benefits: one event shape, one gate, no per-session
subscription bookkeeping; the class is enforced where the event is produced and again where it is
rendered. Costs: every frontend must dedupe against its own session's existing path.

**B. The receiving frontend subscribes to other sessions' projections.** Costs: a subscription per
session, and the frontend becomes responsible for deciding what is attention-worthy.

**C. Route through the existing projection question state only.** Costs: covers questions, not
stopped or failed agents, which the owner named explicitly.

## 4. Decision

1. **One attention event.** The daemon publishes a notification event carrying: the publishing
   session id, the project id, the event class, and a short bounded label (no transcript text, no
   message content, no credentials).
2. **Attention classes only.** `agent_question`, `agent_stopped`, `agent_failed`, and
   `subagent_stopped`. Nothing else crosses. Informational, result and echo classes never do.
3. **On by default, opt-out by config.** A boolean configuration key under the notifications surface,
   default `true`, turns cross-session delivery off. With it off, the frontend behaves as today.
4. **Every attached frontend receives, and renders with identity.** A frontend attached to a
   different session renders the notification with its originating project and session label, and
   does not switch session. A frontend attached to the originating session uses its existing path and
   does not render the crossing copy twice.
5. **The receiving surface is the existing toast surface,** subject to the same disposition manifest
   and policy as every other toast. The crossing site is recorded in
   `docs/toast-disposition.toml` like any other.

## 5. Consequences

Positive: a user in one project learns that an agent elsewhere needs them; the event class is narrow
enough that the surface does not become a log; one gate controls the whole behaviour.

Negative: a user running many sessions can now be interrupted by all of them. That is the owner's
chosen default; the opt-out and the four-class limit are the mitigation.

Neutral: the notification history (`/toast`) becomes the audit trail for crossing notifications,
which means a cross-session toast that is missed is still recoverable.

## 6. Compatibility and migration

No storage migration. One additive configuration key with a default. Frontends that predate the event
ignore it; the daemon does not require a receiver.

## 7. Security and reliability implications

The event must be content-free: identity and class only, so a notification cannot leak another
session's transcript, project content, or credentials. The gate is read at render time, so turning it
off stops delivery immediately. A disconnected frontend must not cause the publisher to block or
retain unbounded buffers.

## 8. Verification

- A unit test that only the four classes produce a crossing event.
- A unit test that the gate off suppresses delivery and the gate on does not.
- A unit test that a frontend attached to the originating session does not double-render.
- A live `tui-test` receipt: two sessions, one asks a question, the other's frame shows the crossing
  toast with the origin identity. The real event path is used; no mock is left behind.

## 9. Supersession

Supersedes nothing. Extends the closed notification-surface line from one session to many.

## Source verification

Verified 2026-12-10 against `f930830ae`: `GlobalEventBus`/`AppEvent`, `CoreEvent`,
`ProjectionEvent`, `EventLog::publish`, `CoreDaemon::publish_idle_completion_hint` and the TUI's
foreign-session suppression were read in source; `docs/toast-disposition.toml` and
`scripts/check_toast_disposition.py` were read for the disposition contract.
