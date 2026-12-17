# Harness Usability and Provider Resilience Milestone 009 — Closure Status

Status: closed 2026-12-17 (documented 5-iteration stop)

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Accepted ADRs: `plans/adrs/ADR-0094-embedded-eggpass-oauth-provider-connections.md`, `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`, `plans/adrs/ADR-0097-sandbox-scoped-approval-policy-and-live-mode-changes.md`, `plans/adrs/ADR-0098-unbounded-execution-budgets-with-opt-in-caps.md`, `plans/adrs/ADR-0099-lax-provider-inactivity-defaults-and-stream-activity.md`.

Implementation commits for the corrective sequence: `65c9cddef` (M014–M018), `0cd933953` (M019) with doc citation sync `2d3f0a683`, `0d0034891` (M020–M023), `2641db10c` (M024–M032).

Live receipts root: `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/`.

## 1. Executive finding

Plan 009 is closed under the plan's allowed 5-iteration outcome: **a documented 5-iteration stop**, not a no-apparent-issues result. Work packages A, B and D passed with isolated live OpenScale `deepseek/deepseek-v4.1-flash` max-reasoning receipts. Work package C ran all five permitted iterations of the exact `agentfindings` prompt: iterations 1–4 completed and produced `agentfindings.md`; each report was reviewed and its findings converted into bounded corrective milestones M014–M032, implemented, tested and committed. Iteration 5 ran at clean `2641db10c` with M024–M032 in the binary, completed 260 ledger rows at `deepseek/deepseek-v4.1-flash|max`, and then ended on a terminal provider `stream_interrupted` error after three consecutive pre-output retries on 2026-12-17T21:52–21:56Z; it wrote no `agentfindings.md`. The five-iteration cap is reached, so no further live iteration is permitted.

All milestones M001–M032 are closed and the roadmap/subsystem status is closed. Deferred iteration-4 P2/P3 findings are recorded in §10 rather than silently dropped; iteration-5 artifacts give live evidence for M025, M026 and M031 and no error for M024, while M027–M030 and M032 rest on focused tests because the iteration ended before their paths were exercised.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| Isolated OpenScale connection with `deepseek/deepseek-v4.1-flash` at max reasoning displayed truthfully | WP A receipt `wp-a-connection/verdict.txt` at `03a3dbb24`: `connection_created=true`, `catalog_contains_deepseek=true`, `reasoning_max_selected=true`, `display_shows_deepseek=true`, one live turn `ok` at `deepseek/deepseek-v4.1-flash|max`, `LEAK_FILES=none` | pass | Receipt predates M012/M013 code changes; see §10 |
| Real subagents conduct workspace work and orchestrators supervise them; no default wall-clock or execution-budget stop prevents completion | WP B attempt 4 receipt at `f3c09ff4d`: four completed turns (110,667/100,596/75,468/15,152 ms), worker wrote `outputs/subagent-report.md` + `outputs/subagent-data.json` (sum 42, marker `S009_SUBAGENT_OK`), slow child cancelled, replacement completed, three terminal notices delivered and injected, 13 task calls, 30 ledger rows `ok` at `deepseek/deepseek-v4.1-flash|max`, zero timeout/stop lines | pass | WP B receipts attempt 1–3 preserved as failed; its attempt-4 log still shows FK logging noise corrected by M016 and absent from iteration-3+ logs |
| Exact `agentfindings` prompt completes and yields `agentfindings.md`; issues fixed and rerun up to 5 times until no apparent issues or the iteration limit is reached and reported | Iteration receipts 1–5 under `wp-c-agentfindings/`; iterations 1–4 produced reports and corrective milestones M014–M032; iteration 5 reached the 5 of 5 cap and ended on a provider error with no report | pass (iteration-limit outcome) | Five iterations used; stop is a documented 5-iteration stop, not "no apparent issues" |
| Mid-turn `/approval` change is observed effective during a live turn | WP D clean attempt 4 receipt at `149615625`: `initial_interactive_policy=true`, `turn_active_before_change=true`, `yolo_confirmed_mid_turn=true`, `status_updated_to_yolo_during_turn=true`, `live_tool_auto_allowed=1`, `live_marker_returned=1`, three ledger rows `ok` at `deepseek/deepseek-v4.1-flash|max`, zero timeout lines, `LEAK_FILES=none` | pass | Attempts 1–3 preserved; clean attempt follows M011 preference-revision fix; predates M012/M013 |
| OpenScale key never written to tracked files, logs, screenshots or committed provenance | Every WP receipt and every WP C iteration verdict records `key_leak_audit=LEAK_FILES=none`; driver extracts key at runtime from the work order; isolated `HOME`/`CODEGG_DAEMON_HOME`/`CODEGG_TUI_CONFIG` per run | pass | Key never printed or copied in this closeout |
| Corrective plans from agentfindings are reviewed/implemented, not ignored | M014–M018 and M019 (ADR-0099) closed after iteration 1–2; M020–M023 closed after iteration 4 confirmed them; M024–M032 closed in `plans/closure/harness-usability-and-provider-resilience/024-status.md` through `032-status.md` | pass | Deferred items listed in §10 |
| Each iteration records model, reasoning level, YOLO/approval mode, timestamps, outcome and artifact paths; failures reported honestly | `verdict.txt` and `provenance.txt` per iteration/WP; failed attempts preserved as `*-failed`/interrupted directories with original receipts untouched | pass | Iteration 5 receipt preserved as failed with `unrecovered_failed_rows=3` |

## 3. Work package and iteration history

### Work package A — connection and display proof

- Receipt: `receipts/009-live-acceptance/wp-a-connection/` at `03a3dbb24`; earlier failed attempts preserved as `wp-a-connection-attempt1-failed` and `wp-a-connection-attempt2-failed`.
- Verdict: connection created, catalog lists the DeepSeek model, reasoning cycled to max in 3 steps, display shows DeepSeek and not GLM, a live turn completed `ok` at `deepseek/deepseek-v4.1-flash|max`, zero timeout lines, `LEAK_FILES=none`. Connection probe and `m011-corrective` receipts are preserved alongside.

### Work package B — real subagent/orchestrator proof

- Failed attempts 1–3 preserved under `wp-b-subagent-attempt1-failed` … `attempt3-failed`; attempt 3 exposed the child-approval hang (M012) and a pre-output provider stream error mapped as permanent (M013).
- Clean attempt 4 at `f3c09ff4d` (binary sha256 `d1bac87a…`): four completed turns in 110,667 / 100,596 / 75,468 / 15,152 ms; worker wrote `outputs/subagent-report.md` and `outputs/subagent-data.json` (sum 42, marker `S009_SUBAGENT_OK`); slow child cancelled and replacement completed; all three terminal notices delivered and injected; 13 task calls spanning spawn/wait/get/status/message/cancel; 30 ledger rows all `ok` at `deepseek/deepseek-v4.1-flash|max`; zero timeout/stop lines; `LEAK_FILES=none`.
- The attempt-4 daemon log still contains `FOREIGN KEY constraint failed` lines for tool-call events; M016 addressed delegated child row creation before events and iteration-2/3 logs contain no such warnings.

### Work package C — exact agentfindings iterations (5 of 5 used)

| Iteration | Baseline | Submitted → terminal (UTC) | Wall ms | Outcome | Ledger rows | `agentfindings.md` | Correctives produced |
|---|---|---|---|---|---|---|
| preserved failed attempts 1–4 | — | — | — | interrupted / launch-failed / scratch-symlink-failed / interrupted | — | — | Recorded failures only; iteration-1 sanity runs preceded the successful run |
| 1 | `b2a08b80a` | 02:26:28 → 04:16:06 | 6,577,589 | completed, `ttfs_ms=26000` | 138 | 10,876 bytes sha256 `76a917c6fe4cc2786ad2db060bcc1a4ec1d05482db96bf342cb6e5ee01f7c8df` | M014–M018 |
| 2 | `65c9cddef` | 06:52:26 → 10:06:15 | 11,628,821 | failed, 1 unrecovered failed row, 9 timeout log lines | 258 | none | M019 + ADR-0099 (lax 1,800,000 ms bounds, `StreamActivity`) |
| 3 | `2d3f0a683` | 11:31:20 → 12:00:59 | 1,778,235 | completed, `ttfs_ms=53000` | 174 | 34,222 bytes sha256 `79edff3d973af79980dd11e63ffabedfcc8da4e7ae911560118806ac527e4956` | M020–M023 |
| 4 | `f979659ba` | 13:53:23 → 15:34:58 | 6,094,533 | completed, `ttfs_ms=19000` | 298 | 36,569 bytes sha256 `22ba4ae0662831b2e9f0fd33abf0b955bfdc2b3ccb2b9d6e572965b29b4f819a` | M024–M032 |
| 5 | `2641db10c` | 19:28:36 → 21:56:40 | 8,884,155 | failed, 3 unrecovered failed rows, `ttfs_ms=40000` | 260 | none | None: 5-iteration cap reached; deferred items recorded in §10 |

Iteration-5 detail: the agent completed 8 of 11 todos and had not yet written the report when three consecutive provider attempts failed before visible output with `error_class=stream_interrupted` at 21:52:06, 21:53:39 and 21:55:01 UTC, followed by a terminal failure at 21:56:33Z (`provider stream reported an error`). The turn admission ended `failed`, the final screen showed the error state with two subagents and jobs needing attention, and the receipt directory contains no `agentfindings.md`. The receipt is preserved untouched with `timeout_log_lines=0`, `stop_log_lines=0`, `LEAK_FILES=none`, and `runtime_preference_after=yolo||{"mode":"effort","level":"max"}`.

### Work package D — mid-turn /approval live check

- Failed attempts 1–3 preserved as `wp-d-live-approval-attempt1-failed` … `attempt3-failed`.
- Clean attempt 4 at `149615625` (binary sha256 `31dfd3fe…`): interactive initial policy, turn active before the change, YOLO confirmed mid-turn, status updated during the turn, live tool auto-allowed once, loopback proof marker returned, three ledger rows all `ok` at `deepseek/deepseek-v4.1-flash|max`, runtime preference `yolo|` revision 4, zero timeout lines, `LEAK_FILES=none`.

## 4. Verification executed

Plan-009 and corrective verification consisted of focused suites per milestone, `cargo check -p codegg --tests`, `scripts/verify.sh quick`, the planning/document guards, and the live receipts above. `scripts/verify.sh full` was not run per the work order.

- Focused tests for M014–M023 passed as recorded in closures 014–023 (including research 178, task snapshot/stall tests, tool_program, broker, and provider-turn tests).
- Focused tests for M024–M032 passed: `python_script` 222; `workspace_cache` 7; `tool::broker::tests::persisted_artifacts` 1; `test_runner` 165; `tool::verify` 9; `tool::deterministic` 23; `tool::apply_patch` 16; `tool::edit` 10; `tool::write` 14; `tool::disclosure` 9; `tool::bash::policy` 55; `tool::bash::process` 12; `tool::session_working_directory` 3; `tool::repo_map` 9; `tool::task` 32. `cargo check -p codegg --tests` passed.
- Full `cargo test -p codegg --lib` at `2641db10c`: 5,546 passed, 7 failed, all confirmed pre-existing at HEAD and outside these changes — five `core::daemon` trust-environment tests (`session_prompt_submit_duplicate_while_active_rejected`, `session_prompt_submit_resolves_selection_and_submits`, `the_start_command_is_dispatched_into_a_turn_admission`, `turn_started_emitted_on_submit`, `turn_submit_uses_injected_runtime`), `core::daemon_commands::tests::the_effect_table_is_closed`, and `tool_advisor::causal_frontier::tests::m003_checked_in_receipt_matches_recomputation`.
- `scripts/verify.sh quick` passed after banking the comment budget and test portfolio deliberately for M024–M032.
- Planning guards: `check_doc_budget.py`, `check_first_party_skills.py`, `check_planning_corpus_authority.py`, `check_work_plan_repository_binding.py`, `check_test_portfolio.py`, `check_comment_budget.py` and `cargo fmt --all --check` are run for this closure commit.
- Live evidence observed in iteration-5 run artifacts: `.codegg/.gitignore` contains the self-ignore pattern with `skills`/`agents`/`instructions.md` negations, `git status --short` shows only the agent's own files, `git check-ignore` resolves `.codegg/context_artifacts`, and the daemon log has no `submission key was reused` line (M024/M025); the `verify` artifact names the Cargo-only resolver (M026); `repo_map` output begins `[repo_map fallback] remote lookup failed (no_native_tree); local tree follows` (M031). No key leak was found in the 293-entry artifact store.

## 5. Invariant review

- The OpenScale key is extracted at runtime from the work order and never committed, printed, copied into tracked files, logs, screenshots or provenance; every receipt verdict records `LEAK_FILES=none`.
- Every live run used isolated `HOME`, `CODEGG_DAEMON_HOME` and `CODEGG_TUI_CONFIG` trees and a synthetic disposable workspace; owner runtime state and the pre-existing mixed worktree were not used.
- Each run records model, reasoning level, approval mode, timestamps, outcome and artifact paths; failed runs keep their receipts under distinct `*-failed`/interrupted directory names rather than overwriting prior evidence.
- Iterations stopped at the plan's five-run cap and are reported as a documented 5-iteration stop, not as "no apparent issues".
- Corrective plans from each `agentfindings.md` were reviewed, implemented and closed with dated closures; no finding was silently ignored.

## 6. Failure and recovery review

- Preserved failed driver attempts: WP A attempts 1–2, WP B attempts 1–3, WP D attempts 1–3, WP C iteration-1 attempts 1–4, and WP C iteration 2. Each failure was diagnosed to a code defect or environment fault, fixed by a registered milestone or driver correction, and rerun; receipts stayed intact.
- Iteration 2 failed after 3 h 14 min with `provider_stream_idle_timeout` while writing the report; ADR-0099/M019 raised setup/first-event/idle defaults to 1,800,000 ms and added content-free `StreamActivity`. Iteration 3 then completed in 1,778,235 ms with zero timeouts.
- Iteration 5 failed terminally on provider `stream_interrupted` after three pre-output retries on a long turn (260 ledger rows). This is recorded as an unresolved provider-side failure; `/retry` remains available and M013's pre-output retry path behaved as designed within its attempt budget, but no live iteration remains to retry the report.
- WP B and WP D failed attempts drove M012 (child approval inheritance/fail-closed human channel) and M013 (canonical pre-output stream error mapped to transient retry); both were confirmed in subsequent clean live receipts.

## 7. Migration and compatibility review

- Corrective milestones 010–032 are additive or bug-fixing; M024 stores an optional `submission_key` on `JobPayload::Python` with serde default/skip and retains the legacy `python:{source_hash}` matching fallback for old rows. M025 writes `.codegg/.gitignore` only when absent and never overwrites an existing file. No owner state, daemon database or config was migrated.
- Live environments are disposable and isolated under the workorder2 receipts tree or `/private/tmp`; no migration of owner state was performed.
- `/models` favorites, provider grouping and `Ctrl+p` cycling follow `plans/implementation/harness-usability-and-provider-resilience/008-model-display-and-picker.md` and its documented legacy-terminal deviation from `Ctrl+m`.

## 8. Security review

- Key-leak audit: every WP verdict and every iteration verdict records `LEAK_FILES=none`; iteration 5 grep found no `ghp_` or `sk-openscale-` in the persisted artifact store.
- The live driver reads the key from the work order at runtime and passes it only to the isolated config/connection path; never echoed, never committed, never written into tracked provenance.
- M025 additionally redacts large persisted tool artifacts before storage and derives hash/length/token counts from the redacted body; its live confirmation shows the self-ignoring `.codegg/.gitignore` and clean `git status` for runtime state.
- Isolated `HOME` differs from the owner home; the driver refuses to overwrite receipt/screenshot paths and records key-leak audit output per run.

## 9. Documentation and operations

- Closure records: this record plus `plans/closure/harness-usability-and-provider-resilience/010-status.md` through `032-status.md` (M001–M008, M010–M032 all closed).
- Architecture/product docs updated with dated `## Source verification` notes by the corrective milestones: `architecture/tool.md`, `architecture/test_runner.md` (Cargo-only resolver + Python test allowlist), `architecture/tool_programs.md`, `architecture/jobs.md`, `architecture/context-ledger.md`, `architecture/agent.md`, `docs/tools.md`; each closure record carries a dated source-verification line.
- Provenance receipts and verdicts are preserved under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/`; iteration-5's failed receipt is untouched.
- Planning records updated in this commit: `plans/registry.md`, `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`, the plan files (status closed), and the work order progress log.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| Iteration 5 ended on a terminal provider `stream_interrupted` after 260 `ok` ledger rows and wrote no `agentfindings.md`; 5 of 5 iterations used | medium (provider-side) | Recorded as documented 5-iteration stop; `/retry` remains available; no code defect identified in the retry path; no iteration remains under the plan cap |
| WP A and WP D receipts (WP A at `03a3dbb24`, WP D at `149615625`) predate M012/M013; not re-run at final HEAD | low | Receipts are valid for their proven behaviors; WP B attempt 4 and WP C iterations 3–5 ran at code-equivalent/later heads; exact-HEAD qualification recorded in roadmap |
| Live "restart failed subagent" proof is cancel + fresh spawn rather than `continue` of a provider-failed child | low | `continue` has focused tests; live evidence proves stop + replacement and terminal notices |
| Eggpass ChatGPT/x.ai interactive OAuth sign-in was not exercised live (stub loopback/device flows only; owner account consent unavailable) | low (external) | Recorded as unproven live criterion under M004's declared stop condition, not a product defect |
| M027, M028, M029, M030, M032 paths were not directly exercised in iteration-5 artifacts before the provider error | low | Focused tests cover; closure records state the live-observation limits; no iteration remains |
| `session_working_directory` remains later-turns-only; M030 only adds `applies_to: later_turns` and the in-flight note | medium | Deferred (not a regression) |
| Subagent transcript includes internal orchestrator messages and a failing "peer observation" retry that costs an extra `task board` round trip | medium | Deferred from iteration 4; closure 023 also records it as a successor item |
| `task spawn`/`spawn_many` queued status gives no ETA or progress indication until `wait` | medium | Deferred |
| `websearch` returned zero results for every query with no provider visibility while `webfetch` worked | medium | Deferred |
| `ci_watch` create accepted a bogus commit SHA and did not surface the failure/cancel transition clearly | medium | Deferred |
| `browser`/`browser_act` fail with an install hint but no capability check or availability manifest at startup | medium | Deferred |
| `security`/`command_preflight` duplication and advisory-only enforcement labels (blocking vs advisory) | medium | Partially narrowed by M029 path-warning precision; enforcement/label duplication remains deferred |
| `command_preflight` quoted-echo false positives in path warnings | low | Path-warning tokenization fixed by M029 for interpreter paths and quoted echo words; any residual generic quoted-text warning deferred |
| `webfetch` result envelope is ~4 KB for 156 chars of content | low | Deferred |
| `context_read` lacks a matching `context_list`; handles must be inferred from `ctx://` strings | low | Deferred |
| `todoread` returns full UUID ids rather than short deterministic ids | low | Deferred |
| `list`/`glob` list directories as match entries without a trailing `/` marker | low | Deferred |
| `write` to a new path does not visibly report intermediate-directory creation | low | Deferred |
| Error strings are double-prefixed | low | Deferred |
| `read` pagination footer places a `... [N more lines] ...` sentinel inside the numbered body | low | Deferred |
| `work_plan_get`/`goal_get` duplicate hints and mention "No active goal" even on reads | low | Deferred |
| `work_order` created a live active work order as a side effect of a test (no dry-run) | low | Deferred |
| `review` offline fallback mentions an unrelated configured model and gives no actionable next step on empty diff | low | Deferred |
| `session_working_directory`, `present` and `review` are labelled `ReadOnly`/`Mutating` inconsistently in tool-search metadata | low | Deferred |
| `task worried`: `wait` then `wait_group` succeeded while the child never ran an observable command unless `transcript_tail` was parsed | low | Deferred |
| `repo_search` zero-result summaries and mid-JSON truncation at 15,000 chars (provider diagnostics paged via `context_read`) | low | Deferred |
| `repo_search` local fallback not labelled like `repo_map` (M031 labelled `repo_map` only) | low | Deferred |
| `path_normalize` collapses `..` without flagging the potential traversal in the result shape | low | Deferred |
| `text_inspect` literal `\u` invisible-character count | low | Partially addressed by M027 noise/confusable fixes; literal-escape count deferred |

Milestone-specific unresolved notes remain in the closure records 010–032; this table is the cross-milestone record.

## 11. Roadmap disposition

Plan 009 and all corrective milestones M010–M032 are closed, and the subsystem roadmap is closed. Work order 2's Goal 7 acceptance is recorded as a documented 5-iteration stop per the work order's "at most 5 times" bound. Deferred P2/P3 items in §10 are recorded here rather than scheduled as additional live iterations.

## 12. Registry updates

- `plans/registry.md`: milestone row 009 marked closed; rows 024–032 marked closed with closure paths; subsystem row marked closed with the full closure range and iteration-5 stop; changelog entries appended for iteration 5, M024–M032 closures and Plan 009 closure/5-iteration stop/deferred list.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: status set closed; row 009 marked closed with the iteration-5 stop; rows 024–032 closed with closure paths; dated source-verification entry appended.
- Plan files `009-…` and `020-…` through `032-…` set to `Status: closed` with closure-record pointers where the header format carries them.

## Source verification

Verified 2026-12-17 against `2641db10c753a6563b640178005f0e7a80b4cae1` (implementation and focused tests), the plan and milestone files, and the receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/`: `wp-a-connection/`, `wp-b-subagent/`, `wp-d-live-approval/`, `connection-probe/`, `m011-corrective/`, and `wp-c-agentfindings/` (iterations 1–5 plus preserved failed attempts). Failed receipts were read in place and left untouched.
