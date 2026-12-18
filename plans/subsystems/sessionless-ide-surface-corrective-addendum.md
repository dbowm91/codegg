# Session-Independent IDE Surface Roadmap

Status: closed 2026-12-18 — S001–S008 complete (S003 superseded by S008, closed 2026-12-18); closure records under `plans/closure/sessionless-ide-surface-corrective/` (S008: `008-status.md`)

Long-term references:

- `plans/000-long-term-specification.md` — the IDE surface exists independently of any agent run.
- `plans/001-terminology-and-domain-model.md` — project, session, turn; "workspace" is retired
  user-facing vocabulary.
- `plans/002-long-term-roadmap.md` — frontend surfaces.

Related ADRs:

- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` — accepted 2026-12-10.
- `plans/adrs/ADR-0086-project-agent-trust-is-a-directory-grant.md` — accepted 2026-12-10.
- `plans/adrs/ADR-0087-cross-session-notifications-are-attention-scoped.md` — accepted 2026-12-10.
- `plans/adrs/ADR-0088-lsp-reads-are-project-scoped.md` — accepted 2026-12-11.
- `plans/adrs/ADR-0089-a-preview-handle-is-project-scoped.md` — accepted 2026-12-11.
- `plans/adrs/ADR-0093-historical-test-reruns-use-source-session-authority.md` — accepted 2026-12-14 on the owner's instruction "Accept ADR-0093; proceed", including the 2026-12-14 temporary Action-session residue disposition ("Retain and report it").

Originating directive: the repository owner's work order at
`/Users/davidbowman/projects/screenshots/noactivesession/work_order.md` (2026-12-10). It states the
three goals this line exists to satisfy: no action may wait for a session, a project must always
exist for the launch directory with agent trust as the only thing that prompt can withhold, and
toasts must be user-facing notifications with a codified policy and cross-session delivery.

## 1. Purpose and ownership boundary

This line owns the frontend's **authority to act before an agent session exists**, the **durable
identity and trust of a project**, and the **toast surface's policy and delivery scope**.

It does not own: the agent loop, session storage layout, the provider catalog, the permission
system's approval semantics, or the scheduler. It consumes those contracts and changes only what
the frontend requires of them.

## 2. Work classification

### Invariants

- I1 — No user-facing action is refused because no session is bound. A refusal names missing *data*
  or a missing *permission*, never a missing session.
- I2 — The string "no active session" (and its variants) exists in no production source and reaches
  no rendered surface.
- I3 — Every launch directory resolves to a project before the first frame is painted.
- I4 — A project whose agent trust is unanswered or denied creates no agent session and starts no
  agent run; every other surface works normally.
- I5 — A toast is a user-facing notification, never a log line, never an echo of an action the user
  just performed, never a usage or key-mapping hint.

### Capabilities

- C1 — A user can choose a model and a reasoning level on a fresh install in a fresh directory,
  before any session exists, and the choice is honoured by the first session.
- C2 — A user can type a prompt on a fresh install and it runs.
- C3 — A user is asked once per launch directory whether agents may run there, and can change the
  answer later by relaunching.
- C4 — A user sees attention-worthy events from other sessions and projects.

### Infrastructure

- N1 — The on-demand session binding seam.
- N2 — The per-directory agent-trust grant and its inheritance rule.
- N3 — The cross-session notification delivery path and its config gate.

### Polish

- P1 — Project vocabulary in rendered copy.
- P2 — Corrected documentation of what launch bootstrap does.

## 3. Non-goals

- Renaming durable or wire identifiers that contain `workspace` (config keys, protocol DTO fields,
  database columns, environment variables, tool parameter names). The terminology goal is about what
  a user reads; renaming the wire would be a migration with no user-visible gain.
- Making the queue, stop, share, goal or control *effects* independent of session identity. Those
  effects genuinely address a session; the change is that the session is bound on demand rather than
  demanded in advance (ADR-0085).
- A remote-system project trust model. Launch trust is local-directory scoped here; remote systems
  are named as the reason the grant is keyed by directory, not implemented.
- General notification routing to audio, desktop, or push surfaces.
- Reopening any closed milestone of the three source lines named in §4.

## 4. Current state (repository evidence)

**Goal 1 — session gates.** The model dialog's capability catalog is suppressed outright when no
session is bound: `App::ensure_model_capabilities`
(`crates/codegg-tui/src/app/modal.rs`) sets `CapabilityCatalogState::NoSession`, queues a connection
list, and returns before `App::refresh_models`; the picker then paints
"reasoning capabilities unavailable: no active session" on every row
(`crates/codegg-tui/src/components/dialogs/model.rs`). The daemon request behind the suppressed path
is `CoreRequest::ModelsRefresh`, a unit request whose handler builds the provider registry from
configuration — it carries no session identity. Additional session-named refusals exist for prompt
submission (`crates/codegg-tui/src/app/mod.rs`), connection selection, `/stop`, `/queue`,
`/control`, the Goal panel, task listing and scheduling, subagent spawning, memory consolidation,
session share and export, shell-output promotion, and change-review apply.

**Goal 2 — project identity and the terminal.** `App::bootstrap_launch_project_context`
(`crates/codegg-cli/src/main.rs`, `crates/codegg-tui/src/app/mod.rs`) canonicalises the launch
directory and sends `WorkspaceRegister` then `ProjectRegister`; the core handlers create on a miss
(`WorkspaceRegistry::get_or_register`, `ProjectCatalog::register_local_project`). A project row
therefore already exists for a never-seen directory — but the comment in `main.rs` and the doc
comment on `bootstrap_launch_project_context` both claim registration is "by catalog lookup only —
it never registers on a miss", which contradicts the handlers they call. There is **no** per-project
agent-trust field, no trust dialog, and no "agents denied" state anywhere in the project model.

The Terminal panel renders " no terminal attached to this workspace"
(`crates/codegg-tui/src/panels/terminal.rs`) whenever it holds no handle. The one loader,
`load_visible_panel` (`crates/codegg-tui/src/commands/panels.rs`), is reached only from panel
focus, dock, move and cycle paths. Startup constructs the panel host from saved layout
(`SidePanelHost::with_layout`), bootstraps identity, enqueues manifest restore, and enters the event
loop, whose first iteration renders before the command drain. No startup step calls
`load_visible_panel`, so a restored, visible Terminal panel paints its empty state on frame one and
stays empty until the user focuses a panel.

**Goal 3 — toasts.** `docs/toast-disposition.toml` records 626 entries: 312 tombstones and 314 live
groups covering 521 calls, disposed as 289 `alert`, 11 `result`, 13 `repeated` and 1 `echo`.
`scripts/check_toast_disposition.py` fails on an unrecorded site and on a stale entry; it records what
a site is and deliberately does not decide what a toast should be. `architecture/tui.md` § *The
notification surface* carries four rules (announces something the operator may have missed; never
the only place a message is seen; never repeats text the destination surface renders; never generated
by a direct action). Those four do not yet cover the owner's additions: no log lines, no
action echoes, no usage hints, no key-mapping reminders, no guidance to use the software.

Two startup toasts violate the policy and both were reproduced at `f930830ae` in an isolated home:
`App::refresh_models` warns "Core client or command channel not available for refresh" on every
launch because it runs before the core client and command channel exist, and
`record_launch_override` (`crates/codegg-tui/src/commands/manifest_restore.rs`) warns "restored tabs
did not include the directory you launched in (...); kept the launch workspace instead" whenever the
restored manifest's roots differ from the launch directory. `apply_policy_snapshot`
(`crates/codegg-tui/src/commands/policy.rs`) emits a formatted "Restored runtime policy: ..." summary
that is a log record on a notification surface.

There is no cross-session notification path. `GlobalEventBus` publishes `AppEvent`
(`crates/codegg-core/src/bus/events.rs`); socket delivery filters by connection and session;
`CoreEvent` (`crates/codegg-protocol/src/core.rs`) carries session-scoped events and the TUI
deliberately suppresses the background-job completion toast for a foreign session.
`ProjectionEvent` (`crates/codegg-protocol/src/projection/event.rs`) has question state but no
generic notification variant.

## 5. Target architecture

- **One binding seam.** `App` gains a single "ensure a session for this project" operation that the
  action layer calls instead of checking for a session. It returns the bound session or a typed
  reason the project cannot host one (agent trust denied), and it never returns "there is no
  session" to a user.
- **Capabilities are catalog data.** The model picker reads reasoning capabilities through the
  sessionless `ModelsRefresh` path; a missing catalog renders as loading, failed, or unpublished,
  never as a session condition.
- **A project always exists.** Launch bootstrap keeps registering the project (the behaviour) and
  the documentation is corrected to say so.
- **Agent trust is one durable grant per directory.** The grant is consulted before a session is
  created for an agent run, not before any other surface.
- **Startup loads visible panels.** Panel preparation runs before the first render.
- **Toasts are policy-bound.** The four existing rules are extended with the owner's five additions,
  the guard's disposition vocabulary gains the echo/hint classes it needs, and the audit's removals
  are recorded as tombstones.
- **Cross-session delivery is attention-scoped.** A daemon-published notification event, filtered by
  the config gate and by class, reaches every attached frontend.

## 6. Dependency graph

- S002 → S001 (hard): the trust decision must be consulted at the on-demand session seam, which S001
  creates.
- S003 → none (independent). It touches the toast surface and the event path only.
- S001 → `ModelsRefresh` contract (interface, stable): the unit request and its handler exist.
- S002 → project catalog registration (interface, stable): `register_local_project` inserts on a
  miss.
- S003 → event bus and socket fan-out (interface, stable): `GlobalEventBus`, `CoreEvent`,
  `EventLog::publish`.
- S004 → S001 packages G–L (interface, stable): the read, completion, server-status, control and
  workflow DTOs carry the locators, so a preview handle can inherit them.
- S004 WP-B → ADR-0089 (decision, **accepted 2026-12-11 as Option B**): the preview handle is
  project-scoped and the apply stays session-bound, so nothing in S004 is blocked.

## 7. Milestones

| Milestone | Class | Objective | Deliverable boundary | Exit conditions |
|---|---|---|---|---|
| S001 No action waits for a session | capability + invariant | Every refusal that names a session is replaced by an on-demand binding or a sessionless read | TUI action layer, model picker, panel fills, and the daemon requests they use | I1, I2, C1, C2 proved by test and a live tui-test receipt |
| S002 Project identity and agent trust | capability + invariant | A launch directory always resolves to a project, and agent trust is the only thing a prompt withholds | Project catalog grant, startup trust box, session-creation gate, project vocabulary | I3, I4, C3, P1, P2 proved by test and a live receipt |
| S003 Toast policy and cross-session delivery | capability + invariant | Toasts have a codified policy, a compliant corpus, and attention-scoped cross-session delivery | Policy text, disposition manifest and guard, startup toast removal, notification event, config gate | I5, C4 proved by test and a live receipt |
| S005 An action-created session stays unlisted | invariant | A session the on-demand seam created stays invisible in every session list until it holds a turn, a queue entry, a goal or a share | Protocol origin field, the `session.origin` migration, one store predicate over derived content, the seam's origin, launch selection | A seam-bound empty session is absent from every list and still attachable by id; an explicit empty session still lists; a content-bearing session always lists; a live receipt |

## 8. Cross-cutting requirements

- **Storage.** S002 adds a durable grant. It must be additive, default-denied for an unseen
  directory, and readable without a session.
- **Protocol.** S001's first packages changed which path the frontend calls; its LSP packages
  (G–L, ADR-0088) changed request shapes — the read, completion, server-status, control and workflow
  DTOs gained optional `project_id`/`workspace_id` with `#[serde(default)]`, so the change is
  additive for an old client. S003 adds one notification event variant and one config key. S004
  adds two optional locators to the preview read under ADR-0089 (accepted 2026-12-11), and changes no
  other shape.
- **Security.** A denied project must not be able to start an agent run through any path — direct
  prompt, subagent, schedule, or on-demand session. S003 must not leak another session's transcript
  or credentials through a notification.
- **Concurrency.** The on-demand binding must be idempotent under rapid double submission.
- **Observability.** Removed toasts are replaced by log records, not silence.
- **Docs.** `architecture/tui.md` owns the toast policy; `architecture/workspace.md` and
  `architecture/session.md` own the project and session contracts the milestones change.

## 9. Verification strategy

- Focused unit and render tests per milestone (`cargo test -p codegg-tui`, narrow filters).
- The existing render families `tui_render` and `interactive_process_attach_resume` for the
  surfaces they already pin.
- One live `tui-test` receipt per milestone in the owner's provenance directory, captured in an
  isolated `HOME` and `CODEGG_DAEMON_HOME` so the owner's catalog is never touched.
- No `scripts/verify.sh full` in this line's implementation turns, per the owner's instruction; the
  guards each milestone touches are run individually with their self-tests.

## 10. Risks and decision points

- **On-demand session pollution.** Creating a session for every pre-session action would fill the
  session list with empty rows. Mitigation: D1 — the session is created on the first action that
  needs it, and is listed only once it holds content.
- **Trust inheritance can over-trust.** Inheritance from an allowed directory to new worktrees is
  safe only when the shared repository is the same checkout family; the implementation must resolve
  the common git directory rather than compare path prefixes.
- **Cross-session toasts can become the noise being removed.** Mitigation: attention class only, and
  the config gate is on by default per the owner's decision, so the class filter carries the weight.
- **Removing a toast can remove the only signal.** Each removal is paired with a log record or a
  persistent surface (the notification history), never a deletion.

## 11. Completion definition

All three milestones closed with their closure records, I1–I5 proved by named tests, and three live
`tui-test` receipts showing: a model picker with reasoning rows and no session text; a Terminal panel
painted with a live prompt on first launch in a never-seen directory; and a cross-session
notification arriving in a frontend attached to a different session.

## 12. Milestone status table

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| S001 No action waits for a session | corrective pass complete — receipt `s001-sessionless-actions-20261211T1745`; F1 (ADR-0085 §4 rule 4, the listing rule) **closed by S005**; F2 (the Goal panel placeholder) **discharged by S006** (2026-12-15) | `plans/implementation/sessionless-ide-surface-corrective/001-no-action-waits-for-a-session.md` | `plans/closure/sessionless-ide-surface-corrective/001-status.md` (historical); `005-status.md`, `006-status.md` | — |
| S002 Project identity and agent trust | **closed 2026-12-15** — independent re-acceptance PASS; production landed and receipted (`trust-*`, `trust2-*`, `probe-*`) | `plans/implementation/sessionless-ide-surface-corrective/002-project-identity-and-agent-trust.md` | `plans/closure/sessionless-ide-surface-corrective/002-status.md` | — |
| S003 Toast policy and cross-session delivery | **superseded 2026-12-17 by S008 (closed 2026-12-18)** — WP-A policy/skill and WP-B startup surfaces landed; WP-C, WP-D and WP-E carried by and closed in S008 | `plans/implementation/sessionless-ide-surface-corrective/003-toast-policy-and-cross-session-delivery.md` | — | — |
| S004 LSP project-scope corrective | closed — all six packages landed; receipt `s004-sessionless-lsp-20261211T1626` | `plans/implementation/sessionless-ide-surface-corrective/004-lsp-project-scope-corrective.md` | `plans/closure/sessionless-ide-surface-corrective/004-status.md` | S001 packages G–L |
| S005 An action-created session stays unlisted | **closed 2026-12-11** — all six packages landed; receipt `s005-action-session-unlisted-20261211T1851` | `plans/implementation/sessionless-ide-surface-corrective/005-action-sessions-stay-unlisted.md` | `plans/closure/sessionless-ide-surface-corrective/005-status.md` | — |
| S006 Session refusals name data | **closed 2026-12-15** — implementation `3c5078a58`, receipt `s006-live-r1`, independent re-acceptance PASS; ADR-0093 accepted and owner Action-session residue disposition recorded 2026-12-14 ("Retain and report it"); scoped-tier base-failure exception recorded | `plans/implementation/sessionless-ide-surface-corrective/006-session-refusals-name-data.md` | `plans/closure/sessionless-ide-surface-corrective/006-status.md` | — |
| S007 A project tab is not a permission | **closed 2026-12-15** — final-HEAD `s007-live-r4` receipts, independent re-acceptance PASS; S006 closed 2026-12-15 | `plans/implementation/sessionless-ide-surface-corrective/007-a-project-tab-is-not-a-permission.md`; `plans/implementation/sessionless-ide-surface-corrective/007-acceptance-follow-up.md` | `plans/closure/sessionless-ide-surface-corrective/007-status.md` | — |
| S008 Audit corrective: toast corpus, cross-session delivery, and project vocabulary | **closed 2026-12-18** — WP-A–E landed and receipted (WP-E receipt `s008-cross-session` at clean `ef8270ad2`); toast guard 651 entries / 319 `alert` / 332 `removed`, vocabulary guard 74 observed / 73 `technical` / 99 `removed`, attention event/gate/render tests and live two-session receipt pass; `scripts/verify.sh quick` 149/0; pre-existing replay observation recorded in closure §10 (outside S008) | `plans/implementation/sessionless-ide-surface-corrective/008-audit-corrective-toast-corpus-cross-session-and-project-vocabulary.md` | `plans/closure/sessionless-ide-surface-corrective/008-status.md` | — |

2026-12-14 — rechecked S007 plan, resolver/seam/prompt/task/observe paths, `s007-live-r2` receipt package, guard reports and independent review; S007 implementation and receipts are complete but acceptance remains open on the red disposition guards, mixed-tree reconciliation and the pending owner questionnaire. Status record: `plans/closure/sessionless-ide-surface-corrective/007-status.md`.

2026-12-14 (committed candidate + r3 update) — checked committed candidate `c0ddcfa9b`'s `check_toast_disposition.py` writer and 14-case self-test, `docs/toast-disposition.toml` reconciliation (555 observed, 645 entries), committed fragment refusal guard self-test/live, `s007-live-r3/verification/verify-quick.log` exit 0 (148/0 in 83.8s), and `s007-live-r3` provenance/frames/manifests. Independent re-acceptance on receipt HEAD `fcf322a27` returned FAIL solely on the S006 refusal-manifest interface / rerun-session-residue gate; no confirmed product defect. S007 remains active and not closed.

2026-12-14 (owner residue disposition update) — recorded the owner's answer "Retain and report it" in proposed ADR-0093 and the S006 plan: retain an empty unlisted `SessionOrigin::Action` locator left after a denied `RunRerun` or ambiguous/persist-then-error `SessionCreate`, and report it, with no automatic cleanup or retry. The disposition resolves side-effect policy only; ADR-0093 remains proposed pending owner acceptance, S006 remains proposed, the S006 refusal-manifest interface is still absent from the candidate, and S007 remains active and not closed.

2026-12-14 (ADR-0093 acceptance) — the owner instructed "Accept ADR-0093; proceed"; ADR-0093 is accepted, S006 is active for implementation on the isolated candidate branch, and the acceptance record authorizes S006 only. The S006 refusal-manifest interface and code remain to be implemented; S007 remains active and not closed pending that interface and independent re-acceptance.

2026-12-15 (closure) — S006 closed (`3c5078a58`, `s006-live-r1`, `006-status.md`), S007 closed with final-HEAD `s007-live-r4` receipts (source `330d767d4` = `3c5078a58`, candidate HEAD `a7c1204cf`) and independent re-acceptance PASS, and S002 closed (`002-status.md`). S001 corrective complete: F1 by S005, F2 by S006. S003 remains ready.

2026-12-17 (workorder 3 audit corrective) — S003 is superseded by S008 (`plans/implementation/sessionless-ide-surface-corrective/008-audit-corrective-toast-corpus-cross-session-and-project-vocabulary.md`, registered `proposed` at baseline `4155db565`): WP-A and WP-B landed, WP-C, WP-D and WP-E are carried by S008 along with the residual S002 WP-F project-vocabulary inventory and the regression guards that would have caught the audit findings.

2026-12-17 (S008 review and promotion) — S008 reviewed against baseline `4155db565` and promoted `ready for handoff` with no open design decision: ADR-0087 already fixes the four classes, the default-on gate and the content-free payload; the manifest's 22 live non-alert production entries match §18.1 exactly; a prototyped `rust_test_scan.production_view` scan over `crates/codegg-tui/src` measures 170 `workspace` literals in 99 path+symbol groups (test-only module files excluded), so the vocabulary guard and manifest are feasible without an unbounded exception list; `EventLog::event_matches_raw_filter` / `event_matches_filter` / `replay_from` separate live delivery from replay as the plan requires. Exhaustive `CoreEvent` matches will be enumerated by the compiler during WP-D. No ADR needed.

2026-12-18 (S008 closure) — S008 closed 2026-12-18 with `plans/closure/sessionless-ide-surface-corrective/008-status.md`: WP-A–E landed; WP-E receipt `s008-cross-session` captured at clean `ef8270ad2` (binary SHA-256 `672248411b…`) shows the gate-on crossing toast `Agent question: alpha-project / WP-E origin session ready` in a foreign observer without session switch/question text and gate-off suppression with a second persisted `question_pending` row and 0 persisted attention rows; `repo-mock-check.txt` confirms no fixture in the repository. Final guards: toast manifest 651 entries = 319 `alert` + 332 `removed` (self-test 19 cases; 548 sites/54 files), vocabulary manifest 172 entries = 73 `technical` + 99 `removed` (74 observed; self-test 4 checks), `codegg validate --config codegg.example.jsonc` valid, focused suites green, `scripts/verify.sh quick` 149/0 in 85.1s; `scripts/verify.sh full` not run per instruction. The closure §10 records the pre-existing TUI session-event resubscription replay observation (medium, outside S008, not masked). All milestones on this line are closed/superseded; registry/roadmap rows and plan 008 status updated in the same commit; no downstream plan unblocked; no new ADR needed (ADR-0087 remains accepted authority).

