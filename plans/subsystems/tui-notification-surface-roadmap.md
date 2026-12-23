# TUI Notification Surface Roadmap

Status: **implemented and closed** — owner-directed 2026-11-29; all six milestones delivered, with one
owner decision open (whether `info` survives as a constructor; see
`plans/closure/tui-notification-surface/006-status.md` §2 and §10)

Long-term references:

- `plans/000-long-term-specification.md`
- `plans/001-terminology-and-domain-model.md`
- `plans/002-long-term-roadmap.md`
- `plans/003-planning-process.md`

Related ADRs:

- None required at registration. This workstream changes presentation and call-site
  discipline only: no identity, ownership, protocol, storage, scheduler or authorization
  boundary moves. See §10 for the one decision that would need an ADR.

Research record: `research/tui-toast-surface-audit-2026-11-29.md` — the audit, the six classes,
the measured counts, and the three examples the owner named that do not exist in the tree.

Supersedes nothing. **Supersedes one acceptance criterion**: the `/expand-all` toast required by
`plans/implementation/tui-main-buffer-text-rendering/004-row-precise-disclosure-and-expand-all.md`
is removed here on the owner's instruction of 2026-11-29 (see M002).

## 1. Purpose and ownership boundary

The TUI has 501 toast-emitting call sites. They grew one at a time because `toasts.info(&str)` is
one line and always in scope, and they now report things the operator did a moment ago, repeat
what the destination surface already renders, and carry whole reports and usage instructions
into a three-second box.

This roadmap owns **what may become a toast**, **where a notification's information lives
instead**, and **the command that shows the retained history**. It does not own the toast widget's
geometry, the duration table, or the render path.

Ownership:

- **`crates/codegg-tui` owns the notification surface.** Every emitting site in the tree is in
  this crate. No daemon, protocol, storage or scheduler change is required by any milestone.
- **The destination surface owns the message.** A panel refusal, a command result, a mode switch
  and a completed action are each rendered by the surface they changed; the toast is the
  announcement, never the record.
- **`ToastManager` owns the retained history** it already keeps (`MAX_TOAST_HISTORY = 50`,
  process-local). No milestone adds a second store.
- **`SidePanelId::Logs` owns the panel.** No milestone adds a 34th panel kind.

## 2. Work classification

### Invariants

I1 — **A toast announces something the operator did not just do.** The authority is the
operator's rule 4: *"we do not need to be alerted that we pushed a button"*.

I2 — **A toast is never the only place a message is seen within the session.** The emitting site
also writes a surface that outlives the toast: the transcript, a panel placeholder, an
`InfoDialog`, or the retained history. Rule 2, and the reason an error may not live only in a
five-second box.

I3 — **No toast repeats text the surface the action produced already renders.** Rule 3, and the
mechanical form of the `PlaceholderState::Cannot` duplication.

I4 — **A toast carries one line of prose.** Reports, lists, tables and usage instructions are not
toasts; they belong to `show_short_or_info`'s dialog half or to the surface that owns the verb.

I5 — **Every emitting site carries a recorded disposition**, and a new site without one fails
`scripts/check_toast_disposition.py`. This is the invariant the workstream is judged by, because
the other four decay under refactoring.

I6 — **One notification vocabulary.** The four levels stay. No fifth level, no second history
store, no second spinner, no second overlay.

The canonical long-term specification is **silent** on notification presentation, so I1–I6 are
**interim** invariants under `plans/003-planning-process.md`, exactly as I1–I6 of
`plans/subsystems/tui-modularity-and-render-invariants-roadmap.md` are. Promoting them into
`plans/000-` is an owner decision (§10 D1).

### Capabilities

- The operator can open the notification history directly (`/toast`), rather than discovering it
  as the tail of a log viewer.
- A command whose output is long, or whose refusal names a requirement, shows that text somewhere
  that persists for the session instead of erasing itself.

### Infrastructure

- A disposition manifest (`docs/toast-disposition.toml`) and its guard, mirroring
  `docs/writer-disposition.toml` + `scripts/check_writer_disposition.py`.
- A view parameter on `open_logs_window` so one body can open at its notification section.

Infrastructure is not capability: M001 landing alone changes nothing an operator sees.

### Polish

- Level filtering and repeat-collapsing in the notification view, and absolute timestamps. Deferred
  until the retention set is worth reading (§7 M005, deferred work).

## 3. Non-goals

- **Cross-restart durability of notifications.** Requires a store, which is a new durable
  authority and an ADR. The ring stays process-local.
- **A fifth toast level**, a severity ranking, or per-level configuration.
- **Changing the duration table** (3/4 s bases, 900 ms per line, 30 s ceiling) or the 60-column
  cap. I4 is enforced by moving content, not by giving it more seconds.
- **A new notification framework, overlay, or widget.** The existing `ToastManager` render stays.
- **The desktop frontend's notifications.** `apps/desktop` is a separate workspace with its own
  qualification lane; it is out of scope here even where it mirrors TUI copy.
- **Daemon-side notification policy.** The daemon does not decide what the TUI announces.
- **Deleting `/logs`.** The daemon log tail stays useful; M005 adds a view, it does not move one.
- **Rewriting the 335 unclassified sites by guess.** They are dispositioned, not classified by
  someone reading a diff at speed.

## 4. Current state

Measured at `a9a291e43` (see the research record for method and limits):

- 633 `.toasts.` references in 54 files; **501 emitting call sites in 50 files**.
- Heaviest files: `app/mod.rs` 58, `commands/lsp.rs` 51, `commands/work_orders.rs` 39,
  `commands/interactive_terminal.rs` 25, `commands/team.rs` 25, `commands/sessions.rs` 25,
  `runtime/command_dispatch.rs` 24, `commands/editor.rs` 23, `commands/shell.rs` 16,
  `commands/goals.rs` 15, `commands/panels.rs` 15, `commands/chat.rs` 14, then a tail of 38 files.
- 166 sites classified into six classes (45 / 11 / 60 / 18 / 12 / 20); **335 unclassified**.

**Correction, measured during M001: the figures above are a sample of a sample.** The 501 was a
single-line `grep` count, and it misses every call whose receiver and level call sit on separate
lines — which rustfmt produces whenever the receiver is long. M001's scanner blanks comments and
string literals, keeps offsets, and attributes each call to its enclosing fn: the surface is
**1,142 calls in 55 files, in 615 `(path, symbol, constructor)` entries**. 641 of those calls were
invisible to the single-line count. Per file the difference is not a rounding error — `app/mod.rs`
58 → 126, `commands/lsp.rs` 51 → 80, `commands/sessions.rs` 25 → 71, `commands/editor.rs` 23 → 68,
`commands/chat.rs` 14 → 64, `commands/work_orders.rs` 39 → 62, `commands/shell.rs` 16 → 56,
`commands/interactive_terminal.rs` 25 → 55. The class counts in this section are therefore a
sample of a *sample*: they were never the whole surface, and the milestones below were executed
against the measured surface with `docs/toast-disposition.toml` as the authority. The method and
the discrepancy are recorded in `research/tui-toast-surface-audit-2026-11-29.md` §9.

Existing contracts this workstream reuses rather than replaces:

- `App::show_short_or_info` (`app/modal.rs:91`) — ≤3 lines → toast, more → `InfoDialog`.
- `PlaceholderState::{Cannot, Empty, Failed}` (`panels/hosted.rs`) — the panel's own refusal and
  empty states, rendered in the column and outliving any toast.
- `App::open_logs_window` (`app/modal.rs:113`) and `SidePanelId::Logs` — the notification
  history's existing home.
- `ToastManager::history()` / `MAX_TOAST_HISTORY` (`components/toast.rs:126`, `:195`).

## 5. Target architecture

- **One surface, three kinds of site.** An *alert* (class D) emits a toast and also records
  somewhere durable for the session. A *result* (classes E, F) is not a toast: it renders where
  the verb's output belongs, which for the TUI is `show_short_or_info` / the owning panel. An
  *echo* (classes A, B) emits nothing, because the operator is looking at the effect.
- **One manifest, one guard.** `docs/toast-disposition.toml` enumerates every emitting site with
  its disposition; `scripts/check_toast_disposition.py` fails on an unrecorded site **and** on a
  stale record, so deletions must edit the manifest.
- **One panel, two views.** `SidePanelId::Logs` stays the single panel. `/toast` opens the same
  body at its notification section. No second panel kind, no second store.

## 6. Dependency graph

```text
M001 disposition manifest + guard   (invariant)
    |
    +--> M002 remove action + visible-state toasts   (hard, policy)
    +--> M003 route non-alert output                 (hard, policy)
    +--> M004 collapse repeated conditions           (hard, policy)
                |
                +--> M006 constrain the constructors (hard: needs M002-M004 to be clean)

M005 notification-history command + view             (independent)
```

- **M002 → M001 is hard by policy, not by code.** The manifest is the record of *what* was
  removed and why; deleting first would freeze a manifest that has already lost the audit trail.
- **M003 → M001, M004 → M001** are the same policy edge.
- **M006 → M002, M003, M004 is hard by code**: the constructor set cannot be narrowed while a
  site still legitimately uses the constructor being removed.
- **M005 is independent of all of them.** It adds a command and a view parameter; it changes no
  emitting site, so it neither blocks nor is blocked.

## 7. Milestones

### Milestone 1 — The disposition manifest and its guard

Class: invariant

Objective: freeze the surface and make every emitting site's disposition explicit, so the later
milestones are auditable and the property survives refactoring.

Dependencies: none.

Deliverable boundary: `docs/toast-disposition.toml`, `scripts/check_toast_disposition.py` with
`--self-test`, the guard wired into `scripts/verify.sh quick` and CI. **No call site changes.**

User or operator value: none directly — this is the milestone that makes the other five
reviewable.

Exit conditions: the guard reports the same count the manifest records; its self-test injects an
unrecorded site, a stale record, a multi-line call, and a `.toasts.` occurrence inside a string
literal, and rejects each for the stated reason.

Deferred work: dispositioning the 335 unclassified sites into a *final* class. M001 records them
with a provisional disposition and the reason; reclassification belongs to the milestone that
touches them.

### Milestone 2 — Remove action and visible-state toasts (classes A and B)

Class: capability (a behaviour change the operator sees: fewer toasts)

Objective: delete the 56 toasts that report the operator's own action or repeat text the
destination surface renders.

Dependencies: M001 (hard, policy).

Deliverable boundary: deletions only, in the ~30 files that carry classes A and B. This milestone
also removes the `/expand-all` pair on the owner's instruction, which supersedes the acceptance
criterion of `tui-main-buffer-text-rendering` M004.

User or operator value: the two behaviours the owner named are gone; the toast column stops
narrating presses.

Exit conditions: every class-A and class-B site has disposition `removed` in the manifest; the
transcript, the panel column or the destination dialog carries the information each deletion gave
up; `verify.sh quick` green.

Deferred work: class C is M004's, deliberately not mixed in — helper extraction across 60 sites is
a different review surface from 56 deletions.

### Milestone 3 — Route non-alert output to persistent surfaces (classes E and F)

Class: capability

Objective: stop putting instructions and reports in a three-second box.

Dependencies: M001 (hard, policy).

Deliverable boundary: the ~32 class-E and class-F sites; the durable home for error-shaped
records; no new dialog type if an existing one fits.

User or operator value: a usage line can be read for as long as it takes, and a `/lsp-*` report
stops erasing itself mid-sentence.

Exit conditions: no class-E or class-F site remains a toast; each message is reachable after the
toast would have expired; the two-step confirmations (`Press C again…`) name their requirement
somewhere that persists.

Deferred work: a general "command result" surface is deliberately not built; `show_short_or_info`
is reused, and where it does not fit, the site stops being a toast and becomes panel text.

### Milestone 4 — Collapse repeated conditions (class C)

Class: polish

Objective: one message per condition instead of one per call site.

Dependencies: M001 (hard, policy).

Deliverable boundary: the ~60 class-C sites, chiefly the 23 `"LSP not available"` and 8
`"No task selected"` families.

User or operator value: a condition reported once reads as one fact; reported 23 times it reads as
a broken environment.

Exit conditions: no repeated literal remains at more than one site unless the manifest records why
two entry points need the same sentence; the collapsed helper keeps the message text stable where
a test asserts it.

Deferred work: none. This is the least valuable milestone (§10 R3) and is droppable without
affecting M002, M003 or M006.

### Milestone 5 — The notification-history command and view

Class: capability

Objective: make the retained notification history reachable as what it is.

Dependencies: none. Independent of M001–M004.

Deliverable boundary: `/toast` as a command that opens the existing `/logs` body at its
notification section; a view parameter on `open_logs_window`; **no new panel kind, no new store**.

User or operator value: the capability the owner asked for, on the surface that already exists.

Exit conditions: `/toast` opens the notification section; `/logs` and `SidePanelId::Logs` are
unchanged; `check_command_catalog_ownership.py` is green with the new command registered in both
catalogues.

Deferred work: level filtering, repeat-collapsing, absolute timestamps.

### Milestone 6 — Constrain the constructor set

Class: invariant

Objective: make an action echo impossible to express, so I1 holds by compilation rather than by
review.

Dependencies: M002, M003 and M004 (hard).

Deliverable boundary: `ToastManager`'s constructor set. `info` has no legitimate use under I1–I4
after M002–M004, so it is removed or made private to the alert path; `success` survives only for an
asynchronous completion the operator has navigated away from. No level is added.

User or operator value: the toast column stays quiet after the next feature lands, not just after
this one.

Exit conditions: a call site cannot construct an action echo; every remaining constructor has a
recorded justification in the manifest's schema section; the guard's schema recognises the new set.

Deferred work: if M006 finds a surviving legitimate `info` site, it **stops and reports** rather
than inventing a level (§14 of the plan).

## 8. Cross-cutting requirements

### Storage and migration

None. The history ring is process-local and stays so. No migration, no `STORAGE_LAYOUT_VERSION`
change.

### Protocol and compatibility

None. No `CoreRequest`, `CoreResponse`, `AppEvent` or projection field changes. The `/toast`
command is a frontend command; `check_command_catalog_ownership.py` requires it in the daemon
catalogue and the TUI surface together, with identical description text.

### Security and authorization

None. No message deleted here carries authority, and no toast is a permission prompt. A
notification is not an approval: removing a toast must never remove a consent gate, and the plans
name that as a stop condition.

### Concurrency, cancellation, and recovery

The `ToastManager` is frontend-local and single-threaded within `App`. Deletions must not remove a
toast that is the *completion signal* for an in-flight request the operator can no longer see
otherwise; where that is the case, the completion must have a second surface first (I2).

### Observability and audit

The manifest **is** the audit. Each disposition records the rule it satisfies or the surface that
now carries the message.

### Performance and resource use

A reduction only: fewer allocations, fewer history records, and a shorter `render` loop. The
history ring holds less noise, which improves `/logs` latency incidentally.

### Documentation and operations

`architecture/tui.md` (the notification model), `docs/tui.md` (the `/toast` command and what a
toast is for), and `.opencode/skills/tui/SKILL.md` if it lists the commands.

## 9. Verification strategy

- **Guard-level:** `check_toast_disposition.py` with `--self-test` proving four injected defects
  are rejected (§7 M001). The guard's count is the workstream's primary metric.
- **Falsification-first:** each milestone's removals are proven by a test that fails on the
  baseline for the stated reason — usually an assertion that a toast *is* emitted where it should
  not be, which must pass before and fail after.
- **Behavioural:** the two-step confirmation family needs a test that the requirement is visible
  after the toast would have expired, not merely that a dialog opened.
- **Rendered:** the `/toast` view is asserted through the panel/window body, not by a unit call to
  the line builder.
- **Routine gate:** `scripts/verify.sh quick` at every closing commit.

## 10. Risks and decision points

D1 — **Are I1–I6 promoted into `plans/000-`?** The canonical specification is silent. Until an
owner decision, they are interim. No ADR is required either way for this workstream; an ADR would
be required only if a milestone starts enforcing a rule the specification contradicts.

D2 — **Does a notification need to survive a TUI restart?** If yes, the roadmap's non-goal
changes and a durable store is a new authority requiring an ADR with an owner, a schema and a
`STORAGE_LAYOUT_VERSION` decision. Not now.

D3 — **Is `/expand-all`'s removal ratified?** It reverses an accepted criterion of
`tui-main-buffer-text-rendering` M004. The closure record is not edited; M002 records the
supersession. If the owner changes their mind, M002 loses one work package and nothing else.

D4 — **Is `info` removable entirely?** M006 answers this from the manifest, not from taste. If a
legitimate `info` survives the pruning, M006 stops and reports the site.

R1 — **The manifest rots.** Mitigated by failing on a *stale* record as well as an unrecorded
site, which is the half most guards omit.

R2 — **Deletions remove a completion signal.** Mitigated by I2's requirement, checked per site in
M002's work packages.

R3 — **M004 is the least valuable milestone** and is droppable: 23 copies of a sentence are ugly,
not wrong, and M002/M003/M006 stay coherent without it.

R4 — **`show_short_or_info` becomes the new dumping ground.** A result routed to a dialog is
better than a toast, but a dialog nobody asked for is still noise. M003 requires each site to name
the surface that owns the verb, and forbids routing a *refusal* to a dialog the operator did not
open.

## 11. Completion definition

- The manifest enumerates every emitting site with a recorded disposition, and the guard is green
  in `quick` and CI.
- Classes A, B, E and F have no remaining toast; class C has no repeated literal without a
  recorded reason; class D remains, each with a second surface.
- `/toast` opens the retained history.
- A new emitting site fails the guard until someone records its disposition.

The roadmap is **not** closed by reaching zero toasts. Class D is expected to survive, and its
size is the honest measure of the surface.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 disposition manifest and guard | **closed** | `plans/implementation/tui-notification-surface/001-disposition-manifest-and-guard.md` | `plans/closure/tui-notification-surface/001-status.md` | — |
| M002 remove action and visible-state toasts | **closed** | `plans/implementation/tui-notification-surface/002-remove-action-and-visible-state-toasts.md` | `plans/closure/tui-notification-surface/002-004-status.md` | — |
| M003 route non-alert output | **closed** | `plans/implementation/tui-notification-surface/003-route-non-alert-output-to-persistent-surfaces.md` | `plans/closure/tui-notification-surface/002-004-status.md` | — |
| M004 collapse repeated conditions | **closed** | `plans/implementation/tui-notification-surface/004-collapse-repeated-condition-toasts.md` | `plans/closure/tui-notification-surface/002-004-status.md` | — |
| M005 notification-history command and view | **closed** | `plans/implementation/tui-notification-surface/005-toast-command-and-notification-history-view.md` | `plans/closure/tui-notification-surface/005-status.md` | — |
| M006 constrain the constructor set | **closed**, one owner decision open | `plans/implementation/tui-notification-surface/006-constrain-the-toast-constructor-set.md` | `plans/closure/tui-notification-surface/006-status.md` | — |
