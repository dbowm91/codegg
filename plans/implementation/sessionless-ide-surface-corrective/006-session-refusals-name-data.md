# Sessionless IDE Surface Milestone 006 — Session refusals name data, not a session

Status: closed 2026-12-15 — closure record `plans/closure/sessionless-ide-surface-corrective/006-status.md`; implementation `3c5078a58`, receipt `s006-live-r1`, independent re-acceptance PASS on candidate HEAD `a7c1204cf` (ADR-0093 accepted 2026-12-14; recorded scoped-tier base-failure exception in `006-status.md` §4.2/§9)
Repository baseline: isolated candidate branch `work/s007-reviewable-candidate-20261214` at `/Users/davidbowman/projects/codegg/.worktrees/s007cand` (based on `8e8af4aa3386c2f474d68e30128d02c56a3aeab0`; re-derive before final closure). The mixed tree is not the implementation baseline.
Owner disposition: 2026-12-14 — "Retain and report it" for the temporary Action-session residue; ADR-0093 accepted 2026-12-14 on "Accept ADR-0093; proceed".

Source roadmap: `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I1, I2), §7
Predecessor plan: `plans/implementation/sessionless-ide-surface-corrective/001-no-action-waits-for-a-session.md`
Predecessor record: `plans/closure/sessionless-ide-surface-corrective/001-status.md` — findings F2, F3, F4
Applicable decisions: `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted 2026-12-10); `plans/adrs/ADR-0093-historical-test-reruns-use-source-session-authority.md` (accepted 2026-12-14).
Primary class: invariant

## Readiness

ADR-0093 was accepted by the owner on 2026-12-14 ("Accept ADR-0093; proceed"), so this plan is active for implementation on the isolated candidate branch. ADR-0093 specifies a two-step locator route: preserve the selected history workspace, reuse only a session bound to that workspace or create a `SessionOrigin::Action` locator through the separate `SessionCreate` permission, then send `RunRerun` through its existing `ViaSession + AgentInvoke` gate. The gate must succeed before any manifest/run-store/origin read. After authorization, bind and canonically match the locator before run lookup; if the manifest records a source, validate and bind that live source and use it as the effective validator/child session. Otherwise use the locator. Reserve the parent-run in-flight marker before asynchronous session creation and retain conservative handling of uncertain outcomes. On 2026-12-14 the owner answered the temporary Action-session residue question with "Retain and report it": an empty unlisted Action locator left when SessionCreate succeeds but RunRerun is denied, or when SessionCreate persists and then reports an error/unknown outcome, is retained and reported; it is not deleted or automatically retried, and the in-memory in-flight marker does not survive restart. Owner acceptance of ADR-0093 is recorded 2026-12-14, so the handoff gate is satisfied. Keep the implementation on the isolated candidate branch and preserve the mixed worktree untouched.

## 1. Objective (one bounded outcome)

S006 aims to remove session-dependent refusals and enforce the property with a recorded disposition per emitting site. The Goal panel states the absence it already knows instead of reporting a load that will never finish. WP-B supports no-active-session reruns of eligible history by authorizing through a same-workspace Action-session locator; when the manifest records a source, that source remains the effective validator/child session. The owner resolved the temporary-session residue on 2026-12-14: such a session is retained and reported. ADR-0093 was accepted on 2026-12-14.

## 2. Readiness and decision gate

- ADR-0085 and S005 establish the on-demand seam and Action-origin unlisting. WP-B may create an Action session only as a same-workspace authorization locator when no suitable bound session exists. A recorded origin remains the effective rerun session after the gate; the locator does not replace it.
- `SessionCreate` is separately authorized as `DirectProject + SessionCreate`; `RunRerun` remains separately authorized as `ViaSession + AgentInvoke`. If the first gate succeeds and the second denies, an empty unlisted Action session remains unless cleanup is designed. `SessionCreate` can also persist before its post-create refresh reports an error, and an unknown response may hide whether it persisted. The owner resolved these residual-session cases on 2026-12-14: retain the empty unlisted Action session and report it, with no automatic cleanup or retry. ADR-0093 was accepted on 2026-12-14, satisfying the handoff gate.
- Most other S006 actions use existing sessionless request paths or the chooser; WP-B needs a new
  server-side authority-resolution step for recorded origins:
  - `AssetRefreshRequestDto.session_id` is `Option<String>` (`crates/codegg-protocol/src/core.rs:245`)
    and `commands/project_init.rs:127` already issues `CoreRequest::AssetRefresh` with
    `session_id: None`. A sessionless refresh is a shipped daemon path with a live caller.
  - `RunRerun.session_id` is optional, and `RunManifest.session_id` may record the source session. The TUI must supply a same-workspace locator; authorization dispatch gates before the handler. After authorization, bind/check that locator before manifest lookup; only then read the manifest and, if present, resolve/bind the recorded source for validator and child identity. With no source, the locator is the effective session.
  - `dispatch_sessions` opens `Dialog::Session` (`commands/sessions.rs:3222`), so a session-scoped
    verb with no session can open the chooser instead of printing advice about it.
- The refusal surface is already enumerable. `scripts/check_toast_disposition.py` proves that a closed
  set of emitting sites can be recorded, reviewed and gated, with a self-test that injects the defect.

## 3. Current implementation evidence

`scripts/check_no_session_named_refusals.py` passes on this tree. It matches nine hard-coded fragments
(`FORBIDDEN`) against production string literals. Seven production literals state the same refusal in
shapes the list does not contain, and the guard is silent about all seven:

| Site | Symbol | Copy (verbatim) | What the action actually needs |
|---|---|---|---|
| `commands/agents.rs:56` | `refresh_assets_for_session` | `Cannot refresh assets without an attached session` | A project and workspace scope; the refresh DTO already accepts `session_id: None` |
| `commands/run_rerun.rs` | `start_run_rerun` | `A bound session is required to rerun this run` | The selected eligible historical test run; a freshly minted session is the wrong identity |
| `commands/shell.rs:535` | `handle_shell_include` | `Choose an existing conversation before promoting shell output; it remains private until then` | The run id and the seam, exactly as `submit_shell_ask` already does |
| `commands/shell.rs:983` | `submit_shell_ask_standalone` | `Cannot submit shell question without a session connection; evidence remains in the composer` | A connected transport; the copy names the wrong missing thing |
| `commands/sessions.rs:3249` | `dispatch_share` | `Choose an existing session in /sessions to share` | The session chooser, which the key can open |
| `commands/sessions.rs:3260` | `dispatch_unshare` | `Choose an existing session in /sessions before unsharing` | The session chooser |
| `commands/sessions.rs:3281` | `dispatch_export` | `Choose an existing session in /sessions before exporting` | The session chooser |

The predecessor record's disposition table already knew about two of these and judged them
acceptable: `handle_shell_include` was recorded as "the same fact, stated as a choice not yet made",
and `submit_shell_ask_standalone` was left as a transport fallback. The owner's criterion is stricter
than that judgement — "simply removing the text or error mode is not enough, it must actually
function" — so this plan revisits those two dispositions and leaves the rest of S001's table alone.

**Why the original verification did not catch it.**

- The guard's authority is a deny-list of sentences. A refusal reworded around a missing fragment is
  invisible to it by construction, and the seven above are exactly that.
- The S001 receipt did not exercise these sites. Its F4 says so in its own words: four refusals and
  the sessionless Control and Goal panels are "proved by unit tests, not by a frame".
- The suite asserted the guidance copy as intended behaviour. `session_choice_tests` in
  `commands/sessions.rs` pins "existing session" plus "/sessions" for share and export, and
  `lib.rs:350` and `commands/shell.rs:1956` pin "Choose an existing conversation". A test that
  asserts the refusal cannot report it.

**Also open from S001.**

- **F2** — the Goal panel host stays on `PlaceholderState::Loading`. Receipt `s001-goal-panel.svg`
  shows the panel body saying `No active goal` beside a host saying `Loading Goal… / It opens here
  when it arrives.` The manager already has `PlaceholderState::Empty(&'static str)`, whose doc says
  it is "the honest answer that there is nothing to show within this named scope".
- **F3** — the receipt's ladders are the fallback set because the stub publishes no capability
  catalog. This plan does not re-open that: it is a property of the stub, not of the surface.
- **F4** — the sites that were never frame-proven are this plan's receipt scope.

## 4. Invariants that must not regress

- A refusal names missing **data** or a missing **permission**, never a missing session
  (roadmap I1/I2).
- The seam's coalescing, bounded queue, ordered drain, and S005 listing rule remain unchanged for actions that genuinely use it. Rerun does not enter the deferred-action seam: it reserves the parent-run in-flight key before a same-workspace Action session is created and then performs the authorized request chain.
- `RunRerun` stays `ViaSession + AgentInvoke`. Its same-workspace locator passes authorization before any manifest/origin read. A recorded source, discovered only after the gate, is authoritative for validation and child session identity after live/canonical checks. No direct-project permission, caller-selected scope, or source-session field in `RunSummaryDto` is introduced.
- The existing AgentInvoke project-capability check runs through the authorized locator; source-owner equality is not added. For no-origin manifests the locator is used, including an Action session when no suitable current session exists. The TUI never sends `RunRerun` with `session_id: None`.
- Existing Test-only safe reconstruction, secret-reacquisition refusal, canonical workspace/cwd
  checks, and process admission remain authoritative.
- The refusal disposition manifest is maintained by its guard's sanctioned writer from reviewed
  decisions (`--write --decisions FILE`); removals remain tombstones whose rule records which
  surface states the condition now, and a reviewed new entry is recorded explicitly. The guard
  reads it and the fragment list is not extended.
- A transport refusal stays a refusal and names the transport. Test changes replace guidance-copy
  assertions with checks of the functioning path; they are not deleted to make the guard green.

## 5. Scope

**In:** the seven literals above; their callers and tests; the refusal disposition manifest/guard;
the Goal panel's placeholder state; and tui-test receipts for the paths F4 listed. WP-B additionally owns carrying the validated history workspace through selection, same-workspace locator selection/creation, authorization-before-manifest ordering, post-gate locator/source runtime binding and canonical project checks, final durable binding revalidation, per-parent in-flight reservation across creation/rerun, and their integration/security tests.

**Out:** changing `RunRerun` from `ViaSession + AgentInvoke` to direct-project scope; exposing the
source session id in `RunList` or `RunSummaryDto`; adding exact principal/source-owner equality,
backfilling missing session identity, rerunnable run kinds, credential recovery, durable idempotency,
or deletion/admission serialization; the project-tab refusals (S007); the toast corpus
audit/cross-session delivery (S003); changes to other `NeedsSession` operations; renaming `workspace`
identifiers. The owner disposition for an empty Action session after a denied RunRerun or an error/unknown SessionCreate result is recorded in ADR-0093: retain and report it (2026-12-14).

## 6. Required production changes

### Frontend

- `commands/agents.rs` — drop the session precondition from `refresh_assets_for_session`. Take the
  scope from `command_route::scope_for(app)` and the active project/workspace identities, exactly as
  `commands/project_init.rs` does, and send `session_id: None` for the internal trigger. The command
  trigger already routes through `command_execute(scope, "reload", ...)` and needs no session at all.
- `commands/run_rerun.rs` and `components/dialogs/test_run_history.rs` — preserve the validated RunList workspace (including when a selected summary omits its own workspace id) from history load through the selected-run message; never recompute it from the active session. Reuse a bound session only when it matches that workspace; otherwise create `SessionOrigin::Action` in the selected project/workspace and send the returned id as the RunRerun locator. Reserve `run_rerun_in_flight` by parent run id before starting SessionCreate and hold it across the entire create/rerun chain; duplicate same-parent requests coalesce. Do not expose the source id. On a recorded origin, daemon uses it as effective validator/child identity after authorization; on no origin, the locator is used.
- `commands/session_seam.rs` — add only `PromoteShellOutput { id, mode, question }` to
  `DeferredAction`, with its existing bounded-queue drain; rerun is not a seam action.
- `commands/shell.rs` — `handle_shell_include` routes through `with_session` carrying the run id;
  `submit_shell_ask_standalone` rewords to name the transport (`no daemon connection and no remote
  channel`) and keeps the evidence in the composer.
- `commands/sessions.rs` — `dispatch_share`, `dispatch_unshare` and `dispatch_export` call
  `dispatch_sessions(app)` when no session is bound, so the key opens the chooser. The chooser's own
  selection path is unchanged.
- `commands/panels.rs` and `panels/hosted.rs` — the Goal panel publishes
  `PlaceholderState::Empty("the current project has no goal")` when the goal read completed with no
  goal, instead of leaving `Loading`. `Loading` stays for a read that is actually in flight, and
  `Cannot` stays for a manager-level inability.

### Daemon authority and submission

- `src/core/daemon.rs` — leave authorization-before-dispatch intact. `RunRerun` must arrive with a same-workspace locator; do not inspect the manifest, run store, or origin row before the existing `ViaSession + AgentInvoke` gate succeeds. After the gate, call `bind_runtime_for_session` for the locator and require its live row, runtime workspace identity, resolved `ProjectStorage::session_binding`, and requested `workspace_binding` to match before run-store lookup. Then read the manifest. If it records a source, read it through deleted-filtered `SessionStore::get`, require resolved canonical project equality to the selected workspace, bind its runtime, and pass its id onward as the effective rerun session. If no source is recorded, use the locator. Missing/deleted/unreadable/unresolved/mismatched data refuses without an unauthorized existence/origin oracle. Do not expose the derived id or add direct-project authorization.
- `src/core/daemon_jobs.rs` — preserve the post-gate effective session id (recorded source when present, locator otherwise) through validator and child job. Both candidate and recorded-source runtimes must be registered after authorization; verify exact selected workspace plus resolved canonical project equality before submission. Immediately before submission, re-read the effective live session and bindings. Treat lookup failures/mismatches as refusals. This point-in-time recheck does not serialize deletion with submission; a delete after it can still race with acceptance. Do not compare requester to origin attribution.
- `src/scheduler/submission.rs` — no new retry-key or idempotency contract is required. Keep the
  uncertain-outcome path from automatically replaying a rerun; a deliberate retry may create another
  child.

### Guard and manifest

- `docs/refusal-disposition.toml` — new contract manifest, schema version 1. One entry per refusal
  literal emitted by a closed constructor set, keyed by `path`, `symbol`, `subject` and `messages`.
  Dispositions: `binds-on-demand`, `data-state`, `authorization`, `transport`, `removed`.
- `scripts/check_no_session_named_refusals.py` — keep the path and the `--self-test` contract
  (`scripts/verify.sh:115-116` and `.github/workflows/ci.yml:188,191` keep working), replace the
  fragment list with the manifest. Fail on an unrecorded literal and on a stale entry. The
  `--self-test` gains one fixture per disposition, including a reworded refusal that the old fragment
  list missed.

### Documentation

- `architecture/tui.md` — the refusal rule beside the seam and notification sections: a refusal names
  data, a permission or a transport, and every refusal literal is recorded.
- `.opencode/skills/tui/SKILL.md` — one line pointing at the rule and the manifest.
- `architecture/authorization.md` and `.opencode/skills/authorization/SKILL.md` — document the
  server-derived ViaSession locator and existing AgentInvoke project-capability semantics; add no
  source-owner equality or deletion/admission serialization claim.
- `AGENTS.md` — the guard table row names the manifest, and the guard list stays derived from
  `scripts/verify.sh`.

## 7. Ordered work packages

### WP-A — `/reload` is project-scoped

Intent: the refresh is a project fact; a session adds nothing.
Changes: `refresh_assets_for_session` loses its session branch; the internal trigger sends
`session_id: None`; the command trigger keeps `command_execute`.
Evidence: a unit test that `/reload` with no session issues `AssetRefresh` with the active scope and
`session_id: None`, and that the request is byte-identical to the one `project_init` sends.

### WP-B — `/rerun` authorizes through a workspace locator, then honors recorded origin

Intent: rerun an eligible historical Test from project history without requiring an active TUI session, while preserving `RunRerun = ViaSession + AgentInvoke` and never reading the manifest before that gate. The selected workspace is carried through the UI. A recorded source session remains the effective validator/child identity after authorization; without one, use the authorized locator. This is project-capability authority, not an exact source-owner check.

Changes: the history dialog carries the validated RunList workspace into the rerun message. Use a current runtime-bound session only when it belongs to that same workspace; otherwise create a `SessionOrigin::Action` session through its separate `DirectProject + SessionCreate` authorization. Send that id as the RunRerun locator. Reserve the parent-run in-flight marker before async create and hold it through rerun; same-parent concurrent requests coalesce, and uncertain create/rerun outcomes are not automatically replayed. The daemon authorizes RunRerun before handler dispatch and performs no manifest/run-store/origin read on denial. After authorization, bind/check the locator and require its runtime workspace plus resolved canonical `ProjectStorage::session_binding` / requested `workspace_binding` to identify the selected workspace/project before loading the manifest. If the manifest records a source id, fetch it through deleted-filtered `SessionStore::get`, verify resolved canonical project equality to the selected workspace, bind its runtime, and use it as effective validator/child session. Otherwise use the locator. Immediately before submission, recheck the effective live row and bindings. Preserve the Test-only validator and `SafeRepeat` path; add no direct-project rerun permission, owner equality, submission key, automatic retry, source-id DTO, or deletion/admission serialization.

Acceptance evidence: (1) denied RunRerun performs no run-store/manifest/origin read and reveals no run existence/origin; (2) selected history workspace survives dialog selection and the action uses a same-workspace locator, creating an Action session when needed; (3) a no-origin run works through that locator and a recorded-origin run uses the recorded source after authorization; (4) deleted/unreadable source rows, unresolved/mismatched bindings, denied capability, and unsafe history submit no child; (5) runtime registration and final recheck are covered, with the residual delete/admission race stated honestly; (6) the in-flight marker is reserved before SessionCreate and covers the whole chain. Test the separate-permission residue under the owner disposition: when SessionCreate is allowed but RunRerun is denied, or create persists then returns error/unknown, the empty unlisted Action session is retained and reported (locator id when known; otherwise an uncertain-outcome report), not deleted or automatically retried. The TUI never automatically replays ambiguous outcomes and exposes no source id; the in-memory in-flight marker does not survive restart.

### WP-C — shell promotion binds; the standalone fallback names the transport

Intent: promotion needs a session, so it gets one; a disconnected transport gets its own sentence.
Changes: `handle_shell_include` routes through `with_session` with `PromoteShellOutput`;
`submit_shell_ask_standalone` copy names the connection.
Evidence: a unit test that promotion with no session enqueues and drains; a test that the standalone
literal contains no session or conversation noun; the existing `submit_shell_ask` seam test stays.

### WP-D — the session verbs open the chooser

Intent: the key functions; the user is not told to go somewhere.
Changes: `dispatch_share`, `dispatch_unshare`, `dispatch_export` call `dispatch_sessions` on the
no-session path.
Evidence: `session_choice_tests` rewritten to assert the dialog opens with no session, for all three
verbs.

### WP-E — the refusal disposition manifest and the guard

Intent: the class is impossible to ship quietly, not merely absent today.
Changes: the manifest, the rewritten guard, the self-test fixtures, the wiring unchanged.
Evidence: the guard fails on a new session-named literal and on a stale entry; each disposition has
a fixture; `python3 scripts/check_no_session_named_refusals.py` prints one line per recorded
disposition on `--report`.

### WP-F — the Goal panel states the absence

Intent: F2.
Changes: the goal read publishes `Empty` on a completed empty read.
Evidence: a unit test that the panel body reads `Nothing to show.` with the scope text, and that a
live read still shows `Loading`.

### WP-G — receipts

Intent: F3/F4 and the owner's "confirmed working" requirement.
Changes: tui-test frames from a fresh launch in a never-seen directory: `/reload`, `/rerun`,
`/share`, shell promotion, and the Goal panel.
Evidence: SVGs under `plans/closure/sessionless-ide-surface-corrective/receipts/` with the run
scripts and outputs under the work-order provenance directory; each frame names the command and the
absence of a session-named message.

## 8. Failure, cancellation, restart, and contention semantics

- Authorization through the supplied same-workspace locator precedes handler dispatch and every manifest/run-store/source-row read. A denied RunRerun must not distinguish a missing run from one with a recorded origin.
- After authorization, bind and verify the locator runtime/workspace and canonical project binding before run-store lookup. If no source is recorded, the locator is effective; if a source is recorded, require a deleted-filtered live row, bind its runtime, and use it as the effective validator/child session after canonical workspace/project checks.
- If the TUI has no suitable same-workspace session, its separately authorized SessionCreate returns an Action locator. A later RunRerun denial or ambiguous SessionCreate result can leave an empty unlisted Action session; per the owner disposition (2026-12-14) it is retained and reported, not deleted or automatically retried.
- The final durable recheck requires the effective session (recorded source when present, locator otherwise) to remain live, with resolved canonical bindings matching the requested workspace's project and the runtime workspace unchanged. A deletion observed before the read refuses; a delete after the read but before submission can still race. Deletion and admission are not serialized, and an accepted child is not retroactively cancelled.
- Existing validator failures (wrong run kind/status, missing or unsafe argv, credential-redaction
  marker, invalid workspace/cwd) produce no child job. Historical credentials are never recovered.
- Rerun submission has no durable idempotency contract. The client never automatically retries an
  outcome-unknown action; after inspection, a deliberate retry may create another child.
- Closing the TUI or history dialog does not cancel a job already accepted by the scheduler. The
  history can be refreshed later; no session-bound deferred action is involved.
- This is an authorized Test process job, not an agent turn. Existing `AgentInvoke` checks apply;
  S006 does not add or bypass ADR-0086's agent-start trust boundary.

## 9. Compatibility and migration

- No source-session protocol field or storage migration is required; `RunRerun.session_id` stays optional. The TUI carries the validated history workspace and always supplies a same-workspace locator, reusing a bound session or creating an Action session. A recorded source id remains server-side and takes precedence for validator/child identity after the authorization gate; with no source, the locator is effective. A bare `None` request is denied before manifest lookup.
- `RunSummaryDto` and the existing opaque `RunList` authorization remain unchanged; no source
  session id is exposed and no direct-project authorization is added.
- No owner-attribution backfill or new principal-equality check is introduced.
- The refusal manifest is additive and machine-read; guard name/wiring remains, with no configuration
  change.

## 10. Required tests

- One focused test per work package; keep existing AssetRefresh, shell, chooser, manifest, and
  Goal-panel coverage.
- Authorization tests: descriptor remains `ViaSession + AgentInvoke`; authorization dispatch precedes handler dispatch and every manifest/run-store/origin read. Denied RunRerun cannot leak existence/origin. Test locator runtime binding and selected-workspace canonical checks before run lookup; then test recorded-source deleted-filtered lookup, runtime registration, canonical project equality, and effective identity. Missing/unreadable/deleted/mismatched data, denied capability, and unsafe history create no child. Do not add owner equality.
- UI/permission tests carry the history workspace, reuse only a matching session or create an Action locator, and verify no-source fallback plus recorded-source precedence. SessionCreate denial stops before RunRerun; RunRerun denial after successful create does not read the manifest and reports the retained empty unlisted Action session (locator id when known, uncertain-outcome report when create completion is unknown) per the owner disposition, without deleting or automatically retrying it. Cover SessionCreate persist-then-error/unknown completion and the in-flight key reserved before create across the full request chain.
- Verify the candidate and any recorded source runtime are registered only after authorization; a tombstone visible at post-gate lookup or final check prevents submission. A delete after the final check is a documented residual race, not a serialized case.
- Preserve tests for Test-only status/kind, reconstructable/indexed argv, credential redaction,
  canonical workspace/cwd, and child lineage.
- Verify outcome-unknown reruns are not automatically replayed; do not test or claim durable
  same-request deduplication.
- Protocol/UI tests assert no source-session field in `RunSummaryDto`, exact history-workspace propagation, same-workspace locator selection, Action-session fallback, no source-id disclosure, and accepted/failed/unknown outcomes. Verify `run_rerun_in_flight` is acquired before SessionCreate and duplicate same-parent requests do not mint parallel locators; uncertain create/rerun results are not automatically replayed.
- The guard's `--self-test`: one fixture per disposition, one reworded-refusal fixture, one stale
  entry fixture.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- rerun
cargo test --test core_daemon -- run_rerun
cargo test --test scheduler_jobs -- rerun
python3 scripts/check_authorization_matrix.py
python3 scripts/check_audit_coverage.py
python3 scripts/check_no_session_named_refusals.py
python3 scripts/check_no_session_named_refusals.py --self-test
python3 scripts/check_toast_disposition.py
python3 scripts/audit_legibility.py
scripts/verify.sh scoped 8e8af4aa3386c2f474d68e30128d02c56a3aeab0
scripts/verify.sh quick
```

Run the narrow tests and guards first. The owner's work order forbids `scripts/verify.sh full` in
this line. These are implementation-time commands; this planning-only pass does not claim to have run
them.

## 12. Documentation updates

- `architecture/tui.md` and `.opencode/skills/tui/SKILL.md` — sessionless history/rerun UX and
  refusal copy.
- `architecture/authorization.md` and `.opencode/skills/authorization/SKILL.md` — the derived
  ViaSession source and existing project-capability semantics; no owner-equality rule is added.
- `AGENTS.md` — the guard row.
- Keep the roadmap, registry, ADR index, and accepted ADR-0093 aligned; acceptance was recorded
  2026-12-14.

## 13. Acceptance criteria (externally observable)

- No production literal contains a session or conversation noun on a refusal path; each remaining
  refusal is recorded with a disposition naming data, permission, or transport.
- `/rerun` carries the selected history workspace without requiring an active TUI-bound session; it reuses only a same-workspace session or creates an Action locator. RunRerun authorization precedes all manifest/run-store/origin reads. A recorded source takes precedence for validator/child identity after the gate; a no-origin run uses the locator.
- Candidate/source live rows, runtime workspace identity, and resolved canonical project bindings are checked after authorization and before lookup/submission as specified. A denied request does not expose run existence or origin. Separate authorization can leave an empty unlisted Action session after SessionCreate succeeds but RunRerun is denied or create completion is ambiguous; the owner disposition (2026-12-14) is to retain and report it, without automatic cleanup or retry. No source-owner equality check is added.
- No client/RunList DTO exposes the source-session id. `RunRerun` stays `ViaSession + AgentInvoke`,
  and no direct-project authorization path is added.
- A delete visible at the final durable recheck prevents submission; a delete after that check may
  race with admission. The plan does not claim serialization.
- An outcome-unknown request is reported without automatic replay; a deliberate retry may create a
  second child. Unsafe historical specs remain ineligible.
- The Goal panel shows an honest empty state, the guard fails on a reworded refusal and stale
  manifest entry, and the required scoped/quick verification is green.

## 14. Stop conditions

- If no live same-workspace locator is available, create an Action session only through its separate `SessionCreate` authorization; if that gate denies, stop without RunRerun or manifest access.
- Any RunRerun authorization denial must happen before handler dispatch and must not read the manifest/run store or reveal run existence/origin.
- After authorization, a locator/source row or runtime is missing/deleted/unreadable, or its canonical project/workspace binding is unresolved/mismatched: fail closed before the next lookup/submission. Do not substitute a different project/session.
- If SessionCreate succeeds but RunRerun is denied, or SessionCreate persists then returns error/unknown, retain the empty Action session and report it per the recorded owner disposition; do not delete it, invent cleanup, or automatically retry. If the report cannot name the locator id because creation outcome is unknown, say that an action session may remain.
- If the final live-binding recheck cannot be placed immediately before submission, or its remaining
  delete/admission race cannot be accepted under ADR-0093, stop and escalate rather than claiming
  serialization. Do not add automatic retries or promise idempotency.
- Historical test argv requires credential recovery or broader run kinds/paths than the existing
  validator supports: stop; do not reconstruct secrets or widen the validator.
- A tui-test receipt cannot be produced in the isolated home: report the exact run, do not replace it
  with a unit test. The refusal-manifest constructor set must also cover all emitting surfaces.

## 15. Closure evidence required

- The rewritten guard/self-test output and refusal manifest.
- WP-B tests proving the descriptor stays `ViaSession + AgentInvoke`; denied authorization precedes and prevents manifest/run-store/origin reads; history workspace and same-workspace locator propagation; Action-session creation authorization; post-gate locator/source runtime binding and canonical project equality; recorded-source precedence; no-origin locator fallback; final live-binding recheck; in-flight reservation before create; retained-and-reported behavior for denied/ambiguous create residue (known id vs unknown outcome); and the residual delete/admission race without claiming serialization.
- A protocol assertion that no source-session id is returned and a live tui-test receipt that reruns
  an eligible historical test from project history with no active TUI session.
- One receipt per work package, a test-per-site map for all seven literals, and closure record
  `plans/closure/sessionless-ide-surface-corrective/006-status.md` with F2 discharged and F3/F4
  dispositioned.

## 16. Handoff notes

- Re-derive the seven refusal literals and source contracts at handoff; this draft was reviewed
  against HEAD `8e8af4aa3386c2f474d68e30128d02c56a3aeab0` plus a dirty working tree. The reviewable
  S007 candidate branch carries no S006 code; the mixed worktree's partial S006 edits predate
  ADR-0093 and must not be copied wholesale. Establish the implementation baseline from the
  accepted candidate before editing, and preserve unrelated work in the mixed tree.
- ADR-0093 was accepted by the owner on 2026-12-14 ("Accept ADR-0093; proceed"); the owner disposition of the empty unlisted Action-session side effect is recorded 2026-12-14 ("Retain and report it": retain and report, no automatic cleanup or retry, in-memory in-flight marker only). The implementation baseline is the isolated candidate branch; keep the mixed worktree untouched. Keep roadmap, registry, and ADR index aligned. Other S006 work packages remain as scoped.
- Preserve all unrelated LSP/config/TUI work in the dirty worktree. Do not touch
  `FormatterRule::extensions` or any other LSP schema field while editing the refusal guard or shell
  path; that work is a separate line.
- The existing guidance-copy tests are evidence to rewrite, not delete. Do not claim implementation
  verification from this planning-only change.

## Source verification

2026-12-12 — independently checked `operation_descriptor`, request-session scope resolution, the
`RunRerun` handler and validator, session tombstone/live-read behavior, the lock-free durable binding
helper, submission-key handling, and best-effort origin attribution. ADR-0093 remains proposed; owner
acceptance is not recorded.

2026-12-12 (authority reconciliation follow-up) — rechecked the current TUI rerun caller, history
`RunList` workspace/route, `RunSummaryDto.workspace_id`, daemon request-scope resolver/handler,
validator, `SessionStore::get` deleted-row filter, canonical `ProjectStorage::session_binding` /
`workspace_binding`, and the work order. Updated WP-B so recorded origins take precedence and are
checked before authorization; no-source/no-active authority remains unresolved, so S006 remains
proposed and not ready for handoff.

2026-12-12 (authorized locator reconciliation) — rechecked authorization-before-dispatch, the `SessionCreate` / `RunRerun` descriptors and create side effects, runtime binding, TUI history workspace capture and rerun in-flight handling, validator, deleted-filtered `SessionStore::get`, and canonical `ProjectStorage` bindings. WP-B now authorizes a same-workspace locator before every manifest/origin read, then binds and verifies a recorded source as effective validator/child identity; no-origin uses the locator. S006 remains proposed pending owner disposition of an empty unlisted Action session after separate-gate denial or ambiguous create completion.

2026-12-14 (owner manifest-policy decision) — the owner authorized a sanctioned manifest writer to update both disposition manifests to match current source. Both guard scripts now expose `--write --decisions FILE` with self-tests; the mixed worktree's toast and refusal manifests were reconciled and both live guards and self-tests pass. S006 remains proposed pending its separate rerun/session-residue decision, which this decision does not settle.

2026-12-14 (owner residue disposition) — recorded the owner's answer "Retain and report it" to the empty Action-session residue question. The plan now states retention and reporting for a locator left after a denied RunRerun or ambiguous/persist-then-error SessionCreate; no cleanup or automatic replay is assumed. ADR-0093 remains proposed pending owner acceptance, and S006 remains not ready for handoff.

2026-12-14 (owner acceptance) — recorded the owner's instruction "Accept ADR-0093; proceed". ADR-0093 is accepted, S006 is active on the isolated candidate branch, and the handoff gate is satisfied; implementation and closure verification remain outstanding.

2026-12-15 (closure) — verified on candidate HEAD `a7c1204cf` (source identical to `3c5078a58`): implementation `3c5078a58` covers WP-A–G, the closure record `006-status.md` records WP-A–G evidence and the seven-literal map, refusal guard 104 observed/119 recorded, toast guard 556/55/644, quick 148/0 in 76.7s, and independent re-acceptance returned PASS. S006 is closed.
