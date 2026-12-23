# Daemon Authorization and Originating-Principal Attribution

Identity, authorization, and audit M003, plus team-collaboration M001 HTTP
convergence. The daemon enforces project/resource semantic capabilities at
the operation boundary using transport-bound principals, and propagates
immutable originating-principal attribution into sessions, turns, jobs, and
provider selections. Every network REST/SSE compatibility route converges
on the same service — there is no second authorization framework.

`codegg-core::authorization::AuthorizationService` is the single authority
that evaluates capabilities at request time. Handler code asks for semantic
capabilities through `operation_descriptor`; role expansion stays in
`codegg-core::team` and never appears at call sites. HTTP handlers ask
through `src/server/authz.rs` with the same capabilities as their Core
equivalents.

## Decision flow

1. The transport binds an `AuthenticatedPrincipal` per connection
   (`ClientRegistry`, HTTP/WS middleware, Unix socket) — never from a
   request payload field.
2. `CoreDaemon::handle_request_with_client` resolves the
   `RequestAuthorityContext` for the trusted connection id and calls
   `authorize_request` before the dispatch match. Denied requests reply
   with a typed `CoreResponse::Error` and have zero side effect.
3. `authorize_request` maps the request through `operation_descriptor`
   (exhaustive over `CoreRequest`; adding a variant is a compile error
   until classified), resolves the project scope (`resolve_authorization_project`:
   direct `project_id`, owning session row, or job session row), and
   evaluates via `AuthorizationService`.
4. Creation arms capture the success decision context with the durable
   record through `CoreDaemon::record_origin_with_decision`, which writes
   through `OriginAttributionStore::record`. The write is best-effort:
   it warns and never fails the operation.

## LocalOwner composition

`LocalOwner` resolves through the same `AuthorizationService::authorize`
API under the broad local policy (`PolicyKind::LocalOwnerBroad`). It is an
explicit policy composition, not a bypass: the decision is still
constructed, still carries a policy marker and decision id, and still
binds attribution. Personal-local startup stays login-free; legacy
in-memory daemons without a pool decide under the same broad policy.

## Privacy

- Project enumeration is protected: `ProjectList` passes the gate as an
  enumeration decision (the principal must still be active) and
  `filter_projects_for_principal` reduces rows to `project.read` grants
  via `visible_projects`. A principal with no grants observes an empty
  list, never an error that confirms absence versus denial.
  `workspace_dashboard` is the other operation routed through
  `authorize_enumeration`; the remaining `enumeration`-scoped operations
  (`connection_list_detail`, `provider_connection_list`,
  `provider_setup_list`) carry no capability and are allowed for any
  active principal, then filtered by their own redaction rules rather
  than by project membership.
- Single-project reads deny as not-found (`denial_as_not_found`): the
  `authorization_denied` shape for `ProjectGet` is byte-identical to the
  catalog's genuinely-absent shape, so unauthorized callers cannot infer
  project existence. Presence M001 extends the same shape to
  `PresenceSnapshotGet` and `PresenceHeartbeat`: unauthorized presence
  reads/writes are indistinguishable from absent projects (no
  membership/collaborator/activity signal).
- Structured denials (`authorization_denied`,
  `authorization_scope_required`, `authorization_scope_ambiguous`,
  `authorization_principal_inactive`, `authorization_unavailable`) carry
  the operation and capability names only — no secret material and no
  project-existence signal.

## Scope kinds

- `global` — no project data; any active principal may proceed.
- `direct_project` — `project_id` locator in the DTO. A project-scoped LSP
  read and completion resolve here when their DTO carries one (ADR-0088), as
  `LspDiagnosticsGet` already does.
- `via_session` — `session_id` locator resolved through the session row
  (includes `JobSubmit`/`ScheduleCreate`/`RunRerun` when they carry a
  session). `lsp_preview_apply` uses this scope so team authorization
  resolves through the owning session project before checked mutation.
- `via_job` — `job_id` locator resolved through the job's session.
- `job exact-owner` (M001) — the `job` model tool adds a session-equality
  check on top of `via_job`: the caller's `ToolExecutionContext.session_id`
  must equal the job/notice owning session. Knowledge of a `JobId` alone
  confers no rights; forged session/turn, guessed ids, and second-principal
  access return the same denied message as not-found without leaking
  existence. Authorized callers cannot choose untrusted session/turn ids;
  background lineage is host-resolved, never model-supplied.
- `ci_watch exact-owner` (M004, C001) — same rule for watches: caller session
  must equal the watch's owning session for status/cancel/list; stolen
  handles read as not-found. Watch targets carry no credential or URL
  authority (base URLs from daemon configuration, tokens resolved per poll
  from process env and never stored); GitHub output is data, and external
  event URLs render as inert links, never instructions. C001 adds no new
  principal: the idle driver observes with the watch's frozen session/
  principal/workspace/repo lineage, and the persisted CAS lease
  (`claim_owner` = daemon service identity, never a user principal) confers
  no read rights — cross-session notification stays forbidden.
- `continuation-grant` (C002) — idle resume never follows a model-supplied
  flag alone. `ContinuationService::authorize` requires host-resolved
  job/session ids; dispatch re-validates session/principal/workspace lineage,
  expiry, budgets, resumable terminal status, owner-idle, and provider
  availability, then CAS-claims exactly one `(notice, grant)` intent. An
  observer with a guessed job/watch id holds no grant and stays notify-only;
  revocation/expiry/budget exhaustion suppress before invocation.
- `continuation-grant` (C005, ADR-0031 accepted) — authenticated grant
  workflow plus daemon-internal delegated admission. Grant management is
  three `CoreRequest` variants through this gate (`via_session` +
  `agent.invoke` for create/revoke, `session.read` for status): the
  handler re-resolves principal/session/workspace/model server-side,
  captures immutable `continuation_grant` origin attribution
  (first-write-wins, migration v78), and audits create/revoke as
  `agent_delegate`. Dispatch is never a wire operation:
  `submit_idle_continuation_turn` (exactly two callers — the post-commit
  fanout wake and the bounded restart twin, enforced by
  `check_idle_continuation_callsites.py`) revalidates the grant against
  current team/session/provider state, CAS-claims the `(notice, grant)`
  intent, and admits through the canonical `TurnSubmit` path attributed
  to the reconstructed grant owner with an `idle:<grant_id>` client
  marker (metadata only). Legacy rows without stored origin stay
  non-autonomous; revocation/expiry/budget/mismatch suppress before
  inference; ambiguity after admission becomes `needs_attention`.
- `user-prompt-queue-deliver` (M003, ADR-0038 accepted — Option B) — daemon
  - internal delivery of a queued user prompt into an ordinary turn admission.
  Dispatch is never a wire operation: `submit_queued_prompt_turn` (exactly two
  callers — the post-terminal wake and the bounded restart twin, enforced by
  `check_queue_delivery_callsites.py`, which also fails when neither caller is
  wired) claims one entry in ordinal order, resolves the delivery principal
  from **durable rows only** (owner row + `TeamStore` kind), re-authorizes
  against current team state, and admits through the canonical `TurnSubmit`
  path with a `queue:<entry_id>` client marker (metadata only).
  **The delivered principal is the queue owner.** A synthetic daemon identity
  would take the controller lease away from the owner and lock it out of its own
  queue at the first mid-turn mutation, and `is_controller_bypass` is refused
  for the same reason. `AuthMethod::QueueDelivery` /
  `TransportClass::DaemonDelivery` are a **delivery classification**, not a
  record of what authenticated the owner when the prompt was queued — a
  delivery has no originating connection, so a per-connection classification
  would be a fabrication. Neither value needs a migration: both columns are
  unconstrained `TEXT`. `CoreEvent::UserPromptQueue` is classified
  `ClientLocal`, never `Safe`: it carries prompt text and reaches the session's
  own frontend stream, not the durable projection store.
- `enumeration` — bounded listing; `project_list` is privacy-filtered
  post-read, redacted connection lists are authenticated-only.
- `opaque` — no project linkage in the DTO. Team principals fail closed
  (`authorization_scope_required`); only the local-owner broad policy
  authorizes. Opaque covers filesystem locators (`project_dir`),
  credential-adjacent connection operations, run/job/schedule stores, and
  workspace-scoped mutations. Adding project linkage to these surfaces is
  follow-up work, not a semantic gap: the fail-closed default is the
  required behavior.

**M006-B diverges from the generic projection gate, deliberately.** The
`ProjectionSubscribe` operation is `Opaque + project.observe`, which is
correct for lifecycle projections carrying workflow state. LSP reads,
completion, and diagnostics are gated at `file.read` instead
(`lsp_read_get`, `lsp_completion_get`, `lsp_diagnostics_get`,
`lsp_diagnostics_subscribe`), because diagnostics carry
source messages, code, and snippets, and `project.observe` would understate
what is disclosed. The completion read shares the reads' gate deliberately:
suggestions carry code, and no weaker `project.observe` shortcut exists.

The diagnostics **stream** is therefore its own request,
`LspDiagnosticsSubscribe`, rather than a flag on `ProjectionSubscribe`. That is
what makes the `file.read` requirement expressible at all: the gate lives in
`operation_descriptor`, so the `authorize_request` preamble enforces it before
the handler runs, and the handler carries no authorization logic of its own to
forget. A test asserts the capability directly, so folding diagnostics back
into the generic subscribe fails rather than silently regressing the gate.


### Historical test reruns: session locator, then recorded source (ADR-0093)

`run_rerun` remains `via_session` + `agent.invoke`. The TUI never sends
`RunRerun { session_id: None }`: it carries the validated `RunList` workspace
from `/test history` and reuses a bound session only when that session's
workspace id matches. With no matching session, it creates a
`SessionOrigin::Action` locator through `CoreRequest::SessionCreate`, which has
its own `direct_project` + `session.create` gate, then sends `RunRerun` with
that locator id. Authorization dispatch for `RunRerun` runs before the handler:
a denied request performs no run-store, manifest, or origin read and does not
reveal whether the run exists.

After authorization, the handler binds and checks the locator before loading
the parent manifest: the session row must be live through the deleted-filtered
`SessionStore::get`, `ProjectStorage::workspace_binding` and
`ProjectStorage::session_binding` must both be `Resolved` to the selected
workspace's project, and the bound runtime must carry the same workspace and
project. Any missing or mismatched binding fails closed with
`ineligible_authority_changed` before manifest lookup. When the parent manifest
records a non-empty source session, the same live-row, canonical-binding, and
runtime checks run for that source, which then becomes the effective validator
and child-job session identity; an empty recorded source refuses closed and no
recorded source falls back to the authorized locator. This is project-capability
authority through the locator, not exact source-owner equality.

The existing `run_rerun::validate` rules remain authoritative for Test-only
kind/status, reconstructable argv, credential-redaction refusal, and canonical
workspace/cwd. The child job is stamped with the requesting principal's
execution policy and submitted directly to the scheduler. Immediately before
submission the handler repeats the live-row, canonical-binding, and runtime
check for the effective session; a deletion observed at that check refuses, but
a deletion after it can still race with admission because deletion and
admission are not serialized. There is no durable idempotency key and no
automatic retry after an outcome-unknown response. No direct-project rerun path
is added, and neither `RunSummaryDto` nor `RunRerunAccepted` carries a
source-session id.

If `SessionCreate` succeeds and the following `RunRerun` is denied, or if
`SessionCreate` persists a row and then returns an error or unknown outcome, the
empty unlisted Action locator is retained and reported (by id when known, or as
an action session that may remain); it is not deleted or automatically retried.
The TUI's `run_rerun_in_flight` reservation is in-memory only and does not
survive restart.

## Attribution

`OriginAttribution` is built from the bound principal plus the captured
`AuthorizationDecision` (`from_authority`). One row per scope in
`origin_attribution` (introduced by migration v53; the catalog is at
storage layout 87). The store admits exactly **eight** scope kinds —
`session`, `turn`, `run`, `job`, `worktree`, `provider`, `work_order`,
and `continuation_grant` — and the Rust allow-list
(`validate_attribution_scope`) and the SQL `CHECK` on the table agree;
an unknown kind is refused rather than stored. The first write wins
(`INSERT ... ON CONFLICT DO NOTHING`), so the origin is immutable under
concurrent writers. Restart-safe: file-DB close/reopen preserves rows.

Pre-M003 records carry no canonical principal and are attributed
explicitly through `OriginAttribution::legacy_local` — the literal
`legacy-local` provenance marker — never by fabricating a team identity.

`ToolExecutionContext` carries `origin_principal` (canonical
`PrincipalId` string), `origin_auth_method`, and `origin_decision_id`
via `apply_origin`; `principal_identity` remains the compatibility
projection. Agent-loop stamping of tool receipts from turn attribution is
M005 instrumentation input; the fields, contract, and decision linkage
are owned here.

## Narrowing

Effective agent/tool authority can only narrow. `narrow_authority`
intersects parent and child capability sets;
`authorize_child_delegation` fails closed on escalation
(`child_escalates`). Every turn re-enters the daemon gate with
`agent.invoke` on the session's project, so a delegated child cannot
exceed the session grant structurally; the contract-level negative
(parent `Contributor` vs child `member.manage`) is pinned by test.

## Provider scope

`authorize_provider_use` enforces connection scope at selection/use
time: personal connections are owner-only, project connections require
the capability on the scoped project, deployment connections require an
`Owner` grant somewhere (or the local-owner broad policy).

## Audit bridge

`authorization::audit_provenance` copies the decision provenance of a
gate-enforced `AuthorizationDecision` into
`codegg_core::audit::AuditDecisionProvenance` (decision id,
correlation id, policy, project id). The daemon boundary calls it with
the decision it *just* enforced, so the append-only audit store carries
the real decision linkage. Instrumentation must use this bridge rather
than fabricating provenance: request payloads supply locators, never
authority. See `architecture/audit.md`.

## Projection adapter

`team_capabilities_to_projection` maps team grants onto
`ProjectionCapabilitySet` conservatively (observe/read only, never
`AdminBypass`); `bounded_resolver_for_principal` builds the
`BoundedProjectResolver` from `project.read` grants so
`authorize_scope` enforces the same memberships as the daemon boundary.

### Session observation (presence M003)

Session-scope `ProjectionSubscribe` requires canonical
`session.observe` on the owning project (resolved through the session
row), in addition to the gate's `project.observe`. The projection
access context is derived from the same membership
(`CoreDaemon::canonical_observe_access_for_project`: team expansion +
resolver bounded to the target project), so no synthetic allow-all
authority remains on the observation path. `ProjectionResume` is
global at the gate and rechecks per stream kind on every resume;
artifact reads/lists re-enforce the team-derived context. Session and
project subscribe plus artifact list/read gate denials use
`project_not_found`, indistinguishable from absent (same convention
as `ProjectGet` and presence reads).

### Project chat (collaboration M001), access policy (team-collaboration M002), actions (M003)

`project.chat` remains the role baseline/compatibility capability
(`Contributor` and above allow, `Viewer` denies), but it is no longer
the only gate. Team-collaboration M002 (ADR-0006) adds a revisioned
daemon-owned overlay after active membership is established:
project principal overrides, per-channel mode
(`inherit_project` | `restricted`), and channel principal overrides
(`codegg-core::collaboration::policy::effective_chat_access`).
Channel-scoped requests carry only the channel locator; the daemon
resolves the owning project server-side through the durable channel
row, so unknown or foreign channels fail closed for team principals.
Channel listing filters rows through the same resolver, so restricted
or denied channels are not enumerable or distinguishable. All
project-scoped chat denials use `project_not_found` at the gate and
`chat_channel_not_found` in the handler, both indistinguishable from
absent. Policy administration (`chat_policy_get/list`,
`chat_project_policy_set`, `chat_channel_policy_set`) requires
`member.manage` (Owner only) with optimistic revision checks; stale
writes fail with `chat_policy_conflict` and change nothing. M003
`chat_action_submit/get/list` share the chat-access gate; the submit
path additionally checks the ordinary semantic capability for the
kind (`agent.delegate` for agent tasks/reviews, `job.submit` for job
submits, `session.read` for job references) before creating anything,
so a chat grant alone never authorizes execution. See
`architecture/collaboration.md`.

### Remote node targeting (Eggwork M001)

`job.submit` says the caller may submit work to a project; it does not
say the caller may send that work to another machine. A job or schedule
that names an Eggwork node therefore passes a **second** authorization
gate: the caller must hold `Capability::NodeTarget` (wire name
`node.target`) in the resolved project scope. The capability is granted
to project **owners** only, so a contributor who may submit jobs still
cannot name a remote node.

The gate is not a `CoreRequest` variant — it is a second decision
evaluated inside the `job_submit` / `schedule_create` handlers, using
the same `AuthorizationService` and the same `OperationDescriptor`
mechanism under the operation name `job_submit_node_target`. It is
deliberately *not* a new request: naming a node is an attribute of a
job submission, not a separate authority to acquire.

`node.target` is nonetheless reachable through one ordinary operation:
`node_telemetry_read` (`CoreRequest::NodeTelemetry`) is `opaque` +
`node.target`. Because it is opaque, a team principal fails closed with
`authorization_scope_required` unless the project scope resolves
server-side; the local-owner broad policy passes it. Reading node
telemetry therefore never widens the *ability to target* a node — it
is a separate read gated on the same capability.

The second gate is only half the decision. The daemon-owned
`RemoteTargetPolicy` (`src/core/remote_targets.rs`) is the other half:
it holds the administrator's approved-node allowlist and posture
ceiling from the daemon configuration. Both gates fail closed, and the
administrator gate runs first so an unauthorized caller learns nothing
about which nodes exist. Neither gate — nor any refusal message — ever
names an endpoint, a certificate path, or a key path.

The local-owner broad policy owns the daemon and passes the node-target
gate without team state, exactly as it passes every other gate.

See `architecture/jobs.md` ("Explicit target boundary") for the shape
gate and the schedule-preservation contract.

### Session launch and the checkout split (M006)

`session_launch` is `direct_project` + `session.create`: the session is
the primary effect. Allocating a **managed checkout** is a *separate*
effect — it creates a branch and a working tree in the repository — so a
launch that allocates one passes a second gate,
`CoreDaemon::authorize_launch_checkout`, under the synthetic operation
name `worktree_create` (`direct_project` + `worktree.create`). A grant
carrying `session.create` but not `worktree.create` therefore fails
closed for a launch that allocates a checkout.

A launch placed in an **existing** managed checkout allocates nothing,
so it does not ask for `worktree.create`; the checkout it names is
already owned by the project, and the service refuses a checkout
belonging to another project. The second check returns `Ok(None)` when
it does not apply, so the caller can tell "no second check applies"
from "the second check passed".

### Team membership and device-token administration (team-collaboration M003)

Membership operations (`team_membership_list/add/update/revoke`) are
`DirectProject + member.manage` (Owner only): a project Owner manages
only their own project, and gate denials use `project_not_found` so
unauthorized callers cannot infer project existence or membership.
Principal/token operations (`team_principal_list/create/status_set`,
`team_token_list/create/revoke`) are `Opaque + project.configure`:
they carry no project locator, so ordinary team principals fail
closed with `authorization_scope_required` and only the LocalOwner
broad policy passes — a project Owner can never mint
deployment-wide device credentials via a shared project.
`team_capabilities` is a global version probe. Mutations audit as
`membership_change` (member/role/revision) and `authentication`
(method/transport/kind/outcome); token digests and plaintext never
enter audit metadata. See `architecture/identity.md`.

### Shared-session controller lease (team-collaboration M004)

Successful `TurnSubmit` atomically establishes a turn-scoped controller
lease (ADR-0007) attributed to the submitting principal, durable in
`session_turn_controller` (migration v65) and mirrored into the
in-memory turn handle. While the turn is active, the controller
principal is required *in addition to* existing capabilities for
`turn_steer`, `turn_cancel`, and permission/question responses; the
lease narrows authority and never widens it. Same-principal second
devices pass (client identity is audit/presence metadata, not a second
authority); observers, Viewers, and chat grants never satisfy the
predicate. Transfer is controller-only to an eligible (`agent.invoke`)
recipient under CAS revision; release is controller-only under CAS;
forced takeover requires Maintainer/Owner (`project.configure` gate
plus an explicit role check), a bounded reason, and is audited as
`membership_change` with ids/revision only. Terminal transitions
release the lease (the per-turn reaper and restart recovery both
delete on turn match, so stale writers observe `NotFound` and change
nothing); ambiguous provenance (no lease, legacy attribution, revoked
controller) fails closed until an explicit recovery takeover with
`expected_revision: 0`. Permission/question Core handlers resolve the
owning session/turn from the pending id before the check, and the
REST hook (`authorize_control_response_for_turn`) enforces the same
predicate after the `session.create` gate, so no legacy route mutates
the active turn outside the controller gate. `session_control_get`
(`session.read`), `session_control_request/transfer/release`
(`agent.invoke`), and `session_control_takeover`
(`project.configure`) are `ViaSession`; gate denials use
`project_not_found`, handler controller denials use the typed
`session_control_not_controller` / `session_control_conflict` codes.
See `architecture/session.md` and `plans/adrs/ADR-0007-*`.

### Project work orders (M001)

Every `work_order_*` operation except `work_order_capabilities` is
project-scoped from its first version. Creation
(`work_order_create`, `work_order_batch_create`) requires
`session.create` — the authority sufficient to create the future
session; reads (`work_order_get/list`, `work_order_lane_get/list`,
`work_order_occurrence_get/list`, `work_order_summary`) use
`session.read`; cancel/update/pause/resume/lane
create/reorder/attach use `session.create`. ID-only requests
(`work_order_get/update/cancel/pause/resume`,
`work_order_lane_get/reorder/attach`, `work_order_occurrence_get`,
`work_order_occurrence_list` via its work order) resolve the owning
project server-side through the durable work-order/occurrence/lane
row, so no broad local-owner-only opaque operation is the primary
team-facing surface. All work-order denials use `project_not_found`,
indistinguishable from absent — unauthorized callers cannot enumerate
waiting work or infer project existence from an opaque id. Creator
origin attribution is captured immutably on creation
(`OriginAttributionStore` scope `work_order`, first-write-wins). See
`architecture/work_orders.md`.

### Project work-order triggers (M005)

Trigger *management* is ordinary principal-authorized project
mutation/reads: `work_order_trigger_create/revoke` require
`session.create`, `work_order_trigger_list/get` require
`session.read`, trigger locators resolve server-side through the
durable row, and denials keep the `project_not_found` shape.
Trigger *firing* is deliberately not a Core operation — no
`WorkOrderTriggerFire` request variant exists — so a trigger bearer
can never authorize general Core APIs. The bearer verifies against
the stored verifier inside the narrow HTTP POST route only and never
enters principal resolution. See `architecture/work_orders.md`.

### HTTP compatibility convergence (team-collaboration M001)

`src/server/authz.rs` is the single server-side adapter. It accepts the
transport-bound `AuthenticatedPrincipal` plus canonical operation/scope
information and delegates to the same `AuthorizationService` and canonical
scope resolvers — never a duplicated role expansion:

- Project/session/workspace/file routes use the same capabilities as their
  Core equivalents; project enumeration filters by `visible_projects`
  before building rows. Raw daemon-local workspace/project bootstrap is
  the exception: `WorkspaceRegister` (`opaque` + `project.configure`),
  global `WorkspaceList` (`opaque` + `project.read`), and
  `ProjectRegister` (`opaque` + `project.configure`) carry no project
  locator, so team principals fail closed with
  `authorization_scope_required` and only LocalOwner/proven-local
  authorizes. A `workspace_id` locator never proves ownership. Team
  project creation is intentionally unavailable until a safe
  workspace/deployment authority contract exists; project-scoped
  workspace mutation under `project.configure` remains available.
  `POST /api/project` is `LocalOwnerOnly` compatibility and cannot widen
  Core authority; REST remains an adapter surface.
- File routes require explicit canonical project/workspace context and
  `file.read` / `file.modify`; ambiguous or scope-free team requests fail
  closed.
- Permission/question lists require `session.read` on the owning session;
  responses require `session.create` via `authorize_control_response`,
  which M004 narrows to the active-turn controller lease
  (`authorize_control_response_for_turn` enforces the lease after the
  capability gate, including turn-match and revocation rechecks).
- Config/provider/tool/MCP, global SSE, and raw `POST /api/project`
  bootstrap are LocalOwner-only compatibility (no safe project scope);
  legacy `/ws` is LocalOwner-only with no projection authority. Team
  denials are privacy-safe 404s (`project_not_found` or equivalent)
  with zero side effects.
- The executable route-disposition matrix
  (`route_disposition_table()`) classifies every authenticated route;
  `scripts/check_http_route_disposition.py` enforces coverage so new
  routes cannot be mounted without a disposition.

## Failure, restart, contention

- Denied requests have zero side effect (gate precedes dispatch).
- Revocation races fail new authorization: decisions bind the membership
  revision observed at decision time, and `TeamStore` revision checks
  reject stale re-grants (`RevisionConflict`).
- In-flight work keeps its immutable origin; continuation/cancellation
  consume the captured policy/revision.
- Restart rebuilds no broader grants: membership and attribution rows
  persist; `ensure_local_owner` reconverges idempotently.
- Attribution writes are best-effort (warn, never fail the operation);
  M004 hardens the audit failure policy.

## Operation-to-capability matrix

Source of truth is `operation_descriptor` in
`crates/codegg-core/src/authorization/policy.rs`, re-exported by the
canonical `codegg_core::authorization` facade
(`scripts/check_authorization_matrix.py` enforces coverage). The table below
is the exhaustive operation-name matrix from `operation_descriptor`; multiple
`CoreRequest` variants may share one operation name. The authoritative counts
live only in [the overview's verified-count table](overview.md#verified-counts).

`representative_requests()` is a test sample, not an inventory of authorized
operations. Check coverage against the exhaustive descriptor, not the sample.

Group provenance of the rows below: repository initialization adds
`project_init_draft` and `project_init_publish`; M004 adds
`audit_capabilities`, `audit_export`, `audit_query` — see
`architecture/audit.md` for the audit store contract; collaboration M001
adds thirteen `chat_*` rows (twelve on `project.chat` plus the global
`chat_capabilities` negotiation row), of which M003 adds three
`chat_action_*` rows on the same gate; collaboration M002 adds four
chat-policy administration rows on `member.manage`; work orders M001
adds seventeen `work_order_*` rows below, all project-scoped on
`session.create`/`session.read` (repository binding adds `work_plan_*`
plus `work_order_bind_repository` on the same gates); M005 adds four
`work_order_trigger_*` management rows on the same gates (firing is
not a Core operation); provider reasoning control M002 adds three global
rows below — `reasoning_preference_get`, `reasoning_preference_set`, and the
`reasoning_capabilities` negotiation row, all principal-scoped like the
approval preferences and never project-keyed):

| Operation | Scope | Capability |
| `active_goal_load` | via_session | `session.read` |
| `agent_select` | via_session | `agent.invoke` |
| `approval_mode_set` | global | `none` |
| `approval_preference_get` | global | `none` |
| `asset_refresh` | direct_project | `project.configure` |
| `asset_refresh_capabilities` | global | `none` |
| `asset_refresh_status` | direct_project | `project.read` |
| `audit_capabilities` | global | `none` |
| `audit_export` | direct_project | `audit.read` |
| `audit_query` | direct_project | `audit.read` |
| `chat_action_get` | direct_project | `project.chat` |
| `chat_action_list` | direct_project | `project.chat` |
| `chat_action_submit` | direct_project | `project.chat` |
| `chat_capabilities` | global | `none` |
| `chat_channel_ensure` | direct_project | `project.chat` |
| `chat_channel_list` | direct_project | `project.chat` |
| `chat_channel_policy_set` | direct_project | `member.manage` |
| `chat_composing_list` | direct_project | `project.chat` |
| `chat_composing_set` | direct_project | `project.chat` |
| `chat_edit` | direct_project | `project.chat` |
| `chat_history` | direct_project | `project.chat` |
| `chat_history_older` | direct_project | `project.chat` |
| `chat_policy_get` | direct_project | `member.manage` |
| `chat_policy_list` | direct_project | `member.manage` |
| `chat_project_policy_set` | direct_project | `member.manage` |
| `chat_read_get` | direct_project | `project.chat` |
| `chat_read_set` | direct_project | `project.chat` |
| `chat_redact` | direct_project | `project.chat` |
| `chat_send` | direct_project | `project.chat` |
| `chat_sync` | direct_project | `project.chat` |
| `command_catalog` | direct_project | `project.read` |
| `command_run` | direct_project | `command.execute` |
| `connection_delete` | opaque | `project.configure` |
| `connection_disable` | opaque | `project.configure` |
| `connection_enable` | opaque | `project.configure` |
| `connection_get` | opaque | `project.read` |
| `connection_list_detail` | enumeration | `none` |
| `connection_purge` | opaque | `project.configure` |
| `connection_refresh_begin` | opaque | `project.configure` |
| `connection_refresh_cancel` | opaque | `project.read` |
| `connection_refresh_status` | opaque | `project.read` |
| `connection_restore` | opaque | `project.configure` |
| `connection_rotate_begin` | opaque | `project.configure` |
| `connection_rotate_cancel` | opaque | `project.configure` |
| `connection_rotate_secret_stage` | opaque | `project.configure` |
| `connection_rotate_status` | opaque | `project.read` |
| `continuation_grant_create` | via_session | `agent.invoke` |
| `continuation_grant_revoke` | via_session | `agent.invoke` |
| `continuation_grant_status` | via_session | `session.read` |
| `document_capabilities` | global | `none` |
| `document_create` | direct_project | `file.modify` |
| `document_delete` | direct_project | `file.modify` |
| `document_modify` | direct_project | `file.modify` |
| `document_read` | direct_project | `file.read` |
| `edit_checkpoint_get` | opaque | `file.read` |
| `edit_checkpoint_list` | via_session | `file.read` |
| `edit_checkpoint_reapply` | via_session | `file.modify` |
| `edit_checkpoint_reapply_latest` | via_session | `file.modify` |
| `edit_checkpoint_undo` | via_session | `file.modify` |
| `edit_checkpoint_undo_latest` | via_session | `file.modify` |
| `eggpool_connection_cancel` | opaque | `project.read` |
| `eggpool_connection_create` | opaque | `project.configure` |
| `eggpool_connection_status` | opaque | `project.read` |
| `execution_policy_get` | global | `none` |
| `reasoning_capabilities` | global | `none` |
| `reasoning_preference_get` | global | `none` |
| `reasoning_preference_set` | global | `none` |
| `goal_checkpoint` | via_session | `session.create` |
| `goal_clear` | via_session | `session.create` |
| `goal_done` | via_session | `session.create` |
| `goal_from_file` | via_session | `agent.invoke` |
| `goal_pause` | via_session | `session.create` |
| `goal_resume` | via_session | `session.create` |
| `goal_set` | via_session | `agent.invoke` |
| `goal_set_budget` | via_session | `session.create` |
| `goal_show` | via_session | `session.read` |
| `human_shell_promotion_stage` | via_session | `agent.invoke` |
| `human_shell_promotions_get` | via_session | `agent.invoke` |
| `human_shell_run_cancel` | direct_project | `command.execute` |
| `human_shell_run_capabilities` | global | `none` |
| `human_shell_run_create` | direct_project | `command.execute` |
| `human_shell_run_read` | direct_project | `command.execute` |
| `git_read` | direct_project | `git.read` |
| `initialize` | global | `none` |
| `interactive_process_attach` | global | `none` |
| `interactive_process_capabilities` | global | `none` |
| `interactive_process_create` | global | `none` |
| `interactive_process_detach` | global | `none` |
| `interactive_process_input` | global | `none` |
| `interactive_process_list` | global | `none` |
| `interactive_process_remove` | global | `none` |
| `interactive_process_resize` | global | `none` |
| `interactive_process_resume` | global | `none` |
| `interactive_process_terminate` | global | `none` |
| `habit_candidate_dismiss` | via_session | `command.execute` |
| `habit_candidate_list` | via_session | `command.execute` |
| `job_attempts` | via_job | `session.read` |
| `job_cancel` | via_job | `job.cancel` |
| `job_get` | via_job | `session.read` |
| `job_list` | opaque | `session.read` |
| `job_recovery_report` | opaque | `audit.read` |
| `job_retry` | via_job | `job.cancel` |
| `job_submit` | via_session | `job.submit` |
| `job_wait` | via_job | `session.read` |
| `lsp_completion_get` | direct_project | `file.read` |
| `lsp_cache_status_get` | direct_project | `file.read` |
| `lsp_control` | via_session | `lsp.control` |
| `lsp_diagnostics_get` | direct_project | `file.read` |
| `lsp_diagnostics_subscribe` | direct_project | `file.read` |
| `lsp_preview_apply` | via_session | `file.modify` |
| `lsp_preview_read` | direct_project | `file.read` |
| `lsp_read_get` | direct_project | `file.read` |
| `lsp_server_status_get` | direct_project | `file.read` |
| `lsp_workflow_execute` | direct_project | `file.read` |
| `managed_worktree_archive` | opaque | `worktree.remove` |
| `managed_worktree_cleanup` | opaque | `worktree.remove` |
| `managed_worktree_get` | opaque | `git.read` |
| `managed_worktree_list` | opaque | `git.read` |
| `memory_forget` | global | `none` |
| `memory_list` | global | `none` |
| `memory_remember` | global | `none` |
| `memory_search` | global | `none` |
| `model_select` | via_session | `agent.invoke` |
| `models_refresh` | global | `none` |
| `network_intent_set` | global | `none` |
| `node_telemetry_read` | opaque | `node.target` |
| `notification_speak` | global | `none` |
| `notification_stop` | global | `none` |
| `permission_respond` | global | `none` |
| `presence_capabilities` | global | `none` |
| `presence_heartbeat` | direct_project | `project.observe` |
| `presence_snapshot_get` | direct_project | `project.observe` |
| `project_agent_trust_read` | opaque | `project.read` |
| `project_agent_trust_record` | opaque | `project.configure` |
| `project_archive` | direct_project | `project.configure` |
| `project_catalog_capabilities` | global | `none` |
| `project_delete` | direct_project | `project.configure` |
| `project_get` | direct_project | `project.read` |
| `project_health` | direct_project | `project.read` |
| `project_init_draft` | direct_project | `file.read` |
| `project_init_publish` | direct_project | `file.modify` |
| `project_list` | enumeration | `project.read` |
| `project_register` | opaque | `project.configure` |
| `project_restore` | direct_project | `project.configure` |
| `project_update` | direct_project | `project.configure` |
| `projection_ack` | global | `none` |
| `projection_artifact_list` | direct_project | `project.observe` |
| `projection_artifact_read` | direct_project | `project.observe` |
| `projection_capabilities` | global | `none` |
| `projection_resume` | global | `none` |
| `projection_snapshot_get` | opaque | `project.observe` |
| `projection_subscribe` | opaque | `project.observe` |
| `projection_unsubscribe` | global | `none` |
| `provider_connection_create` | opaque | `project.configure` |
| `provider_connection_list` | enumeration | `none` |
| `provider_connection_models` | opaque | `project.read` |
| `provider_setup_list` | enumeration | `none` |
| `question_respond` | global | `none` |
| `resume` | global | `none` |
| `run_artifact_read` | opaque | `session.read` |
| `run_get` | opaque | `session.read` |
| `run_list` | opaque | `session.read` |
| `run_rerun` | via_session | `agent.invoke` |
| `runtime_policy_set` | global | `none` |
| `sandbox_profile_set` | global | `none` |
| `schedule_create` | via_session | `job.submit` |
| `schedule_delete` | opaque | `job.cancel` |
| `schedule_get` | opaque | `session.read` |
| `schedule_list` | opaque | `session.read` |
| `schedule_pause` | opaque | `job.cancel` |
| `schedule_resume` | opaque | `job.cancel` |
| `scheduler_snapshot` | opaque | `session.read` |
| `scratch_reclaim` | opaque | `file.modify` |
| `scratch_usage` | opaque | `none` |
| `session_archive` | via_session | `session.create` |
| `session_attach` | via_session | `session.read` |
| `session_control_get` | via_session | `session.read` |
| `session_control_release` | via_session | `agent.invoke` |
| `session_control_request` | via_session | `agent.invoke` |
| `session_control_takeover` | via_session | `project.configure` |
| `session_control_transfer` | via_session | `agent.invoke` |
| `session_create` | direct_project | `session.create` |
| `session_create_from_template` | direct_project | `session.create` |
| `session_delete` | via_session | `session.create` |
| `session_export` | via_session | `session.read` |
| `session_fork` | via_session | `session.read` |
| `session_import_data` | opaque | `session.create` |
| `session_launch` | direct_project | `session.create` |
| `session_lifecycle_get` | via_session | `session.read` |
| `session_list` | direct_project | `session.read` |
| `session_load` | via_session | `session.read` |
| `session_message_counts` | opaque | `session.read` |
| `session_messages_load` | via_session | `session.read` |
| `session_prompt_submit` | via_session | `agent.invoke` |
| `session_rename` | via_session | `session.create` |
| `session_restore` | via_session | `session.create` |
| `session_selection_get` | via_session | `session.read` |
| `session_selection_list` | via_session | `session.read` |
| `session_selection_models` | via_session | `session.read` |
| `session_selection_update` | via_session | `agent.invoke` |
| `session_share` | via_session | `project.configure` |
| `session_unshare` | via_session | `project.configure` |
| `skill_catalogue_list` | direct_project | `project.read` |
| `snapshot_daemon` | global | `none` |
| `snapshot_models` | global | `none` |
| `snapshot_session` | via_session | `session.read` |
| `snapshot_workspace` | opaque | `project.read` |
| `subscribe` | global | `none` |
| `task_delete` | global | `none` |
| `task_list` | global | `none` |
| `task_model_preference_set` | global | `none` |
| `task_schedule` | global | `none` |
| `team_capabilities` | global | `none` |
| `team_membership_add` | direct_project | `member.manage` |
| `team_membership_list` | direct_project | `member.manage` |
| `team_membership_revoke` | direct_project | `member.manage` |
| `team_membership_update` | direct_project | `member.manage` |
| `team_principal_create` | opaque | `project.configure` |
| `team_principal_list` | opaque | `project.configure` |
| `team_principal_status_set` | opaque | `project.configure` |
| `team_token_create` | opaque | `project.configure` |
| `team_token_list` | opaque | `project.configure` |
| `team_token_revoke` | opaque | `project.configure` |
| `todo_list` | via_session | `session.read` |
| `tool_program_call_page` | opaque | `session.read` |
| `tool_program_inspect` | opaque | `session.read` |
| `tool_program_list` | via_session | `session.read` |
| `tool_program_notification_reinject` | via_session | `agent.delegate` |
| `tool_program_recovery_debug_inspect` | via_session | `agent.delegate` |
| `turn_cancel` | via_session | `agent.invoke` |
| `turn_steer` | via_session | `agent.invoke` |
| `turn_submit` | via_session | `agent.invoke` |
| `user_prompt_queue_add` | via_session | `agent.invoke` |
| `user_prompt_queue_adopt` | via_session | `agent.invoke` |
| `user_prompt_queue_delete` | via_session | `agent.invoke` |
| `user_prompt_queue_edit` | via_session | `agent.invoke` |
| `user_prompt_queue_list` | via_session | `session.read` |
| `user_prompt_queue_reorder` | via_session | `agent.invoke` |
| `user_prompt_queue_send_now` | via_session | `agent.invoke` |
| `user_prompt_queue_transfer` | via_session | `agent.invoke` |
| `work_order_batch_create` | direct_project | `session.create` |
| `work_order_bind_repository` | direct_project | `session.create` |
| `work_order_cancel` | direct_project | `session.create` |
| `work_order_capabilities` | global | `none` |
| `work_order_create` | direct_project | `session.create` |
| `work_order_get` | direct_project | `session.read` |
| `work_order_lane_attach` | direct_project | `session.create` |
| `work_order_lane_create` | direct_project | `session.create` |
| `work_order_lane_get` | direct_project | `session.read` |
| `work_order_lane_list` | direct_project | `session.read` |
| `work_order_lane_reorder` | direct_project | `session.create` |
| `work_order_list` | direct_project | `session.read` |
| `work_order_occurrence_get` | direct_project | `session.read` |
| `work_order_occurrence_list` | direct_project | `session.read` |
| `work_order_pause` | direct_project | `session.create` |
| `work_order_resume` | direct_project | `session.create` |
| `work_order_summary` | direct_project | `session.read` |
| `work_order_trigger_create` | direct_project | `session.create` |
| `work_order_trigger_get` | direct_project | `session.read` |
| `work_order_trigger_list` | direct_project | `session.read` |
| `work_order_trigger_revoke` | direct_project | `session.create` |
| `work_order_update` | direct_project | `session.create` |
| `work_plan_bind_repository` | direct_project | `session.create` |
| `work_plan_repository_binding` | direct_project | `session.read` |
| `workspace_archive` | opaque | `project.configure` |
| `workspace_config_reload` | opaque | `project.configure` |
| `workspace_dashboard` | enumeration | `project.read` |
| `workspace_directory_list` | direct_project | `file.read` |
| `workspace_list` | opaque | `project.read` |
| `workspace_register` | opaque | `project.configure` |
| `workspace_services_snapshot` | global | `none` |
| `workspace_snapshot_request` | opaque | `project.read` |
| `worktree_list` | opaque | `git.read` |

### Deliberate divergence: the queue read is narrower than the promotion read

`user_prompt_queue_list` and `human_shell_promotions_get` are both
session-scoped reads, and they are **not** authorized the same way:

| Operation | Capability | Why |
|---|---|---|
| `human_shell_promotions_get` | `agent.invoke` | The older precedent. A read, gated with the broader invoke capability. |
| `user_prompt_queue_list` | `session.read` | ADR-0035: "queue reads are subject to session read authority". |

Do not copy the promotion precedent when adding queue operations. The
practical difference is observable: a `Viewer` role holds `session.read` but
not `agent.invoke`, so a Viewer may read the prompt queue while the same
principal is refused the promotion read. Widening the queue read to
`agent.invoke` would silently flip both outcomes.

The read is classified in `UNINSTRUMENTED_OPERATIONS`, alongside
`human_shell_promotions_get` — a read of inert metadata with no shared-state
mutation. `scripts/check_audit_coverage.py` fails any operation in neither
list, so a new queue operation must be classified rather than omitted.

### Queue mutation authority (M002b, ADR-0037, accepted — Option B)

The six owner-gated mutating operations — `user_prompt_queue_add`,
`user_prompt_queue_edit`, `user_prompt_queue_delete`,
`user_prompt_queue_reorder`, `user_prompt_queue_adopt`, and
`user_prompt_queue_transfer` — require `agent.invoke`, which is the
capability the **capability gate** enforces. That gate is necessary but
**not sufficient**: `agent.invoke` says the caller may act on this
project, not that this caller owns this session's queue.

The seventh `agent.invoke` queue operation,
`user_prompt_queue_send_now`, is deliberately **not** one of the six
(M006 / ADR-0036): it reaches a *running turn* rather than editing the
queue, so it is gated by the **turn controller** alone. Binding it to
the durable queue owner would refuse the legitimate case of a caller
steering its own turn in a session it does not own. The queue-side
ownership check still happens, but inside the settlement write, where it
answers a different question ("may this principal change this queue?").
Do not fold `send_now` into the six.

The second condition is the **durable, session-scoped queue owner** (v81
`user_prompt_queue_owner`), enforced by `ControllerScope::QueueMutation` /
`ControllerScope::QueueAdoption` in `src/core/daemon_control.rs`, and re-checked
by the store inside the mutation's own transaction. `Capability::AgentInvoke`
cannot express a per-session identity row, which is exactly why the handler
check exists. See `architecture/core.md` for the full contract.

This is a real session-scoped authority, **not** the `is_controller_bypass`
identity comparison. The bypass is an identity-only check against
`LOCAL_OWNER_PRINCIPAL_ID` that is not bound to a session; ADR-0037 rules out
extending it, and the code implements that — the bypass's early return is
guarded by `matches!(scope, ControllerScope::Turn { .. })`. Without that guard
the local interactive owner could mutate **any** session's queue, which is the
defect ADR-0037 exists to prevent.

A refused caller learns **nothing** about who the owner is:
`user_prompt_queue_not_owner` carries no owner identity, because naming the
owner to a refused caller would itself be the leak the refusal exists to
prevent. A caller who already holds `agent.invoke` on the session can tell
"absent" from "not yours", which ADR-0037 permits — it scopes the refusal rather
than requiring indistinguishability.

### Audit: queue operations use `prompt_submit`, not `membership_change`

Every queue mutation, **including adoption, transfer, and `send_now`**, maps
to the `prompt_submit` audit action in `INSTRUMENTED_OPERATIONS`. This
**deliberately
diverges** from `session_control_transfer`, which maps to `membership_change`.
The divergence is directed by ADR-0037 — queue authority is queue authority —
and is recorded rather than "corrected"; matching the transfer precedent would
put queue mutations in the wrong bucket.

Records are built by
`audit_instrumentation::user_prompt_queue_mutation_event`, which emits the
`prompt_submit` action with queue-shaped metadata. It is not
`prompt_submit_event`, because that builder requires a `turn_id` and a prompt
digest and a queue mutation has neither — forcing it would mean inventing a turn
id or a digest for an entry that is not yet a turn. Metadata carries entry
identity, the actor's own owner identity, and a byte count. **No prompt text,
and no digest of it**: a length is bounded, a digest is a content oracle.

The daemon-internal **delivery** of a queued prompt is a separate builder,
`user_prompt_queue_delivery_event`, because a delivery *does* have a turn id
once the turn is admitted. It is not a `CoreRequest` operation and so carries
no `operation_descriptor` row; it is covered by the synthetic
`user_prompt_queue_deliver` name in `INSTRUMENTED_OPERATIONS`.

### Command execution authority (M007-D, ADR-0052)

A daemon-effect command is an **effect**, so it carries the dedicated
`command.execute` capability rather than a generic project grant
(`crates/codegg-core/src/authorization/policy.rs:166`, operation name
`command_run`, scope kind `direct_project`). Three properties are
load-bearing:

- **The capability is a property of the catalog entry, and the daemon
  re-checks it.** A client cannot widen it. The catalog's entry names the
  capability the form requires, and the daemon resolves the form against
  its own catalog before it executes anything — a request that names a
  form the daemon does not serve is refused with a typed reason, not
  executed.
- LSP restart, per-server stop, and semantic-cache clear are deliberately
  narrower inner effects: the command still requires `command.execute`, and
  its typed `LspControl` request independently requires `lsp.control`
  (`Maintainer` and `Owner`). Contributor command access cannot control a
  daemon-shared language server or clear its cache. Cache status is a separate
  `file.read` inspection and returns only bounded counts for the active
  session workspace. Server selectors resolve only against an existing server
  under the authorized session workspace; cache operations use that session
  workspace without accepting a root from the caller.
- **Reading the catalog is not executing a command.** `command_catalog`
  takes the same `project.read` grant the skill catalogue takes
  (`policy.rs:156`): knowing that `/reload` exists says nothing about
  what it may change. A catalog read creates **no** canonical `Run`.
- **A frontend effect creates no `Run` at all.** It is a declared,
  finite, non-mutating action the frontend executes locally
  (`crates/codegg-core/src/frontend_action.rs`); it is not an effect, so
  it is not audited as one. A **daemon effect** is audited as a canonical
  `Run`, and that audit is the effect's only one — the dispatch itself is
  not audited a second time.


```bash
cargo test -p codegg-core --lib authorization
cargo test --test core_daemon -- identity_m003_daemon_authorization
python3 scripts/check_authorization_matrix.py --verbose
python3 scripts/check_project_catalog_invariants.py --verbose
bash scripts/check-core-boundary.sh
cargo fmt --all -- --check
scripts/verify.sh quick
```

## Source verification

**2026-12-15 re-verification (S006 / ADR-0093).** Checked
`operation_descriptor` (`run_rerun` stays `via_session` + `agent.invoke`;
`session_create` stays `direct_project` + `session.create`),
`src/core/daemon_jobs.rs` (`CoreRequest::RunRerun` handler and
`rerun_session_matches_workspace`), `crates/codegg-tui/src/commands/run_rerun.rs`
(`start_run_rerun`, `create_locator_and_rerun`, `resolve_rerun_workspace`),
`RunSummaryDto`, `RunRerunAccepted`, and the rerun tests in
`tests/core_daemon/run_rerun.inc` and `commands/run_rerun.rs`. No
source-owner equality, direct-project rerun path, source-session DTO field, or
deletion/admission serialization was added.

**2026-12-11 re-verification (S004 WP-D and WP-B).** Six LSP descriptors now
state `direct_project` + `file.read`: `lsp_read_get`, `lsp_completion_get`,
`lsp_server_status_get`, `lsp_cache_status_get`, `lsp_workflow_execute` (WP-D)
and `lsp_preview_read` (WP-B, once its request carried the locators).
`lsp_preview_apply` stays `via_session` + `file.modify`, and `lsp_control`'s
mutating arm stays `via_session` + `lsp.control`. Checked at `ecf4ce8cb`
against `operation_descriptor` in
`crates/codegg-core/src/authorization/policy.rs` and the runtime that resolves
each request: `resolve_authorization_project` in `src/core/daemon.rs` reads
the direct locator, and its `session_id_for_request` boundary treats an empty
session as no scope rather than as `Some("")`. The matrix guard verifies the
table against the descriptor; a policy test asserts the preview pair's two
scope kinds directly.

**2026-12-10 re-verification (S002 WP-D).** Checked the trust request variants in
`crates/codegg-protocol/src/core.rs` against `operation_descriptor` in
`crates/codegg-core/src/authorization/policy.rs` and the `ScopeKind::Opaque`
contract. `project_agent_trust_read` is `opaque` / `project.read`;
`project_agent_trust_record` is `opaque` / `project.configure`. Both requests
carry workspace scope without a project or session locator, so team-principal
authority remains fail-closed; no project grant was added for these operations.
The matrix guard verifies the table against the source descriptor.

Verified 2026-10-23 against `crates/codegg-core/src/authorization/policy.rs`
(`operation_descriptor`, `representative_requests`),
`crates/codegg-core/src/authorization.rs`,
`crates/codegg-core/src/authorization/authority.rs`,
`crates/codegg-core/src/authorization/attribution.rs`,
`crates/codegg-protocol/src/core.rs`,
`crates/codegg-core/src/session/schema.rs`,
`crates/codegg-core/src/audit_instrumentation.rs`,
`src/core/daemon.rs`, `src/core/daemon_control.rs`, `src/core/daemon_turns.rs`,
`src/core/daemon_queue_delivery.rs`, `src/core/remote_targets.rs`,
`src/server/authz.rs`, and `src/tool/backend.rs`.

**Counts re-measured.** Extracted every operation-name literal from the
`operation_descriptor` body (both the single-line
`OperationDescriptor::new("name", …)` arms and the multi-line form):
**260 arms carrying 260 distinct operation names**. Mapped all **266**
`CoreRequest` variants onto those arms — the match is exhaustive with no
wildcard arm — and counted the `representative_requests()` list at **250**
entries. Corrected the prose counts "228 native operations" → **260**, and the
stale "226 operations" / "226 doc rows" → **260** operations and **260** doc
rows. Corrected the stale collaboration group size: M001 contributes
**thirteen** `chat_*` rows (twelve on `project.chat` plus the global
`chat_capabilities` negotiation row), not twelve; confirmed M003's three
`chat_action_*` rows on the same gate and M002's four chat-policy
administration rows on `member.manage` — **20** `chat_*` rows in total.
Confirmed work orders M001 is seventeen `work_order_*` rows, with
`work_plan_*` and `work_order_bind_repository` on the same
`session.create`/`session.read` gates, and M005's four
`work_order_trigger_*` rows (**22** `work_order_*` plus **2** `work_plan_*`
rows in total).

**Table corrected and rebuilt.** The previous table was missing **five**
rows that exist in the source: `document_create`, `document_delete`,
`node_telemetry_read`, `session_launch`, and `user_prompt_queue_send_now`.
The table was regenerated directly from the source arms — every row's scope
and capability was re-derived from its `OperationDescriptor::new` arguments
and the `Capability` serde wire names in `crates/codegg-core/src/team.rs` —
and re-sorted alphabetically. The doc table and the source operation-name
set now agree exactly: 260 rows, 260 names, zero additions, zero removals.
This merged tree also carries M002's three provider reasoning-control
operations (`reasoning_preference_get`, `reasoning_preference_set`,
`reasoning_capabilities`), so the table agrees with the source at 260.

**Sample-vs-set claim corrected.** `representative_requests()` is a sample,
not the operation set: 10 operations have no representative request at all
(`document_read`, `document_create`, `document_delete`, `document_modify`,
`document_capabilities`, `project_delete`, `project_init_draft`,
`project_init_publish`, `user_prompt_queue_send_now`,
`workspace_directory_list`). The doc now states this instead of implying a
1:1 correspondence.

**Other corrections.** Corrected the attribution scope list: the store
admits **eight** scope kinds (`session`, `turn`, `run`, `job`, `worktree`,
`provider`, `work_order`, `continuation_grant`) — Rust allow-list and SQL
`CHECK` agree — not the four the previous revision listed. Corrected the
storage layout figure **68 → 88**
(`crates/codegg-core/src/storage/mod.rs:STORAGE_LAYOUT_VERSION`). Corrected
the attribution writer: `record_origin_with_decision` is a `CoreDaemon`
method that writes through `OriginAttributionStore::record`, not a method on
the store itself. Confirmed v53 creates `origin_attribution` additively with
`PRIMARY KEY (scope_kind, scope_id)` (first-write-wins), v78 extends the scope
`CHECK` with `continuation_grant`, and v81 creates
`user_prompt_queue_owner`.

**Verified accurate, unchanged.** The denial codes
(`authorization_denied`, `authorization_scope_required`,
`authorization_scope_ambiguous`, `authorization_principal_inactive`,
`authorization_unavailable`) match `AuthorizationError::code`; the
`denial_as_not_found` shape, `visible_projects`,
`filter_projects_for_principal`, `narrow_authority`,
`authorize_child_delegation`, `authorize_provider_use`,
`team_capabilities_to_projection`, `bounded_resolver_for_principal`,
`canonical_observe_access_for_project`, `effective_chat_access`,
`route_disposition_table`, `authorize_control_response`,
`authorize_control_response_for_turn`, `RemoteTargetPolicy`,
`ControllerScope::QueueMutation`/`QueueAdoption`, and
`AuthMethod::QueueDelivery`/`TransportClass::DaemonDelivery` all exist at
the cited modules. Confirmed `user_prompt_queue_list` and
`human_shell_promotions_get` are both in `UNINSTRUMENTED_OPERATIONS`, and
that all seven `user_prompt_queue_*` mutating operations (including
`send_now`) map to `prompt_submit` in `INSTRUMENTED_OPERATIONS`.

**Gaps filled.** Added the `session_launch` / managed-checkout split
(`authorize_launch_checkout` under the synthetic `worktree.create`
operation), the `node_telemetry_read` operation's `node.target` gate, the
`audit_provenance` bridge from an enforced decision to the audit store, the
eight attribution scope kinds, and the `send_now` divergence from the six
owner-gated queue mutations.


Verified 2026-10-21 against `crates/codegg-core/src/authorization/policy.rs`
after provider reasoning control M002 added three operations. Re-extracted
every operation-name literal from the `operation_descriptor` body and
confirmed an exact set-diff against the doc table in both directions — 258
source names, 258 distinct doc rows, zero additions and zero removals.
Corrected the prose count "228 native operations" → 258. Four rows had
drifted and were added: `document_create` and `document_delete`
(`direct_project` / `file.modify`), `node_telemetry_read` (`opaque` /
`node.target`), and `user_prompt_queue_send_now` (`via_session` /
`agent.invoke`). The three M002 rows are `reasoning_preference_get`,
`reasoning_preference_set`, and `reasoning_capabilities`, all `global` /
`none`: the principal is derived from transport authority, the payload
carries no identity field, and the capability advertisement is a static
daemon-owned read.

Verified 2026-10-06 against `crates/codegg-core/src/authorization/policy.rs`
(`operation_descriptor`, `:101`-`:1243`), `crates/codegg-protocol/src/core.rs`,
and `crates/codegg-core/src/session/schema.rs`. Rebuilt the
operation-capability matrix to the current 226 operations: extracted every
operation-name literal from the `operation_descriptor` body (both the
single-line `OperationDescriptor::new("name", …)` arms and the multi-line
form) and confirmed an exact set-diff against the doc table in both
directions — 226 doc rows, 226 source names, zero additions and zero
removals. Corrected the prose count "188 native operations" → 226. Corrected
the stale collaboration group size: M001 contributes twelve `chat_*`
operations (the source section at `policy.rs:857`-`:923`), not fourteen, and
only `chat_capabilities` is global rather than `project.chat`; confirmed M003's
three `chat_action_*` rows on the same gate (`policy.rs:924`) and M002's four
chat-policy administration rows on `member.manage` (`policy.rs:947`).
Confirmed work orders M001 is seventeen `work_order_*` rows
(`policy.rs:1099`-`:1192`), with `work_plan_*` and
`work_order_bind_repository` on the same `session.create`/`session.read`
gates, and M005's four `work_order_trigger_*` rows (`policy.rs:1193`).
Corrected `origin_attribution`: introduced by migration v53 while the catalog
is at storage layout 68. Verified accurate: the twelve M001 chat rows, the
four chat-policy rows, the seventeen work-order rows and the
`work_plan_*`/`work_order_bind_repository` rows, each cross-checked against
the `ScopeKind`/`Capability` arguments of its `OperationDescriptor::new`
call, plus the 226-row table structure.

Re-verified 2026-10-25 against
`crates/codegg-core/src/authorization/policy.rs`: the `operation_descriptor`
arms were re-counted (**264** distinct operation names) and the
`CoreRequest` variants were re-counted (**270**: 244 struct-bodied + 26
unit) by enumerating the declarations rather than by copying a figure. The
two figures this document previously published — 266 variants and 260
operations — were stale, and the matrix's own `command_catalog` and
`command_run` rows were missing.
