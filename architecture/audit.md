# Audit Foundation and Instrumentation (Identity M004/M005)

Identity, authorization, and audit M004. The coordinator owns an
append-only structural audit record/store with typed attribution,
bounded redacted metadata, deterministic ordering/idempotency,
authorized bounded query/pagination/filter/export, and
content-retention separation. M005 (instrumentation) consumes this
store; this document owns the store contract plus the M005 coverage
contract (action/owner matrix, correlation/causation, bounded
best-effort emission, redaction, backpressure, and operator reads).

## Ownership

- Coordinator (daemon) is the single sequence authority. Leaf/node
  sequencing is out of scope for this milestone (single-host SQLite
  deployment); future distributed work assigns the global deployment
  sequence at the coordinator while leaves keep node-local source
  sequences with idempotent at-least-once acceptance.
- Canonical implementation: `crates/codegg-core/src/audit.rs`
  (`AuditStore`, `AuditEventBuilder`, `AuditWriter`).
- Storage: introduced by migration v54 (`migrate_v54`,
  `crates/codegg-core/src/session/schema.rs`), which creates
  `audit_event` and `audit_body`. The catalog is now at storage
  layout 87; v54 remains the audit origin.
- Protocol: `AuditQueryRequestDto`, `AuditExportRequestDto`,
  `AuditEventDto`, `AuditCapabilitiesDto` plus
  `CoreRequest::AuditQuery/AuditExport/AuditCapabilities` and
  `CoreResponse::AuditPage/AuditExport/AuditCapabilities` in
  `crates/codegg-protocol/src/core.rs`.
- Authorization: `audit_query`/`audit_export` are `DirectProject` +
  `audit.read` in `operation_descriptor`; `audit_capabilities` is
  global. Daemon dispatch in `src/core/daemon.rs` runs through the
  standard M003 gate before touching the store.

## Schema

`audit_event` (append-only; no `UPDATE`/`DELETE` path in production):

- `seq INTEGER PRIMARY KEY AUTOINCREMENT` — coordinator sequence,
  restart-safe via `sqlite_sequence`, unique under concurrency.
- `event_id TEXT UNIQUE` — idempotency key (`AuditEventId`);
  retransmission returns the stored row, never a second sequence.
- `action`, `visibility`, `actor_principal/kind`,
  `auth_method`, `transport_class`, `policy`, `decision_id`,
  `correlation_id`, `causation_parent`.
- Correlation locators: `project_id`, `session_id`, `turn_id`,
  `run_id`, `job_id`, `worktree_id`, `provider_connection_id`.
- `metadata_json` + `metadata_digest` (SHA-256 over sorted
  `key=value` lines), `content_digest` (SHA-256 of the body),
  `body_ref`, `body_expires_at`, `time_created`.
- Indexes on `(project_id, seq)`, `(actor_principal, seq)`,
  `(action, seq)`, `decision_id`.

`audit_body` (separate retention):

- `body_ref PRIMARY KEY`, `event_id`, `content_digest`,
  `body BLOB`, `byte_length`, `expires_at`, `time_created`.
- Indexes on `event_id` and `expires_at`.

## Action and visibility taxonomy

Known actions (`AuditAction::ALL`, 31): `authentication`,
`authorization_decision`, `membership_change`, `node_enrollment`,
`session_create`, `session_attach`, `prompt_submit`,
`provider_select`, `model_select`, `agent_delegate`,
`permission_decision`, `tool_invoke`, `command_execute`,
`file_mutate`, `git_operation`, `worktree_lifecycle`, `job_submit`,
`job_cancel`, `job_complete`, `remote_execute`,
`chat_triggered_action`, `config_change`, `asset_refresh`,
`audit_export`, `audit_query`, `work_order_lifecycle`,
`human_shell_run`, `checkout_writer_refusal`, `process_denial`,
`scratch_reclaim`, `session_compact`.

Writers use strict parsing (`AuditAction::parse_known` — unknown actions
fail closed at build time with `audit_unknown_action`). Readers use
lenient parsing (`AuditAction::parse_lenient`): unknown stored actions
degrade to `Unknown` and unknown filters degrade to empty pages — never
to an
error that leaks existence. `Unknown` is that reader-side degradation
marker, not a known action: it is deliberately **not** in `AuditAction::ALL`.

Visibility (`AuditVisibility`): `project`, `session_participants`,
`actor_only`, `administrators`. The default is `project`.

## Attribution (caller cannot rewrite)

`AuditEventBuilder::new(action, principal, provenance)`
(`crates/codegg-core/src/audit.rs`) copies the transport-bound
`AuthenticatedPrincipal` plus the captured M003
`AuditDecisionProvenance` (the decision linkage copied from the
`AuthorizationDecision` that allowed the operation). There are no
setters for actor, decision, policy, or sequence. Correlation defaults
to the decision's correlation id. This preserves the M003 invariant:
request payloads supply locators, never authority.

The bridge from an enforced decision to that provenance is
`codegg_core::authorization::audit_provenance`, which copies the
decision id, correlation id, policy, and project id off the
`AuthorizationDecision` the gate just returned. See
`architecture/authorization.md` ("Audit bridge").

## Bounded redacted metadata

- At most 16 entries; keys 1–64 bytes matching
  `[a-z0-9][a-z0-9_.-]*`; values 0–512 bytes; 4096 bytes total.
  The bounds are named constants in `crates/codegg-core/src/audit.rs`
  (`MAX_METADATA_ENTRIES`, `MAX_METADATA_KEY_LENGTH`,
  `MAX_METADATA_VALUE_LENGTH`, `MAX_METADATA_TOTAL_BYTES`,
  `MAX_BODY_BYTES`).
- Keys containing secret-bearing substrings are rejected via
  `SECRET_KEY_SUBSTRINGS` (`crates/codegg-core/src/audit.rs`, 14 entries):
  `password`, `passwd`, `secret`, `token`, `api_key`, `apikey`, `bearer`,
  `credential`, `private_key`, `privatekey`, `cookie`, `authorization`,
  `session_key`, `client_secret`.
- Values are scanned separately by `SECRET_VALUE_SUBSTRINGS`
  (`crates/codegg-core/src/audit.rs`, 16 entries): `password`, `passwd`,
  `secret`, `bearer `,
  `private_key`, `-----begin`, `sk-live`, `sk-test`, `ghp_`, `gho_`,
  `github_token`, `akia`, `aws_secret`, `client_secret`, `api_key=`,
  `token=`.
- Values scanning as credential text (`-----BEGIN`, `ghp_`,
  `sk-live`, `AKIA`, `aws_secret`, `password`, `token=`, …) are
  rejected, as are bodies that scan as credential text.
- Rejection surfaces `audit_secret_detected` before any write; the
  secret never reaches storage or export. Metadata carries structural
  IDs, digests, and bounded labels — never prompts, file content,
  tool output, or credentials.
- `AuditError::SecretDetected` carries the rejected **field name**, never
  the rejected value: keys are structural identifiers, so naming one
  leaks nothing. A guard whose failure names neither the key nor the field
  makes every hit undiagnosable — a live daemon was losing audit appends
  with `audit metadata carries secret-bearing material (key or value
  rejected)` and nothing else, which is a log line that cannot be acted on.
  Name the field; never log the value.

## Content digest and retention separation

Bodies are opaque bytes (max 64 KiB) referenced by SHA-256 digest.
`expire_bodies(now_ms)` deletes `audit_body` rows at or before the
cutoff and reports the count; structural rows, metadata, and digests
are preserved. Operators expire content on their own schedule without
losing attributable structure.

## Query, pagination, filter, export

- `AuditQueryFilter { project_id, action, principal, from_seq, limit }`.
  Query limits clamp to 1–100 (default 50); export envelopes clamp to
  200 events.
- Pages order by `seq ASC` with cursor pagination (`next_cursor`,
  `truncated`). Filters are conjunctive; unknown action/principal
  filters return empty pages.
- `export_digest` (`crates/codegg-core/src/audit.rs`) is SHA-256
  over the canonical per-event line
  `<seq LE bytes>|event_id|action|actor_principal|decision_id|metadata_digest|content_digest`
  (pipe-separated, newline-terminated; absent `content_digest` is fed
  as `-`). Reordering or tampering changes the digest.
- Authorization: team principals MUST scope reads to one project and
  hold `audit.read` there (`Maintainer`/`Owner` by default;
  `Viewer`/`Contributor` are denied). `LocalOwner` broad policy may
  query across projects. Unscoped team queries fail closed with
  `authorization_denied`. Single-project denials carry no existence
  signal beyond the operation/capability names the caller supplied.
- Capability negotiation: `AuditCapabilities` reports all six
  `AuditCapabilitiesDto` fields (`crates/codegg-protocol/src/core.rs`):
  `supported`, `max_query_limit`, `max_export_events`,
  `max_metadata_entries`, `max_metadata_total_bytes`,
  `max_body_bytes`. Clients MUST clamp to the numeric bounds before
  sending.

## Failure, backpressure, observability

- `AuditStore::append` runs in one transactional statement with the
  pool's busy timeout; it never blocks forever and never fabricates
  success — storage errors surface as typed `AuditError`.
- `AuditWriter` bounds in-flight appends with a semaphore (default
  32) and a per-write timeout (default 2000 ms).
  `try_append` fails fast with `audit_backpressure` when saturated;
  `append` bounds permit acquisition and the write with the same
  timeout (`audit_write_timeout`).
- `AuditWriterMetrics { appended, duplicates, failed,
  dropped_backpressure, timeouts, queue_depth }` exposes the failure
  and pressure surface. Both failure policies (`FailClosed`,
  `FailVisible`) report the error to the caller; neither invents an
  appended event.
- Attribution writes in the daemon remain best-effort (warn); audit
  appends themselves are explicit and their outcome is always visible
  to the caller.

## Security review

- Fail-closed reads; privacy-preserving denials; no secret material in
  metadata, bodies that scan as secrets, digests (SHA-256 only), or
  error messages.
- `codegg-core` boundary guard passes (no UI/server/plugin/auth
  imports); `scripts/check_audit_invariants.py` pins the migration,
  the no-`UPDATE`/`DELETE` rule for structural rows, the bounds and
  deny-list, the authorized read path, and this document.
- Existing logs/traces are not backfilled as authoritative audit.
  Unknown event actions/metadata degrade safely in readers.

## Operator runbook

- After upgrading, the daemon migrates the catalog to the current
  layout v87 on next start; the audit tables entered at v54
  (additive; restart-safe; no backfill).
- Grant `Maintainer` or `Owner` to team members who need audit reads;
  `Viewer`/`Contributor` cannot query or export.
- Query with bounded pages (`limit` ≤ 100, resume via `next_cursor`);
  export bounded envelopes (≤ 200 events) and verify `digest` with
  `export_digest` over the received order.
- Expire bodies with `expire_bodies(now_ms)`; structural events and
  digests survive. Bodies are never required for attribution.
- Monitor `AuditWriterMetrics`: rising `dropped_backpressure` or
  `timeouts` means the writer is saturated — shed load or raise
  `max_inflight` deliberately; do not retry blindly with fresh event
  ids (reuse the id for idempotent retry).

## Instrumentation coverage (M005 closed; M004 qualification current)

The required Phase-11 event-coverage matrix lives in
`crates/codegg-core/src/audit_instrumentation.rs`
(`REQUIRED_AUDIT_COVERAGE`, one row per `AuditAction::ALL`). Each row
names the canonical owner (never a duplicate wrapper), the trusted
actor source, the authorization scope, the representative decision
operation, the allowed structural metadata keys, the causation linkage,
and whether the action is live in this milestone.

Coverage has four distinct categories (M004):

- daemon request operation mappings (`INSTRUMENTED_OPERATIONS`): the
  control-plane seam emits these live after the M003 gate. The mapping list
  also includes names that are not `CoreRequest` operation names and therefore
  have no `operation_descriptor` row: `provider_connection_use` (the
  synthetic provider-scope decision from `authorize_provider_use`) and
  `user_prompt_queue_deliver` (the daemon-internal queue delivery).
  `scripts/check_audit_coverage.py` fails closed if an operation is classified
  in neither list;
- executor-owned live hooks (`EXECUTOR_LIVE_AUDIT_HOOKS`):
  `command_execute` at the canonical tool dispatch, `git_operation` at
  `GitMutationExecutor`, `job_complete` at the scheduler terminal
  transition — each with executable owner evidence, never satisfied by a
  daemon operation row or by listing the name in
  `UNINSTRUMENTED_OPERATIONS`;
- intentionally future/distributed actions
  (`FUTURE_DISTRIBUTED_AUDIT_ACTIONS`): `node_enrollment`,
  `remote_execute` — builders landed, no live single-host emission;
- intentionally content-free/high-volume domains
  (`UNINSTRUMENTED_OPERATIONS`): bounded
  reads/listings plus the ten `interactive_process_*` daemon
  operations, whose live evidence is the
  interactive `command_execute` hook below rather than a daemon mapping.
  `lsp_control` is an inner `CommandExecute` effect: the command is audited
  as its canonical `Run`, while the inner authorization denial uses the
  standard authorization-decision event. No second success event is emitted.
  Human-shell promotion stage emits the structural `prompt_submit` action
  with only the promotion ID and bounded byte count; recovery listing is a
  content read and remains intentionally uninstrumented.
  Document capability/read calls are also bounded content reads; document
  change/save/reload use the `file_mutate` daemon mapping and exclude text.
  The M006-F `document_create` and `document_delete` operations map to
  `file_mutate` for the same reason: both materialize or remove bytes, and
  neither carries document text into the event. Create is additionally never
  destructive (an existing target is refused) and delete never removes a live
  attachment, but both are recorded so the audit trail shows who added or
  removed a file.

  The same three operations also carry `DocumentScope`. Under
  `DocumentScope::GlobalAgent` they write the user-level agent directory
  instead of a workspace — **shared** state whose blast radius is every
  project on the machine rather than one. The action mapping deliberately
  stays `file_mutate` rather than growing a new action, because the
  structural fact (bytes moved outside the daemon's session-scoped view)
  is unchanged; the scope is what an operator will need to *discriminate* by
  once one daemon serves many agents. `DocumentScope` therefore travels on the
  request and on every `DocumentSnapshotDto` rather than being inferred at the
  seam: the audit record, the authorization check, and the TUI all read the
  same field, and none of them can be right about a global write while
  another believes it was a workspace write.

Live daemon seam (`src/core/daemon.rs`):

- `emit_audit_for_authorized` (`src/core/daemon.rs`) runs after the
  M003 gate and before any side effect for every
  `operation_to_audit_action` mapping (the `instr::operation_to_audit_action`
  lookup at the top of the same function) **except** the creation and
  audit-read operations that mint their identity or count in the
  handler. Those skip the pre-side-effect emit and are recorded
  post-creation/post-mutation with their durable ids and revisions:
  `SessionCreate`, `ProjectDelete`, `ProjectUpdate`, `ProjectArchive`,
  `ProjectRestore`, `JobSubmit`, `ChatActionSubmit`,
  `HumanShellRunCreate`, `ContinuationGrantCreate`, `AuditQuery`, and
  `AuditExport`. Three further guards skip the pre-emit by family:
  `is_work_order_mutation`, `is_team_mutation`, and
  `is_control_mutation`.
- `emit_audit_for_denial` (`src/core/daemon.rs`) emits one terminal
  `authorization_decision`
  event with the operation/capability the caller supplied and the
  denial reason. Direct project locators are preserved so
  project-scoped denials stay queryable by the project owner through
  the `audit.read` gate; unresolvable scopes stay `None` and never
  leak existence through the page itself.
- Post-creation emits: session creation (`SessionCreate`,
  `SessionImportData`, `SessionCreateFromTemplate`) with the durable
  session id; job submission with the durable job/session/turn linkage;
  provider selection with connection/model; audit query/export with
  the returned count (post-read so envelopes never contain their own
  event).
- All emits are best-effort and bounded: one 500 ms per-write timeout,
  no unbounded queue, never fail the operation. Outcomes are visible
  via `audit_instrumentation::emit_counters_snapshot`
  (`appended`/`failed`/`dropped_no_pool`) plus warn logs. High-volume
  reads/listings stay explicitly uninstrumented
  (`UNINSTRUMENTED_OPERATIONS`); the coverage guard pins that list so
  a new privileged operation cannot hide there.

Correlation and causation:

- Every event carries the gate-copied `decision_id` plus a
  `correlation_id` defaulting to the M003 decision correlation.
  Children preserve the parent correlation and point
  `causation_parent` at the parent `event_id`, so
  prompt -> root run -> child delegate -> tool/job -> Git/worktree
  chains reconstruct with one ordered project query.
- Retries reuse `deterministic_event_id(decision, action, correlation,
  scope)` so replays return the stored event instead of assigning a
  second sequence number.
- Builders accept only structural locators, SHA-256 digests, bounded
  labels, and outcome enums. Prompt/file/tool output bodies are never
  accepted; paths/argv/refs are digested. The underlying builder still
  rejects secret-bearing keys/values/bodies with
  `audit_secret_detected` before any write.

Explicit gaps (builders landed, no live single-host emission by design):

- `node_enrollment`, `remote_execute` — future node protocol
  (`FUTURE_DISTRIBUTED_AUDIT_ACTIONS`, `live_mapped: false`).

Live executors (M004 qualification current):

- `command_execute` is live at the canonical tool dispatch owners
  (bash/terminal/test plus interactive create) through the M001 seam.
  No daemon operation mapping exists by design; the guard requires the
  declarative executor-hook table plus owner pins.
- `git_operation` is live at `GitMutationExecutor` (typed, network, and
  recovery transitions plus raw paths) through the M001 seam. No daemon
  operation mapping exists by design.
- `job_complete` is live at the durable scheduler terminal attempt
  transition (`persist_completion` for executor
  success/failure/cancelled/timed_out/interrupted, `mark_unschedulable`
  for validation failure, queued `request_cancel` for pre-admission
  cancel) through the M001 seam (`src/scheduler/job_complete_audit.rs`).
  Attribution is resolved from the durable `OriginAttribution` row
  (scope `job`) with explicit `legacy-local` fallback; one deterministic
  event id per attempt/outcome dedupes replays; `job_retry` remains the
  retry-request event, not a surrogate completion. Guard:
  `check_m003_scheduler_job_complete_present` plus the M004
  executor-table checks; matrix:
  `tests/core_daemon/identity_m003_scheduler_job_complete.inc` plus the M004
  trajectory `tests/core_daemon/identity_live_execution_audit.inc`.

Interactive-process create treatment: the `interactive_process_*`
daemon operations stay explicitly uninstrumented (`Global` execution
surface, per-process attachment-registry authority). Their live audit
evidence is one structural `command_execute` event (family
`interactive`, argv digest only) emitted on successful create through
the daemon-built transport-bound hook
(`CoreDaemon::interactive_audit_hook`). Terminal input, cwd, and env
overrides never enter audit metadata; attach/detach/input/resize/list/
resume/terminate/remove emit nothing.

Live in M003: `chat_triggered_action` is emitted by the daemon
collaboration owner for every authorized structured chat action
(message -> decision -> action -> job; structural locators only).

Live in work orders M001: `work_order_lifecycle` is emitted by the
daemon work-order owner for every authorized work-order and lane
mutation (project -> work order; decision id plus durable revision;
identity and state only — never prompt bodies, secrets, or
reasoning). Creation and mutation operations that mint or change
durable identity skip the pre-side-effect emit and are recorded
post-mutation with their durable ids; retried (duplicate) submissions
emit nothing new.

## Trusted execution audit seam (M001)

One cloneable bounded emission service plus one trusted context carry
audit attribution to canonical execution owners without fabricating
identity or giving ToolBroker/Git/scheduler direct store ownership.

- `codegg-core::audit_instrumentation::ExecutionAuditEmitter` owns the
  bounded append timeout (`EXECUTION_AUDIT_EMIT_TIMEOUT`, 500 ms), the
  existing emit counters/warn behavior, no separate queue/store/
  schema, and no authorization decisions. `CoreDaemon::audit_emitter`
  builds it from the same pool/store policy as
  `CoreDaemon::append_audit_event`, which now delegates to it so family
  handlers and injected owners share one policy.
- `codegg-core::audit_instrumentation::TrustedExecutionAuditContext`
  carries only the cloned transport-bound `AuthenticatedPrincipal`,
  the gate-copied `AuditDecisionProvenance`, and the
  `AuditChainContext` locators. No command/body/secret content. No
  `serde` impls, so request DTOs, tool inputs, and model outputs cannot
  supply it over the wire.
- `CoreDaemon::execution_audit_context` copies the admitted
  authority/decision/chain at the admission boundary. The value may
  travel through `BrokerInvocationContext`/`ToolExecutionContext`
  (`execution_audit: Option<...>`) and scheduler/Git composition
  (`GitMutationExecutor::with_execution_audit/with_audit_emitter`,
  `JobScheduler::set_audit_emitter`), but it is constructed only from
  trusted daemon-owned state — never from `principal_ref`, tool input,
  model output, or a grant string.
- `ToolBroker::execute_with_retry` preserves the supplied context into
  `ToolExecutionContext` via `apply_execution_audit`, projecting the
  trusted origin strings without synthesis. Legacy/local callers pass
  `None` and use `TrustedExecutionAuditContext::legacy_local` (explicit
  `legacy-local` decision with `LocalOwner` binding) when they need
  emission, never an invented human identity.
- M001 emits no new `command_execute`/`git_operation`/`job_complete`
  events; M002/M003 consume this seam. Seam tests pin principal
  preservation, correlation, no-secret shape, timeout/failure counters,
  and single-store policy.

## Live execution hooks (M002)

`command_execute` and `git_operation` are emitted live at the
canonical execution owners through the M001 seam
(`src/live_execution_audit.rs`, `src/git_mutations.rs`).

- Ownership per family — one real dispatch emits at most one event,
  and the broker itself never emits. `command_family_for_tool` is the
  single ownership matrix: `bash` → `shell`, `terminal` → `process`,
  `test` → `test`; every other tool (reads, chat, artifacts, `git`)
  maps to no event. The Git route inside bash stays silent because
  `GitMutationExecutor` owns that single `git_operation` event, so
  native and bash-routed mutations converge on one audit event.
- Shell/test/process emission: `BashTool`, `TerminalTool`, and
  `TestTool` emit from their structured-execution path only when the
  broker threaded BOTH the trusted context and the shared emitter
  (`ToolExecutionContext::live_audit_hook`); legacy direct calls stay
  silent. Success/failure come from the terminal exit status;
  spawned-then-timed-out dispatches emit `timeout`; pre-dispatch
  denials and errors emit nothing (the denial is audited as
  `authorization_decision` elsewhere). Retries share the broker
  `invocation_key` in the idempotency scope, so a replayed terminal
  outcome reuses the deterministic event id while distinct
  invocations and distinct outcomes scope separately.
- Interactive create: `InteractiveProcessProtocol::create` emits one
  `command_execute` (family `interactive`) on successful dispatch
  using the daemon-built transport-bound hook
  (`CoreDaemon::interactive_audit_hook`: registry-bound principal,
  daemon-asserted `interactive_transport` provenance — this path
  predates the M003 gate, so no gate decision exists to copy —
  correlation bound to the requesting envelope). The digest covers
  the argv only; terminal input, cwd, and env overrides never enter
  audit metadata. Attach/detach/input/resize/list/resume/terminate/
  remove emit nothing. Scope binds the fresh process handle: every
  spawn is a distinct real execution.
- Git mutations: `GitMutationExecutor::emit_git_operation` runs at the
  end of `execute` (typed mutations, network `fetch`/`pull`/`push`,
  remote/config, and recovery transitions via `run_recovery`, which
  funnels through `execute`) and in `run_raw_mutation` (unparsed
  variants like `git add -A`). Labels are bounded
  (`stage`/`commit`/`branch_create`/`merge`/`rebase`/`push`/`pull`/
  `fetch`/`recover_*`/…; read-only operations map to no event).
  `git.ref_digest` covers target refs, remote NAMES, and refspecs
  only — remote URLs (credential-bearing or not), commit messages,
  path lists, and subprocess output never enter even the digest
  preimage (defense-in-depth URL scrub before hashing). The outcome
  is the terminal `MutationOutcome` label
  (`completed`/`no-op`/`fast-forward`/`conflict`/`rejected`); spawn
  and timeout errors emit nothing rather than a fabricated outcome.
  The idempotency scope binds op, ref digest, outcome, and post-state
  snapshot, so replays of one committed transition dedupe while
  distinct real transitions stay distinct.
- The tool raw-subcommand fallback (`GitTool` untyped mutations)
  owns its single event with the sanitized subcommand token
  (`unknown` for non-token input) and the empty ref digest.
- `scripts/check_audit_coverage.py` pins every hook site
  (`check_m002_live_execution_hooks_present`); the regression matrix
  lives in `tests/core_daemon/identity_m002_live_audit_hooks.inc`. Full
  live-vs-builder guard tightening (event samples,
  duplicate/secret negatives across trajectories) is closed in M004
  (see below).

### Authorization and obtained-route metadata (command-authorization M003)

Agent Bash `command_execute` events may additionally record the accepted
permission receipt ID/source/revision, requested sandbox profile, bounded
risk level, exact route label, and the managed process service's obtained
filesystem outcome. Completed raw-shell launches also record the exit code,
whether bounded output was truncated, whether cleanup diagnostics were clean,
and the helper identity when the helper ran. The network field remains
`unrestricted` for the current shell backends. The event still stores only a
digest for command/argv content; it never stores command text, script source,
raw argv, or output. A timed-out process records that its enforcement outcome
was not returned rather than claiming a backend result. These are structural
metadata on the existing event action; no new audit action or transcript is
introduced. The record identifies the dispatched route and helper result; it
does not trace every nested syscall or prove every downstream effect.

## Scheduler terminal hook (M003)

`job_complete` is emitted live at the durable scheduler terminal
attempt transition through the M001 seam
(`src/scheduler/job_complete_audit.rs`, `src/scheduler/scheduler.rs`).

- Ownership — the canonical terminal transition persists first, then
  emits: executor completions via `persist_completion`
  (success/failure/cancelled/timed_out/interrupted), validation
  rejections via `mark_unschedulable` (bounded `failure`), and queued
  pre-admission cancels via `request_cancel` (bounded `cancelled`).
  TUI polling, projection/event observers, retry requests, and
  completion consumers never emit.
- Attribution — resolved from the durable `OriginAttribution` row
  (scope `job`, first-write-wins) and rebuilt losslessly via
  `AuthenticatedPrincipal::reconstructed` plus the gate-copied decision
  linkage; legacy rows without attribution use explicit
  `legacy-local`/`LocalOwner`, never a fabricated team principal.
- Correlation — project/session/turn/run/job locators from the
  durably-accepted `JobRecord` where available; metadata carries ids,
  bounded outcome/state labels, and `decision.outcome = allow` only.
  No payload, tool output, command text, or secret material.
- Idempotency — one terminal transition scopes one deterministic event
  id (`attempt:outcome`, or `job:cancelled` for pre-admission cancel);
  the failed prior attempt and its retry successor stay distinct while
  replays reuse the stored row. `job_retry` remains the retry-request
  event, not a surrogate completion.
- Failure policy — shared bounded emitter: timeouts/failures increment
  counters with a warn and never fail terminalization.
- `scripts/check_audit_coverage.py` pins the hook
  (`check_m003_scheduler_job_complete_present`); the regression matrix
  lives in `tests/core_daemon/identity_m003_scheduler_job_complete.inc`.

## Live execution qualification and coverage guard (M004)

M004 closes the original M005 low single-host live-hook findings. The
three corrected actions are live with executable evidence; distributed
`node_enrollment`/`remote_execute` remain the only future actions.

- Declarative executor-hook table:
  `codegg-core::audit_instrumentation::EXECUTOR_LIVE_AUDIT_HOOKS`
  (exactly `command_execute`, `git_operation`, `job_complete` with
  `executor:*` owners and `live_mapped: true`) plus
  `FUTURE_DISTRIBUTED_AUDIT_ACTIONS` (exactly `node_enrollment`,
  `remote_execute` with `live_mapped: false`). Core unit tests pin the
  four-category distinction and reject `UNINSTRUMENTED_OPERATIONS`
  evasion.
- Declarative daemon-hook table:
  `codegg-core::audit_instrumentation::DAEMON_LIVE_AUDIT_HOOKS` holds
  exactly two entries — `checkout_writer_refusal` (owner
  `daemon:checkout_mediation`, emit `emit_checkout_writer_refusal`) and
  `process_denial` (owner `tool:process_admission`, emit
  `emit_process_denial`). Both are refusals, so neither has a daemon
  operation mapping; the guard
  `check_daemon_hook_table_is_authoritative` fails closed if the table
  or an owner moves.
- Declarative owner pins: `src/executor_audit_hooks.rs`
  (`EXECUTOR_HOOK_OWNER_PINS`) names every canonical emit owner file
  and symbol. The guard parses this table (not ad-hoc call text) and
  fails closed if an owner moves; Rust tests pin the table against the
  core executor table. Guard:
  `check_executor_hook_table_is_authoritative` +
  `check_m004_executor_owner_pins_present` (plus `--self-test`);
  matrix: `tests/core_daemon/identity_live_execution_audit.inc`
  (`executor_hook_table_is_authoritative_and_fail_closed`).
- Deterministic single-host trajectory
  (`single_host_trajectory_is_ordered_correlated_and_secret_free`):
  Owner turn/job → ToolBroker bash → Git stage → interactive create →
  scheduler terminal success → Owner audit query. Asserts ordered
  `command_execute`/`git_operation`/`command_execute(interactive)`/
  `job_complete` rows on one correlation with trusted actor, decision
  ids, project/session/turn/run/job linkage where available
  (workspace-scoped job terminals carry no project by design),
  structural-only metadata/bodies, and no duplicates after
  replay/restart. Owner project query returns the three project rows;
  the job terminal joins the same correlation via the store chain.
- Negatives (`credential_git_url_secret_command_and_terminal_input_stay_structural`,
  `unauthorized_project_actor_is_denied_without_execution_leak`):
  viewer query denied, credential-bearing Git URL emits without URL
  material, secret-looking command emits digest only, terminal input
  never enters audit, and no secret leaks through error strings.

## Verification

`scripts/check_audit_coverage.py` parses the canonical authorization
descriptor source (`crates/codegg-core/src/authorization/policy.rs`,
`operation_descriptor`) — never the historical `authorization.rs`
location — and fails closed with a non-empty inventory check if the
table moves. `crates/codegg-core/src/audit_instrumentation.rs`
(`INSTRUMENTED_OPERATIONS` / `UNINSTRUMENTED_OPERATIONS`) must classify
every canonical operation; the guard pins that list so a new privileged
operation cannot hide as uninstrumented.

```bash
cargo test -p codegg-core audit
cargo test --test core_daemon -- identity_m004_audit_foundation
cargo test --test core_daemon -- identity_m005_audit_instrumentation
cargo test --test core_daemon -- identity_m002_live_audit_hooks -- --test-threads=1
cargo test --test core_daemon -- identity_m003_scheduler_job_complete -- --test-threads=1
cargo test --test core_daemon -- identity_live_execution_audit -- --test-threads=1
cargo test --test core_daemon -- storage_migrations
python3 scripts/check_audit_invariants.py --verbose
python3 scripts/check_audit_coverage.py --verbose
python3 scripts/check_audit_coverage.py --self-test
python3 scripts/check_authorization_matrix.py --verbose
python3 scripts/check_project_catalog_invariants.py --verbose
bash scripts/check-core-boundary.sh
cargo fmt --all -- --check
scripts/verify.sh quick
```

## Source verification

**2026-12-16 re-verification (Work Order 2, plan 004).** Embedded Eggpass
provider OAuth adds three daemon operations — `provider_oauth_begin`,
`provider_oauth_status`, and `provider_oauth_cancel` — and all three are
**uninstrumented**: they manage a secret-free in-memory flow lifecycle in the
daemon, their snapshots carry no secrets, and authorization denials are audited
upstream by the canonical authorization path. They are listed in
`UNINSTRUMENTED_OPERATIONS` in
`crates/codegg-core/src/audit_instrumentation.rs`. Re-measured with the
guard's own parser: `INSTRUMENTED_OPERATIONS` holds **122** entries (120 real
operations plus the two synthetic names `provider_connection_use` and
`user_prompt_queue_deliver`), `UNINSTRUMENTED_OPERATIONS` holds **177**,
the two lists have zero overlap and together cover every one of the **295**
operations discovered in `authorization/policy.rs`, and
`REQUIRED_AUDIT_COVERAGE` holds **31** rows — one per `AuditAction::ALL`.
`python3 scripts/check_audit_coverage.py --verbose` and `--self-test`
verified the classification.

**2026-12-10 re-verification (S002 WP-D).** Confirmed the project trust
classification in `crates/codegg-core/src/audit_instrumentation.rs`: the durable
`project_agent_trust_record` mutation maps to `config_change`, while the
metadata-only `project_agent_trust_read` is explicitly uninstrumented. Any
authorization denial remains covered by the canonical authorization audit
path. `python3 scripts/check_audit_coverage.py --verbose` verified the current
operation and audit-action classifications.

**2026-12-10 re-verification (C004 WP-C).** The connection import added one
daemon operation, `provider_connection_import`, and it is **instrumented**,
not uninstrumented: it rewrites the owner's global configuration file, so it
is a configuration mutation and it maps to the existing `config_change`
action through `INSTRUMENTED_OPERATIONS` in
`crates/codegg-core/src/audit_instrumentation.rs`. The daemon's
control-plane seam emits the row from the operation mapping alone, so no
handler change was needed. The classification was re-measured against the
same source: `INSTRUMENTED_OPERATIONS` holds **121** entries,
`UNINSTRUMENTED_OPERATIONS` holds **173**, the union covers all **290**
operations with zero overlap, and `REQUIRED_AUDIT_COVERAGE` still holds
exactly **31** rows — one per `AuditAction::ALL`. This historical measurement
superseded the previous published totals, which were stale at that point.

**2026-10-31 re-verification (C002, ADR-0060).** C002 added the
`session_compact` action and the `session_compact` operation mapping. The
action taxonomy above was re-measured against `AuditAction::ALL` in
`crates/codegg-core/src/audit.rs`: the canonical list holds **31** entries,
and the taxonomy section lists exactly those 31 names. The operation
classification was re-measured: `INSTRUMENTED_OPERATIONS` holds **119**
entries, `UNINSTRUMENTED_OPERATIONS` holds **164**, the union covers all
**283** operations with zero overlap, and `REQUIRED_AUDIT_COVERAGE` holds
exactly **31** rows — one per `AuditAction::ALL`.

The action is its own rather than a reuse of `prompt_submit`: no prompt was
submitted. The audited event is the **request** — a caller asked the daemon
to compact a session's context — and the compaction it causes is reported by
the daemon's own `CompactionTriggered`, not by an audit row. Its metadata is
bounded to two keys, `session.id` and `decision.outcome`: the request names
the session and nothing else, so no path, model, policy or turn identity
enters audit metadata.

The row is written by the **handler** that records the request, not by the
generic control-plane seam, because the catalog's `compact` command reaches
that handler without passing the seam. The seam skips this request, exactly
as it skips the creation operations that mint their identity in the handler.
One request leaves one row, on the direct route and on the command route
alike.

**2026-10-23 re-verification.** Re-measured the action taxonomy against
`AuditAction::ALL` in `crates/codegg-core/src/audit.rs`: the canonical
list holds **30** entries, and the taxonomy section above lists exactly
those 30 names. The two intermediate figures recorded in the dated
paragraphs below — "now 28" (2026-10-21) and "moved from 28 to 29"
(2026-10-20, C005) — are historical and each was correct **as of its own
date**; `checkout_writer_refusal` (C004) and `process_denial` (C005)
each added one, and the live count is 30. Read the taxonomy section, not
the dated notes, for the current number.

Re-measured the operation classification: `INSTRUMENTED_OPERATIONS`
holds **113** entries (111 real `CoreRequest` operations plus the two
synthetic names `provider_connection_use` and
`user_prompt_queue_deliver`) and `UNINSTRUMENTED_OPERATIONS` holds
**148**. The union covers all **259** operations with zero overlap, and
`REQUIRED_AUDIT_COVERAGE` holds exactly **30** rows — one per
`AuditAction::ALL`.

**Line references made robust.** Several line references in this
document had drifted past the ~5-line tolerance, so they were replaced
by symbol names (the file and symbol, not a line number):
`AuditEventBuilder::new`, `SECRET_KEY_SUBSTRINGS`,
`SECRET_VALUE_SUBSTRINGS`, and `export_digest` in
`crates/codegg-core/src/audit.rs`; `AuditCapabilitiesDto` in
`crates/codegg-protocol/src/core.rs`; `emit_audit_for_authorized`,
`emit_audit_for_denial`, and the `instr::operation_to_audit_action`
lookup in `src/core/daemon.rs`.

**Other corrections.** Corrected the storage layout figure **68 → 87**
in the Ownership and Operator-runbook sections. Corrected the
post-creation emit exception list, which had drifted: it now names
`SessionCreate`, `ProjectDelete`, `ProjectUpdate`, `ProjectArchive`,
`ProjectRestore`, `JobSubmit`, `ChatActionSubmit`,
`HumanShellRunCreate`, `ContinuationGrantCreate`, `AuditQuery`, and
`AuditExport`, plus the three family guards
(`is_work_order_mutation`, `is_team_mutation`,
`is_control_mutation`). Added the `DAEMON_LIVE_AUDIT_HOOKS` table (two
entries) and the `authorization::audit_provenance` bridge.

**Verified accurate, unchanged.** The `AuditAction::ALL` name list and
its count of 30; the schema shape of `audit_event`/`audit_body` and the
v54 origin; the metadata bounds (16 entries, keys 1–64 bytes matching
`[a-z0-9][a-z0-9_.-]*`, values 0–512 bytes, 4096 bytes total, 64 KiB
bodies, named as `MAX_METADATA_*`/`MAX_BODY_BYTES` constants); the
14-entry `SECRET_KEY_SUBSTRINGS` and 16-entry `SECRET_VALUE_SUBSTRINGS`
deny-lists; `AuditVisibility` (`project`, `session_participants`,
`actor_only`, `administrators`, default `project`); `AuditQueryFilter`
fields and the 1–100 query clamp (default 50) with the 200-event export
bound; `AuditWriterConfig` defaults (`max_inflight` 32,
`write_timeout_ms` 2000); `AuditWriterMetrics` fields; the `AuditWriter`
method surface (`new`, `store`, `metrics`, `try_append`, `append`) with
the `audit_backpressure` and `audit_write_timeout` wire codes and the
`audit_secret_detected` code; `AuditFailurePolicy::{FailClosed,
FailVisible}`; `expire_bodies(now_ms)`; `EXECUTION_AUDIT_EMIT_TIMEOUT`
at 500 ms; `emit_counters_snapshot`; the ten
`interactive_process_*` operations in `UNINSTRUMENTED_OPERATIONS`; and
`AuditEventBuilder::new`'s third parameter being the
`AuditDecisionProvenance` (`provenance`), not the decision itself.

The historical paragraphs below are left as they stood at their own
verification dates; the corrections above supersede them where they
disagree with the current tree.

Re-verified 2026-10-21 after M007 added `scratch_reclaim`. The action
taxonomy above was **stale**: it claimed 26 known actions and omitted
`human_shell_run`, which the code has carried since the human-shell
milestone. The list and its count are now 28, and both were re-measured
against `AuditAction::ALL` in `crates/codegg-core/src/audit.rs` rather than
copied forward. M007's new action is `scratch_reclaim`, the operator
disposition of one of the daemon's own disposable scratch trees; its
metadata is bounded to the digest, the entry and byte counts, the verdict,
the refusal reason, and the outcome — never a path, a file name, file
content, or a session identity.

Verified 2026-10-06 against `crates/codegg-core/src/audit.rs`,
`crates/codegg-core/src/audit_instrumentation.rs`,
`crates/codegg-core/src/session/schema.rs`,
`crates/codegg-protocol/src/core.rs`, `src/core/daemon.rs`, and
`scripts/check_audit_invariants.py`. Corrected
`AuditEventBuilder::new`'s third parameter (`decision` → `provenance`, the
`AuditDecisionProvenance` copied from the allowing `AuthorizationDecision`,
not the decision itself) and pinned it at `audit.rs:574`. Corrected the
export-digest preimage: it is pipe-separated and binary-fed, not
colon-separated text — the sequence is fed as eight raw little-endian bytes,
an absent `content_digest` is fed as `-`, and each line ends `\n` — and
corrected its line ref `:901` → `:902`. Corrected the daemon mapping name
(`audit_action_for_request` → `operation_to_audit_action`,
`src/core/daemon.rs:3128`) and added `ChatActionSubmit` to the post-creation
emit exceptions, which the code's early-return arm list also carries.
Corrected the capability-negotiation claim: `AuditCapabilities` reports all
six `AuditCapabilitiesDto` fields (`core.rs:205`), including `supported`.
Corrected the storage statements: `audit_event`/`audit_body` entered at
migration v54 (`migrate_v54`) with the catalog now at layout 68, and
`origin_attribution` at v53. Expanded both secret deny-lists to their full
inventories: `SECRET_KEY_SUBSTRINGS` (14 entries, `audit.rs:317`) and
`SECRET_VALUE_SUBSTRINGS` (16 entries, `audit.rs:337`). Verified accurate:
the metadata bounds and rules (16 entries, keys 1–64 bytes matching
`[a-z0-9][a-z0-9_.-]*`, values 0–512 bytes, 4096 bytes total, 64 KiB bodies),
the `AuditAction::ALL` count of 26 and its exact name list, the
`AuditWriterConfig` defaults (`max_inflight` 32, `write_timeout_ms` 2000), the
`AuditWriterMetrics` fields, the `AuditWriter` method surface (`new`,
`store`, `metrics`, `try_append`, `append`) with the `audit_backpressure` and
`audit_write_timeout` wire codes, the `AuditQueryFilter` fields with the
1–100 query clamp (default 50) and the 200-event export bound, and
`session_turn_controller` being applied at v65 through
`SESSION_CONTROL_SCHEMA_STATEMENTS` rather than a standalone `CREATE TABLE`.

**2026-10-20 (M005 corrective C004).** The `AuditAction::ALL` count in the
taxonomy above was **stale at 26**; the canonical list in
`crates/codegg-core/src/audit.rs` is **28**. The two actions it was missing
are `human_shell_run` (M006) and `checkout_writer_refusal` (C004). The
historical paragraph above records the count as it stood at its own
verification and is left unchanged.

`checkout_writer_refusal` is the durable **deny** event for the restricted
writer profile: the C004 checkout reservation gate refuses a non-broker
writer before its first effect, and that refusal — which never reaches the
writer permit store, because it never happens — is recorded here. It is
attributed to the transport-bound principal, carries the M003 decision
provenance, and names the refused sink, the live group and the outcome. It
carries no path, no file body and no other run's content.

It is a **daemon-gate** live action: the refused operation never ran, so it
has no daemon operation mapping. The gate owns the live evidence through
`DAEMON_LIVE_AUDIT_HOOKS` in `crates/codegg-core/src/audit_instrumentation.rs`,
and the declarative owner pin in `src/core/checkout_mediation.rs` fails the
coverage guard if the gate or its emit symbol moves.

**2026-10-20 (M005 corrective C005).** The `AuditAction::ALL` count in the
taxonomy above moved from **28** to **29**: the new action is
`process_denial`, the durable **deny** event for the restricted
shared-checkout profile's process half.

`process_denial` is emitted by the **broker**, at the moment it refuses a
process launch. The C005 process admission gate refuses a process surface
before a process exists, so there is no operation mapping and no downstream
event to chain to — the refusal is the whole story. The event is attributed
to the transport-bound principal carried by the trusted execution-audit
context, carries the M003 decision provenance, and names the refused
*capability* (`process.kind`), the reason (`process.reason`), the group and
the worktree. It carries no path, no command line, no argv and no file
body: a process refusal is a concurrency answer, and the command that was
refused is the caller's own business.

It is a **daemon-gate** live action, like `checkout_writer_refusal`: the
owner is declared in `DAEMON_LIVE_AUDIT_HOOKS` in
`crates/codegg-core/src/audit_instrumentation.rs`, the emit symbol is
`emit_process_denial` in `src/tool/process_admission.rs`, and the
`scripts/check_audit_coverage.py` guard fails if either moves. The sibling
`scripts/check_process_denial.py` fails if the gate that produces the
refusal loses its own markers.
