# ADR-0093 — Historical Test reruns preserve source identity behind a session locator

Status: accepted — owner acceptance recorded 2026-12-14

Date: 2026-12-12
Accepted: 2026-12-14

Decision owners: repository owner (David Bowman); residue disposition recorded 2026-12-14; Option D accepted 2026-12-14.

Related specification sections:

- plans/000-long-term-specification.md — the IDE surface exists independently of an agent run.
- plans/001-terminology-and-domain-model.md — project, session, and turn identity.

Affected subsystem roadmaps:

- plans/subsystems/sessionless-ide-surface-corrective-addendum.md — S006.

## Context

Project test history selects a durable run by run_id, while RunSummaryDto intentionally carries no source-session id. RunRerun remains ViaSession + AgentInvoke, and daemon authorization runs before request dispatch. The TUI must preserve the history query's workspace through selection; it may use a current session only when that session is bound to the selected workspace. Otherwise it needs a session locator created with SessionOrigin::Action. run_rerun::validate compares ids only when both the manifest and request contain one. A current or newly created locator must not replace a recorded source session as the effective rerun identity.

The client first sends RunRerun with a live session locator belonging to the selected history workspace. The existing ViaSession + AgentInvoke gate must succeed before the handler reads the run manifest or any origin data; a denied request therefore cannot learn whether the run exists or records a source session. After authorization, bind the locator runtime and require its live row plus resolved canonical ProjectStorage session/workspace bindings to identify the same project before run-store lookup. Only then read the manifest. If it records a source session, read that row through deleted-filtered SessionStore::get, require resolved canonical project bindings to match the selected workspace, bind that source runtime, and use the recorded id as the effective validator/child session. With no recorded id, use the authorized locator. Recheck the effective session and bindings immediately before submission. Deletion updates a tombstone independently of submission, and binding helpers take no shared admission lock; no deletion/admission serialization boundary exists.

The current rerun handler submits with no SubmissionKey. The submission service's retry index is in-memory and is not a durable exactly-once contract for this Test path. Origin-attribution writes are best-effort and are not an owner check in the existing ViaSession + AgentInvoke policy.

The existing validator remains narrow: only eligible Test runs with reconstructable safe argv and matching canonical workspace/cwd can be rerun, and credential-redaction markers are not reconstructed.

## Decision drivers

- Permit a historical Test rerun without an active TUI session when both the locator-creation and rerun permissions allow it; a recorded source remains the effective rerun session.
- Preserve the selected project-history workspace, authorize through a same-workspace locator before manifest lookup, and never expose a recorded source id in RunList or RunSummaryDto.
- Preserve RunRerun as ViaSession + AgentInvoke and the existing project-capability check; do not add exact source-owner equality.
- For no-origin manifests, use the already authorized same-workspace session or an Action session created through the existing SessionCreate permission; do not change RunRerun scope.
- Keep every manifest/origin read after the RunRerun gate; check candidate and recorded-source canonical project bindings after authorization and recheck the effective session before submission. Do not claim deletion/admission serialization.
- Keep uncertain outcomes from triggering automatic retries, without promising unsupported idempotency.
- The owner resolved the separate Action-session residue on 2026-12-14: retain an empty unlisted Action session and report it. Acceptance of this decision remains pending.

## Considered options

### Option A — Create a fresh action session through ADR-0085

An Action session is only a ViaSession locator when no suitable same-workspace session is already bound; it is never authority to read the manifest before RunRerun authorization. For a recorded-origin run, after the locator gate succeeds, the daemon checks and binds the recorded session and uses it as the effective validator/child session. For a no-origin run, the authorized locator is the effective session. SessionCreate has its own DirectProject + SessionCreate gate; a later RunRerun denial leaves the Action session retained and reported under the owner disposition below.

### Option B — Change rerun authorization to direct project scope

This changes the operation's authority boundary and is not required to remove the TUI-session dependency. The existing opaque run-list policy remains untouched; this ADR does not introduce direct-project rerun authorization. Not selected.

### Option C — Put the source-session id in RunList and send it from the frontend

This exposes an internal identity and makes a client-supplied value part of authority resolution. The daemon already has the durable run manifest. Not selected.

### Option D — Authorize through a same-workspace locator, then honor recorded origin (proposed)

The client supplies a locator from the selected workspace, never a source-session id. RunRerun is authorized through that locator before dispatch; only after the gate does the daemon load the manifest. A recorded source id then takes precedence as the effective validator/child session, subject to live-row and canonical-project checks against the selected workspace. Without a recorded source, the authorized locator is used. This does not compare the principal with session-origin attribution or make the rerun owner-only.

## Decision

The proposed decision is Option D for all historical Test reruns; a recorded origin determines effective validator/child identity after authorization:

1. The history dialog carries the validated RunList workspace through selection; no source id is returned to the client. Reuse a current session only when it is bound to that selected workspace. Otherwise create a `SessionOrigin::Action` session in the selected project/workspace and pass its id as the locator. A rerun with no active session therefore does not send `session_id: None`.
2. Session creation and rerun are separate authorized operations: `SessionCreate` is `DirectProject + SessionCreate`; `RunRerun` is `ViaSession + AgentInvoke`. SessionCreate denial stops the chain before any RunRerun request. The RunRerun authorization gate executes before dispatch; do not read the manifest, run store, or source-session row before it. A denial returns the normal authorization refusal without disclosing run existence or origin.
3. After the gate, bind the locator runtime and, before run-store lookup, require its live row and resolved canonical `ProjectStorage::session_binding` / requested `workspace_binding` to match the selected project; also require the runtime workspace to be the selected workspace. Missing, unreadable, unresolved, or mismatched data refuses without a manifest lookup. This closes candidate-session/workspace substitution before run selection.
4. Only after steps 2–3, load the selected manifest. If `RunManifest.session_id` records a source, read it through deleted-filtered `SessionStore::get`; require its resolved canonical session binding and the selected workspace binding to identify the same project, bind its runtime, and require the selected workspace identity. Use the recorded id as the effective validator and child-job session, regardless of which same-workspace locator passed the gate. Do not add principal/source-owner equality or expose the source id.
5. If the manifest has no source id, use the already authorized same-workspace locator as the effective validator/child session; this is the Action-session fallback for no-active-session history. A legacy caller supplying a same-workspace session remains compatible. The TUI must never send a sessionless RunRerun after the fallback is available.
6. Immediately before submission, re-read the effective session through the deleted-filtered store and recheck resolved canonical session/workspace project bindings plus runtime workspace identity. Fail closed on missing, deleted, unreadable, unresolved, or mismatched data. This point-in-time check is not serialized with deletion: a delete after it but before submission can race, and deletion after accepted submission does not cancel the child.
7. A temporary locator is created only when there is no current session bound to the selected history workspace. Preserve ADR-0085/S005 Action-origin unlisting. The TUI reserves `run_rerun_in_flight` by parent run id before starting SessionCreate and holds it across creation and rerun; duplicate requests for the same parent coalesce. Do not automatically replay ambiguous create or rerun outcomes; retain the existing conservative in-flight behavior for uncertain results. This is a narrow ADR-0085 qualification only for the locator needed by this rerun.
8. The selected workspace must be preserved from history through the dialog and rerun message, not recomputed from the active session. `RunRerun` remains `ViaSession + AgentInvoke`; the candidate locator provides project-capability authorization, while a recorded source id remains authoritative for validation and child session identity after its binding is verified. Do not add direct-project rerun authorization, source-owner equality, or client source-session fields.
9. Do not add or rely on a same-request or durable idempotency guarantee. The client must not automatically replay an outcome-unknown rerun; a deliberate later retry may create another child. RunSummaryDto and RunList remain unchanged.
10. If `SessionCreate` succeeds but `RunRerun` is denied, or `SessionCreate` persists the row and then returns an error or an outcome-unknown response, retain the empty unlisted Action session and report it. Do not delete it or automatically retry. When creation returned the locator id, the report states that the retained action session remains for the selected workspace; when creation outcome is unknown, the report states that an action session may remain. The in-memory per-parent `run_rerun_in_flight` marker is not durable across restart, so a later deliberate retry may create another Action locator or child. This disposition adds no cleanup or exactly-once guarantee.

## Owner disposition of temporary-session residue (2026-12-14)

The owner was asked: "S006 leftover action session: keep or clean?" and answered: **"Retain and report it."** The disposition applies to an empty unlisted `SessionOrigin::Action` session left when `SessionCreate` is independently authorized but the following `RunRerun` is denied, or when `SessionCreate` persists the row and then returns an error or an outcome-unknown response. The retained locator is not deleted and no automatic cleanup is added. The TUI reports that the action session remains: when `SessionCreate` returned an id, the report identifies the retained action session; when creation outcome is unknown, the report states that an action session may remain. The TUI does not automatically replay the rerun or a create request after an ambiguous outcome. The per-parent `run_rerun_in_flight` marker is in-memory only and not durable across restart; after restart, a deliberate retry may create another Action locator or child. The retained session stays unlisted until it holds content under ADR-0085/S005. This disposition resolves the side-effect policy question; ADR-0093 remains proposed until the owner records acceptance of the decision itself.

## Consequences

### Positive

- Eligible history can pass the existing session-scoped capability gate without an active TUI session by using a same-workspace locator; a recorded source remains the effective validator/child session after the gate.
- The operation's scope and capability remain unchanged, and the source-session id stays server-side.
- The final durable live-binding check rejects sessions already observed as deleted or rebound before submission.

### Negative

- A no-origin rerun can use a same-workspace Action locator without an active TUI session, but separate SessionCreate and AgentInvoke gates can leave an empty unlisted Action session on later denial or ambiguous create completion; the owner decided it is retained and reported (2026-12-14).
- This is not an owner-only policy. Any principal authorized by the existing AgentInvoke project grant through the resolved session is judged by that policy; session-origin equality is not added.
- The final check narrows but does not remove the deletion/submission race.
- There is no exactly-once or durable retry guarantee. An explicit retry after an uncertain outcome can create a duplicate child.

### Neutral or deferred

- RunSummaryDto, RunList scope, and the protocol's optional session_id field remain unchanged.
- The existing safe Test-run and workspace/cwd restrictions remain authoritative; other run kinds and credential recovery remain out of scope.

## Compatibility and migration

No storage migration or DTO addition is proposed. The history dialog carries its validated workspace to the rerun action. It reuses only a session from that workspace; otherwise it creates a `SessionOrigin::Action` locator using the selected project/workspace. RunRerun carries that session id and is authorized before manifest lookup. A recorded source id, when present, is server-side and becomes the effective validator/child session after canonical binding checks; without one, the locator is used. RunSummaryDto continues to omit the source id. The owner resolved the disposition of an empty Action session after the second gate denies or create completion is ambiguous: retain it and report it (2026-12-14).

## Security and reliability implications

The run id is not authority. A same-workspace session locator must pass ViaSession + AgentInvoke before the handler reads the manifest; the handler binds/checks the locator against the requested workspace before run-store lookup. For a recorded source, the post-gate source row must be live and its canonical project binding must match the selected workspace; that source is the effective validator/child identity, not an owner check. No manifest/origin existence is disclosed to a request denied by the gate. The final durable binding check narrows but does not remove the deletion/submission race. An independently authorized SessionCreate can leave an empty unlisted Action session if the rerun gate later denies or create completion is ambiguous; it is retained and reported per the owner disposition (2026-12-14). No automatic replay or durable idempotency is promised.

## Verification

- Assert authorization dispatch precedes RunRerun dispatch and every manifest/run-store/source-row read; a denied locator creates no manifest lookup or run-existence/origin disclosure. Assert the operation remains `run_rerun = via_session + agent.invoke`.
- Verify the TUI preserves the selected history workspace through selection, reuses only a same-workspace session, or creates an Action locator; a no-active request passes the gate only when SessionCreate and AgentInvoke are independently allowed. No source-session id enters the client.
- Verify the post-gate locator is runtime-bound and canonically matches the selected workspace before run-store lookup. For a recorded origin, verify deleted-filtered source lookup, runtime binding, canonical project equality, and fail-closed mismatch handling after authorization.
- Verify no-origin uses the authorized locator, including a newly created Action session; no TUI RunRerun is sent with `session_id: None`. Verify SessionCreate denial stops before RunRerun and manifest access, and test that when SessionCreate succeeds but RunRerun is denied or create completion is ambiguous, the empty unlisted Action session is retained and reported (with the locator id when known, or an uncertain-outcome report otherwise) and is not deleted or automatically retried.
- Verify the final durable recheck refuses missing/deleted/unreadable/mismatched bindings and document the delete-after-check race without claiming serialization.
- Preserve validator coverage for Test-only kind/status, reconstructable argv, credential-redaction markers, canonical workspace/cwd, and child lineage.
- Verify the client does not automatically replay an outcome-unknown rerun and no client DTO exposes the source-session id; do not assert same-key deduplication or restart-safe idempotency.

## Acceptance record

Decision: **Option D accepted**, 2026-12-14, by the repository owner (David Bowman), whose instruction was "Accept ADR-0093; proceed" after the plan and the ADR were reviewed. Acceptance includes the 2026-12-14 residue disposition ("Retain and report it"): an empty unlisted `SessionOrigin::Action` locator left after a denied `RunRerun` or an ambiguous/persist-then-error `SessionCreate` is retained and reported, with no automatic cleanup, replay, or durable idempotency.

Acceptance authorizes **S006** at `plans/implementation/sessionless-ide-surface-corrective/006-session-refusals-name-data.md` and nothing else. It does not add direct-project rerun authority, source-owner equality, a client source-session id, automatic retry, or durable exactly-once semantics, and it does not widen the existing Test-run validator.

## Supersession

None.

## Source verification

2026-12-12 — checked RunRerun classification and session-locator resolution, the daemon rerun handler, run_rerun::validate, SessionStore deletion/live-read semantics, the session/workspace helper, submission-key behavior, and origin-attribution failure handling. This ADR remains proposed; owner acceptance is not evidenced.

2026-12-12 (authority reconciliation follow-up) — rechecked the current TUI rerun caller, history `RunList` workspace/route and `RunSummaryDto.workspace_id`, daemon request-scope resolver and handler, validator, the `SessionStore::get` soft-delete filter, canonical `ProjectStorage::session_binding` / `workspace_binding`, and the work order's session-independence criteria. Recorded-origin precedence and pre-gate project matching are specified; no-origin/no-active-session authority remains unresolved, so ADR-0093 remains proposed.

2026-12-12 (authorized locator reconciliation) — rechecked authorization-before-dispatch, the `SessionCreate` and `RunRerun` descriptors, session creation side effects, runtime binding, history-workspace capture, validator, and canonical ProjectStorage bindings. Replaced pre-gate manifest-derived authorization with same-workspace locator authorization before all manifest reads; documented recorded-source post-gate precedence, runtime registration, in-flight reservation, and no-origin Action fallback. ADR-0093 remains proposed pending owner disposition of empty Action-session side effects after the separate gates.

2026-12-14 (owner residue disposition) — recorded the owner's answer "Retain and report it" to the temporary Action-session residue question. The policy is retention plus user report for a locator left after a denied rerun or ambiguous/persist-then-error create, with no automatic cleanup, replay, or durable idempotency. ADR-0093 remains proposed; owner acceptance of the decision itself is not recorded.

2026-12-14 (owner acceptance) — accepted Option D on the owner's instruction "Accept ADR-0093; proceed". The decision body, considered options, and prior verification notes are preserved as the accepted proposal; acceptance is recorded here and authorizes S006 only.
