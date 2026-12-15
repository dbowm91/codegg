# Sessionless IDE surface corrective Milestone S006 — Closure Status

Status: closed 2026-12-15 (implementation commit `3c5078a58`; receipt `s006-live-r1`;
independent re-acceptance PASS on candidate HEAD `a7c1204cf`; one base-recorded scoped failure
carried forward, see §4.2)

This is the §15 closure record for the S006 plan. It records the actual outcome: the seven
session-named refusal literals are removed or recorded as tombstones, the manifest-backed guard
replaces the fragment deny-list, ADR-0093's rerun authority is implemented, S001's F2 is
discharged, and the five required live surfaces are framed. It also records what is not green.

Source implementation plan:

- `plans/implementation/sessionless-ide-surface-corrective/006-session-refusals-name-data.md`

Source subsystem roadmap:

- `plans/subsystems/sessionless-ide-surface-corrective-addendum.md` §2 (I1, I2), §7, §12

Authorizing decisions:

- `plans/adrs/ADR-0085-actions-bind-a-session-on-demand.md` (accepted 2026-12-10)
- `plans/adrs/ADR-0093-historical-test-reruns-use-source-session-authority.md` (accepted
  2026-12-14 on "Accept ADR-0093; proceed")

Predecessor record:

- `plans/closure/sessionless-ide-surface-corrective/001-status.md` — findings F2 (Goal panel),
  F3 (stub ladders) and F4 (frame coverage)

Owner disposition: 2026-12-14 — "Retain and report it" for the empty unlisted Action-session
locator left after a denied `RunRerun` or an ambiguous/persist-then-error `SessionCreate`.

Baseline: the isolated candidate branch `work/s007-reviewable-candidate-20261214` at
`/Users/davidbowman/projects/codegg/.worktrees/s007cand`, based on
`8e8af4aa3386c2f474d68e30128d02c56a3aeab0`. S006 implementation is commit
`3c5078a58675d9c06a35b02a41d8bc779b244a4a` (44 files, 6,214 insertions, 410 deletions), on top of
`96b56b0f6` (ADR-0093 acceptance/activation) and `a2ffc9897` (residue disposition). The mixed
worktree `feat/auto-20261128-eff72923` was preserved untouched and is not the review path.

Receipt id: `s006-live-r1`, package
`plans/closure/sessionless-ide-surface-corrective/receipts/s006-live-r1/` (README, provenance,
driver, provider, and `reload`/`share`/`shell`/`goal`/`rerun` surface directories).

## 1. Executive finding

The session-named refusal class is gone from the S006 surface and is now gated as a recorded
disposition class rather than a nine-fragment deny-list. The guard reads
`docs/refusal-disposition.toml`, reports **104 observed sites / 119 recorded entries**, and its
`--self-test` injects direct and deferred classification, binding/subject errors, reworded copy,
stale entries, tombstones and the sanctioned writer. The toast guard remains green
(**556 sites across 55 files / 644 entries**; 14-case self-test).

The five required live surfaces pass from a clean committed candidate and clean tracked tree:
`/reload skills` publishes assets with zero sessions; `/share` opens the session chooser with
zero sessions; `!!cmd` auto-promotes staged shell output and leaves one retained Action session;
the Goal panel states `Nothing to show. / the current project has no goal` instead of a
never-finished load; and `/test history` reruns a completed Test run from a sessionless second
HOME, producing a child run whose manifest records its parent and exactly one retained Action
locator.

The milestone also records a verification exception rather than hiding it: `scripts/verify.sh
quick` is green (148/0, 85.5s), but the scoped tier's test stage stops on two failures documented
in the base record — the same `session_prompt_submit_duplicate_while_active_rejected` trust-fixture
failure and the load-sensitive `poolless_standalone_human_shell_uses_registered_workspace`, which
passes when run alone at this HEAD. Neither is on an S006 path; §4.2 records the measurement and
the precedent. The scoped-green wording in §13 is therefore **partially met** and is not restated
as green.

## 2. Work-package evidence

| WP | Change | Tests | Live evidence | Result |
|---|---|---|---|---|
| A — `/reload` project-scoped | `commands/agents.rs::refresh_assets_for_session` drops the session branch; the internal trigger sends `session_id: None` | `reload_without_a_session_refreshes_the_selected_project_scope` | `reload/`: `Runtime assets published (generation 1)`, session count 0 before/after | met |
| B — history/rerun authority | `commands/run_rerun.rs` history dialog carries the validated workspace; same-workspace reuse or Action locator; `src/core/daemon_jobs.rs::handle_jobs_request` `RunRerun` arm checks locator/source runtime and canonical bindings before manifest lookup and rechecks before submission | 14 TUI tests (below) + 16 `core_daemon::run_rerun` tests | `rerun/`: parent `924397e8…` complete, `r` accepted, child `c2994f3d…` complete with `rerun.parent_run_id`, one Action locator | met |
| C — shell promotion binds; standalone names transport | `commands/shell.rs::handle_shell_include` routes through `session_seam::with_session` with `PromoteShellOutput`; `submit_shell_ask_standalone` names the connection/transport | `shell_include_without_a_bound_session_defers_promotion`, `automatic_shell_promotion_without_a_bound_session_defers_promotion`, `standalone_shell_ask_refusal_names_the_transport` | `shell/`: output `S006_SHELL_PROMOTE_OK`, staged toast, one Action session | met |
| D — session verbs open the chooser | `commands/sessions.rs::dispatch_share`/`dispatch_unshare`/`dispatch_export` call the session chooser on the no-session path | `share_opens_the_session_chooser_without_a_bound_session`, `unshare_opens_the_session_chooser_without_a_bound_session`, `export_opens_the_session_chooser_without_a_bound_session` | `share/`: `Sessions` chooser with `sort:`/`scope:`, no session | met |
| E — manifest + guard | `docs/refusal-disposition.toml`, rewritten `scripts/check_no_session_named_refusals.py`, writer `--write --decisions FILE`, self-test fixtures | guard `--self-test` (one fixture per disposition, reworded refusal, stale entry, tombstones, writer); `--report` one line per recorded disposition | `evidence/s006-refusal-manifest/`, `evidence/s006-toast-manifest/`, final logs under `evidence/s006-final-verification/` | met |
| F — Goal panel learns the absence | `commands/goals.rs::apply_goal_operation_finished` publishes `PlaceholderState::Empty("the current project has no goal")` on a completed empty read | `an_empty_goal_read_settles_the_goal_panel_in_place`, `a_live_goal_read_keeps_the_panel_loading` | `goal/`: `Nothing to show.` + scope; no `Loading Goal`/`It opens here when it arrives.` | met |
| G — receipts | driver and package under `receipts/s006-live-r1/` | — | 21 SVG frames, 62 text/JSON observations; provider log 11 `GET /v1/models`, no completions | met |

## 3. The seven literals and the test-per-site map

Every one of the seven literals named by the plan and §3 of the work order is a recorded
`removed` disposition (tombstone) in `docs/refusal-disposition.toml`; the replacement path is
exercised by the named test.

| # | Site | Old literal | Replacement path | Test |
|---|---|---|---|---|
| 1 | `commands/agents.rs::refresh_assets_for_session` | `Cannot refresh assets without an attached session` | `AssetRefresh` with the selected project/workspace and `session_id: None` | `reload_without_a_session_refreshes_the_selected_project_scope` |
| 2 | `commands/run_rerun.rs::start_run_rerun` | `A bound session is required to rerun this run` | history workspace carried; same-workspace session or Action locator; `RunRerun` stays `ViaSession + AgentInvoke` | `same_workspace_session_is_reused_for_selected_history_workspace`, `mismatched_bound_session_creates_action_locator_in_selected_workspace`, 16 `core_daemon::run_rerun` tests |
| 3 | `commands/shell.rs::handle_shell_include` | `Choose an existing conversation before promoting shell output; it remains private until then` | `with_session(PromoteShellOutput)`; the seam binds and drains | `shell_include_without_a_bound_session_defers_promotion`, `automatic_shell_promotion_without_a_bound_session_defers_promotion` |
| 4 | `commands/shell.rs::submit_shell_ask_standalone` | `Cannot submit shell question without a session connection; evidence remains in the composer` | refusal names the missing daemon/remote channel; evidence stays in the composer | `standalone_shell_ask_refusal_names_the_transport` |
| 5 | `commands/sessions.rs::dispatch_share` | `Choose an existing session in /sessions to share` | opens the session chooser | `share_opens_the_session_chooser_without_a_bound_session` |
| 6 | `commands/sessions.rs::dispatch_unshare` | `Choose an existing session in /sessions before unsharing` | opens the session chooser | `unshare_opens_the_session_chooser_without_a_bound_session` |
| 7 | `commands/sessions.rs::dispatch_export` | `Choose an existing session in /sessions before exporting` | opens the session chooser | `export_opens_the_session_chooser_without_a_bound_session` |

The rerun replacement is additionally covered by the TUI members
`history_response_filters_non_test_runs`,
`history_response_rejects_different_workspace_identity`,
`history_completion_mounts_workspace_scoped_selector`,
`history_load_times_out_with_visible_error`,
`history_load_coalesces_duplicate_request`,
`history_completion_drops_when_active_view_changed`,
`session_create_denial_stops_before_rerun_and_coalesces_parent`,
`rerun_denial_after_action_create_reports_retained_locator_without_retry`,
`action_create_persist_then_error_reports_uncertain_residue`,
`uncertain_rerun_keeps_marker_and_reports_retained_locator`,
`test_history_command_loads_and_rejects_extra_arguments`, and by the daemon members
`run_rerun_operation_descriptor_stays_session_scoped_agent_invoke`,
`locator_authorized_rerun_binds_locator_and_submits_safe_child`,
`recorded_source_session_takes_precedence_over_locator`,
`deleted_recorded_source_refuses_without_child_or_identity_leak`,
`recorded_source_bound_to_other_workspace_refuses_without_child`,
`unresolved_recorded_source_binding_refuses_without_child`,
`deleted_locator_refuses_before_manifest_lookup`,
`locator_bound_to_other_workspace_refuses_before_manifest_lookup`,
`unresolved_workspace_binding_refuses_before_manifest_lookup`,
`missing_or_empty_locator_refuses_without_manifest_lookup`,
`secret_dependent_history_refuses_secret_reacquisition_required`,
`locator_deleted_after_manifest_read_refuses_before_submission`,
`empty_recorded_source_refuses_closed`,
`missing_parent_run_refuses_missing_spec_after_authority_checks`,
`viewer_denial_precedes_manifest_read_and_does_not_leak_run_identity`, and
`protocol_responses_omit_recorded_source_session_identity`.

## 4. Verification executed

All commands below were run on the committed candidate tree at `3c5078a58` after the final
binary build. Logs for the focused tests and guards are committed under
`plans/closure/sessionless-ide-surface-corrective/evidence/s006-final-verification/`; the receipt
run's own provenance and logs are under `receipts/s006-live-r1/`.

### 4.1 Green checks

| Check | Result |
|---|---|
| `cargo test -p codegg-tui --lib -- rerun` | **14 passed; 0 failed** (3.02s) |
| `cargo test --test core_daemon -- run_rerun` | **16 passed; 0 failed** (3.05s) |
| `cargo test --test scheduler_jobs -- rerun` | **0 selected; 0 failed** — the plan's filter matches no scheduler member; rerun job submission is covered by the `core_daemon` members above |
| `python3 scripts/check_no_session_named_refusals.py` | `refusal-disposition ok: 104 observed site(s), 119 recorded entry(ies)` |
| `python3 scripts/check_no_session_named_refusals.py --report` | one line per recorded disposition (see `refusal-guard-report.log`) |
| `python3 scripts/check_no_session_named_refusals.py --self-test` | passed: direct/deferred classification, binding, subjects, rewording, stale entries, tombstones, test exclusion, sanctioned writer |
| `python3 scripts/check_toast_disposition.py` | `toast-disposition ok: 556 site(s) across 55 file(s), 644 entr(ies)` |
| `python3 scripts/check_toast_disposition.py --self-test` | passed (14 cases) |
| `python3 scripts/check_authorization_matrix.py` | all invariants verified |
| `python3 scripts/check_audit_coverage.py` | all invariants verified |
| `python3 scripts/audit_legibility.py` | passed |
| `python3 scripts/check_doc_budget.py` | passed |
| `python3 scripts/check_comment_budget.py` | passed |
| `python3 scripts/check_test_portfolio.py` | passed: 19,372 functions, ceiling 19,372, banked 2026-12-15 at `96b56b0f62c1` |
| `scripts/verify.sh quick` | **148 guards passed, 0 failed in 85.5s** (log `evidence/s006-final-verification/verify-quick.log`); rerun after the closure edits at final HEAD: **148/0 in 77.5s** (log `evidence/closure-final/verify-quick.log`) |

### 4.2 The scoped tier's measured stop

`scripts/verify.sh scoped 8e8af4aa3386c2f474d68e30128d02c56a3aeab0` ran on 2026-12-15
(log `evidence/s006-final-verification/verify-scoped.log`). The guard tier passed. The test stage stopped at
**1,302 passed, 2 failed, 12 skipped** (1,304 of 18,847 selected):

1. `core::daemon::tests::session_prompt_submit_duplicate_while_active_rejected` —
   `agent_trust_unanswered`. This is the pre-existing trust-fixture failure documented at base
   `d087bfb49` in `005-status.md` §4.2; it fails the same way when run alone at this HEAD. The
   test never reaches its duplicate-submit assertion because the trust gate answers first. It is
   not an S006 path and S006 did not change the trust gate or this test.
2. `core::daemon::tests::poolless_standalone_human_shell_uses_registered_workspace` —
   `standalone shell output was not delivered` after its 25s window. Run alone at this HEAD it
   **passes in 0.143s**; `005-status.md` §4.1 records this member as load-sensitive with a
   24-second delivery window. It is not S006's path.

The scoped test tier is therefore **not green**. S006's own surface is green (the tables above and
the five receipts), and this record follows the repository's base-failure precedent rather than
claiming a green scoped tier. The plan's §13 "required scoped/quick verification is green" is
recorded as **partially met**: quick green, scoped guard tier green, scoped test tier stopped on
the two base-recorded failures. No test was skipped or changed to make this record.

### 4.3 What was not run

`scripts/verify.sh full` was not run, per the plan's instruction. No workspace sweep beyond the
scoped selection is claimed. The two receipt-host facilities (`codegg-sandbox-helper` and host
`RUSTUP_HOME`) are recorded in `receipts/s006-live-r1/provenance.txt`; without them the fresh
runtime's sandboxed process and `cargo test` dispatch fail before the product path runs.

## 5. Receipt provenance

- Package: `plans/closure/sessionless-ide-surface-corrective/receipts/s006-live-r1/` with
  `README.md`, `provenance.txt`, `driver/run-s006-live-r1.sh`, `provider/mock_provider.py`
  and five surface directories.
- Captured 2026-12-15 from `2026-12-15T02:16:16Z` to `02:16:48Z` on HEAD
  `3c5078a58675d9c06a35b02a41d8bc779b244a4a`; clean tracked tree, `git_diff_stat_lines=0`,
  `git_status_sha256=d80f61a4…`, only this package untracked at run time.
- Binary `target/debug/codegg` SHA-256
  `ad5c91bfb3dc63b8229400265a0e477a511ff5ddf1e553653b27af855b495d5b` (521,817,872 bytes);
  sandbox helper SHA-256
  `8c47d91ea718436127a1980f2899ae7e15643f8b6e878f68bc67d455c901219d`.
- Isolation: per-surface `HOME`, `CODEGG_DAEMON_HOME`, `CODEGG_TUI_CONFIG` and never-seen
  workspaces under `target/s6r`; tui-test home `target/t6`; owner catalog/trust and
  `~/.codegg/sessions.db` untouched. Provider is a loopback-only mock with a dummy token; its
  request log contains 11 `GET /v1/models` and no chat completions.
- The Goal surface's one retained Action session and the rerun surface's one retained Action
  locator are seam behavior under ADR-0085/ADR-0093, reported rather than cleaned up, in line with
  the owner's "Retain and report it" disposition.

## 6. Findings F2–F4

- **F2 — discharged.** The Goal panel's completed empty read now publishes
  `PlaceholderState::Empty("the current project has no goal")`; the body reads
  `Nothing to show.` with the scope, and a live read still shows `Loading Goal` (unit test
  `a_live_goal_read_keeps_the_panel_loading`). The live Goal frame is in `receipts/.../goal/`.
- **F3 — carried as informational.** The synthetic provider publishes no capability catalog, so
  model ladders remain the fallback set. S006 does not own the provider catalog; the receipt does
  not claim a populated ladder.
- **F4 — dispositioned.** The five surfaces S006 owns are now frame-proven: `/reload`,
  `/share`, shell promotion, the Goal panel and history rerun. The sessionless Control panel is
  outside S006's five-surface list and remains covered by seam tests, as S001 recorded; this record
  does not claim a Control frame.

## 7. Invariant and security review

- I1/I2: no production refusal in the S006 surface names a missing session. The seven old literals
  are tombstones with a rule naming the surface that now states the condition; the guard reports
  one line per recorded disposition and fails on a reworded or stale entry.
- ADR-0093 ordering: `RunRerun` authorization remains `ViaSession + AgentInvoke` and dispatches
  before the handler; the handler reads no manifest/run-store/origin data on denial. The TUI
  carries the history workspace and never sends `session_id: None`.
- Post-gate binding: the locator's runtime workspace and canonical project/workspace bindings are
  checked before lookup; a recorded source is deleted-filtered, canonically checked and bound as
  the effective validator/child identity; the final live recheck precedes submission.
- Residue: a denied `RunRerun` after a successful `SessionCreate`, or a persist-then-error /
  uncertain create, retains and reports the empty unlisted Action locator (known id or
  uncertain-outcome wording); there is no automatic cleanup or retry. The in-flight marker is
  in-memory only.
- No source-session id is exposed by `RunList`/`RunSummaryDto`; no direct-project rerun
  authorization, owner equality, submission key, durable idempotency or deletion/admission
  serialization was added. The residual delete-after-final-check race is stated, not papered over.
- No manifest was hand-edited: the refusal and toast manifests were written by their sanctioned
  `--write --decisions FILE` paths from reviewed decisions. No guard was weakened. The mixed
  worktree was not touched.

## 8. Roadmap disposition

S006 is closed 2026-12-15 after independent re-acceptance (§9). Its predecessor S001's F2 is
discharged; S005 already closed F1. S007 was the last acceptance condition for S002 and is closed
by `plans/closure/sessionless-ide-surface-corrective/007-status.md` on the same candidate with
the `s007-live-r4` receipts, and S002 is closed by
`plans/closure/sessionless-ide-surface-corrective/002-status.md`. The roadmap row, registry rows
and addendum §12 point at this record and the `s006-live-r1` package.

## 9. Independent re-acceptance and closure (2026-12-15)

A fresh independent verifier reviewed candidate HEAD `a7c1204cf` (source identical to
`3c5078a58`), the `s006-live-r1` package and this record on 2026-12-15. Verdict: **S006 PASS to
close**, S007 PASS to close, S002 PASS ready to close; no blocker or high finding. It
independently reran the TUI rerun suite (14 passed), the core daemon rerun suite (16 passed), both
disposition guards and their self-tests, the core trust matrix (9 passed), and inspected the guard
implementation, manifest history, ADR-0093 ordering in `src/core/daemon_jobs.rs`, and the r2/r3
receipt immutability.

Findings and their disposition on closure:

- **Scoped tier not green (medium, recorded).** Accepted as the base-failure exception in §4.2:
  `session_prompt_submit_duplicate_while_active_rejected` fails alone at this HEAD with
  `agent_trust_unanswered` (`evidence/s006-final-verification/scoped-failure-duplicate-submit.log`)
  and `poolless_standalone_human_shell_uses_registered_workspace` passes alone in 0.06s
  (`scoped-failure-poolless-shell.log`); the focused S006 suites pass. The verifier recommends a
  `--no-fail-fast` sweep before merge; it was not run here, and the scoped tier is not claimed
  green.
- **Registry/addendum wording (medium).** §8 previously said the rows were updated before they
  were; they are updated in the closure commit alongside this record.
- **Rerun tombstone rule text (low, retained with correction).** `docs/refusal-disposition.toml`
  records the `start_run_rerun` tombstone with the rule "Rerun now defers through the session
  seam, which binds a session for the action." That describes the wrong mechanism: ADR-0093 keeps
  `RunRerun` at the action path (`ViaSession + AgentInvoke`), and the TUI either reuses a
  same-workspace session or reserves an Action locator; it does not enter the deferred seam. The
  guard's sanctioned writer (`--write --decisions FILE`) carries `removed` entries unchanged and
  rejects `retire` decisions for them, so there is no sanctioned path to reword a tombstone; the
  manifest was not hand-edited. This paragraph is the correction of record.
- **Guard scan scope (info).** The manifest-backed refusal guard scans `crates/codegg-tui/src`
  only (the fragment guard it replaced also scanned `src/`). The refusal sinks live in TUI
  constructors, the closed constructor set the guard enforces; no production refusal site is
  claimed outside that tree.

The `--no-fail-fast` recommendation is recorded as a pre-merge recommendation, not a closure
condition. No guard was weakened, no manifest was hand-edited, and the mixed worktree was not
touched. A final `scripts/verify.sh quick` after the closure edits exited 0 at **148/0 in 77.5s**
(`evidence/closure-final/verify-quick.log`); an initial run of that gate caught a
`registry_longest_row` legibility overage from the updated S001 registry row, which was resolved
by shortening the row rather than raising the banked ceiling.

## Source verification

2026-12-15 — verified against the committed candidate `3c5078a58675d9c06a35b02a41d8bc779b244a4a`:
`crates/codegg-tui/src/commands/agents.rs::refresh_assets_for_session`,
`crates/codegg-tui/src/commands/run_rerun.rs::{start_test_run_history, start_run_rerun,
request_run_rerun, create_locator_and_rerun}`,
`crates/codegg-tui/src/commands/shell.rs::{handle_shell_include, submit_shell_ask_standalone}`,
`crates/codegg-tui/src/commands/sessions.rs::{dispatch_share, dispatch_unshare, dispatch_export}`,
`crates/codegg-tui/src/commands/goals.rs::apply_goal_operation_finished`,
`src/core/daemon_jobs.rs::handle_jobs_request` (`RunRerun` arm),
`docs/refusal-disposition.toml`, `scripts/check_no_session_named_refusals.py`, the live guard
and self-test outputs, the focused test logs, `scripts/verify.sh quick` and the scoped log, and
the `s006-live-r1` provenance/frames/DB observations. Re-derive symbols before relying on any
line or count; the package's `provenance.txt` is authoritative for its own run.
