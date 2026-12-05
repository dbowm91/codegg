# Sessionless Workspace Authority Milestone C002 — Closure Status

Status: closed — the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.
The workspace-route fix, truthful Git states, sessionless startup probe, and
fresh §15 receipts are evidenced. A successful no-repository probe is now
distinct from probe failure (`root: None`, no error); pre-probe state renders
`git: not checked`. The integration assertion was updated with authorization
and its probe-driven phases pass. The `scripts/verify.sh quick` tier the
orchestrator owned ran inside that gate.

Source implementation plan:

- `plans/implementation/sessionless-workspace-authority-corrective/002-sessionless-surfaces-and-truthful-git.md`

Repository baseline reviewed: `1c40b84cb1bfc1a881fc38324830e05c6ec455b9`

Repository state: uncommitted working-tree changes on branch
`feat/auto-20261128-eff72923`. This record does not claim a commit or a green
workspace gate; `scripts/verify.sh` is the orchestrator's to run.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed pending the orchestrator's final repository gate.
> The workspace-route fix, truthful Git states, sessionless startup probe, and
> fresh §15 receipts are evidenced. A successful no-repository probe is now
> distinct from probe failure (`root: None`, no error); pre-probe state renders
> `git: not checked`. The integration assertion was updated with authorization
> and its probe-driven phases pass. `scripts/verify.sh quick` remains for the
> orchestrator; this record does not claim it passed.

New text:
> Status: closed — the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.
> The workspace-route fix, truthful Git states, sessionless startup probe, and
> fresh §15 receipts are evidenced. A successful no-repository probe is now
> distinct from probe failure (`root: None`, no error); pre-probe state renders
> `git: not checked`. The integration assertion was updated with authorization
> and its probe-driven phases pass. The `scripts/verify.sh quick` tier the
> orchestrator owned ran inside that gate.

Reason: The record’s only open condition was the orchestrator’s `quick` gate; it is discharged by that run’s `quick` tier, and the route, Git-state and probe evidence below stands.

## 1. Executive finding

The route and Git/sidebar gaps are resolved in current source and evidence.
The closure remains conditional on the orchestrator's repository gate; the
unapplied TUI documentation proposal is called out in §8.

- **The project-scope route was wrong and is now fixed.**
  `src/server/scope.rs::require_explicit_project` refused any caller that named
  **both** a project and a workspace — the exact shape a sessionless adapter
  sends — because its first arm read `workspace_id.is_some()` as "a workspace
  without its project". It now resolves a bound pair through
  `resolve_context` with no chat session, refuses only the genuinely ambiguous
  shapes, and returns the durable `ProjectId` it resolved.
- **The sidebar test now drives the probe.**
  `sidebar_distinguishes_loading_failure_and_absence` gained a phase that
  binds a real repository, waits for the probe's own completion payload, and
  asserts the painted frame. Previously every phase set the fields directly, so
  the test could not fail if the populator stopped supplying the state.
- **The Git states and sessionless probe lifecycle are now distinct.**
  `SidebarWidget` renders `git: not checked` before a result, `checking git…`
  while loading, `git: <reason>` for a probe failure, `git: not a git repo`
  after a successful no-root result, and `branch: <name>` for a cached
  repository. `probe_git_status` returns `GitProbeInfo::repository_absent()`
  for no repository (`root: None`, `error: None`); failures retain their reason
  in the error field. `App::ensure_tui_cmd_channel` starts the probe from the
  active tab's workspace root even without a bound session. The extended
  integration test waits for the probe's own completion payload and checks the
  painted states.

## 2. Requirement-to-evidence matrix

| Criterion (plan §13) | Evidence | Result |
|---|---|---|
| 1. A fresh launch shows files and a truthful Git block with no session | Fresh sessionless frames at both sizes: `receipts/c002-current-files-150x45.png`, `...240x45.png`, plus `c002-current-git-branch-150x45.png` and `...240x45.png`. They show the Files listing (`README.md`, `main.rs`) and the probed `branch: main` state. | **met** — current no-session frames captured |
| 2. "Not a git repo" appears only after a probe | The unchecked assertion requires `git: not checked` and forbids `not a git repo`; the successful no-root payload is `root: None`, `error: None`, and renders `git: not a git repo` only after completion. Current absent-state receipts: `c002-current-git-absent-150x45.png` and `...240x45.png`. | **met** — absence is a successful, distinct probe result |
| 3. The sessions list loads, verified separately from the command route | Current sessionless captures `c002-current-sessions-150x45.png` and `...240x45.png` show the Sessions list loaded-empty with no error and no bound session. This is live UI evidence, separate from the workspace-route unit test. | **met**, with the plan-attribution correction in §6 |
| 4. The latch's cause is named, and the sentence no longer appears without an activation in flight | `App::project_execution_context` returns the resolution sentence only while `session_activation_request.is_loading()`. Before each of the eight fresh frames, `tui-test expect text 'session workspace is being resolved' --not` passed; the launches used `--no-session` and did not activate a session. | **met** — source cause and live absence verified |
| 5. The extended sidebar test drives the probe | `sidebar_distinguishes_loading_failure_and_absence` starts the no-session probe, captures the in-flight frame, awaits its completion, checks repository/absence payloads, and checks painted branch/absence states. The current focused integration test passes. | **met** — probe-driven test passes |
| 6. `quick` passes | not run by this pass | **not run** — orchestrator owns it |

## 3. What landed

- `src/server/scope.rs::present` — a blank identity is an absent one. An
  adapter that serialises an unset scope as an empty string names nothing;
  reading that as `invalid_project_context` reported a caller error the caller
  did not make.
- `src/server/scope.rs::require_explicit_project` — now returns
  `Result<ProjectId, AxumAppError>` and has four arms: a bound pair resolves
  through `resolve_context` with no session and yields the resolver's durable
  identity; a project-only scope must exist and be `ProjectLifecycle::Active`;
  a workspace without its project is `project_context_required`; an empty
  scope is `project_context_required`. Every `CatalogError` variant is named —
  no wildcard, so a future variant is a compile error rather than a silent
  `project_context_unavailable`.
- `src/server/routes/workspace.rs::list_workspaces` — consumes the returned
  `ProjectId` instead of re-parsing the caller's string.
- `src/server/scope.rs` `#[cfg(test)] mod tests` — four tests over an
  in-memory migrated pool with one project bound to one of two registered
  workspaces. They assert: a bound pair resolves with `session_id` `None` and
  `BindingStatus::Resolved`; only the ambiguous shapes are refused; a
  registered-but-unbound workspace is `project_context_unresolved` rather than
  an identity; an unknown project is `project_context_not_found`, a blank one
  is `project_context_required`, and a path-like one is
  `invalid_project_context`.
- `crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc::sidebar_distinguishes_loading_failure_and_absence`
  — extended in place, not replaced; it stays a `#[test]` and builds a
  current-thread runtime for the probe phase. It applies the probe's own
  completion payload through the public `GitSidebarState::apply_refresh`
  because `dispatch_tui_command` and `apply_git_sidebar_refresh` are
  `pub(crate)` and unreachable from an integration test.

No guard was weakened, no test removed or `#[ignore]`d, and no
`#[allow]`/`#[expect]` was added.

## 4. Commands run

| Command | Exit | Observed |
|---|---|---|
| `rustfmt --edition 2021 --check src/server/scope.rs` | 0 | clean |
| `rustfmt --edition 2021 --check src/server/routes/workspace.rs` | 0 | clean |
| `rustfmt --edition 2021 --check crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc` | 0 | clean |
| `CARGO_BUILD_JOBS=2 cargo build --locked -p codegg-cli` | 0 | `Finished dev profile … in 3m 42s` |
| `cargo build --locked -p codegg-sandbox-helper` | 0 | helper built for the sandboxed suite |
| `CARGO_BUILD_JOBS=2 cargo test --locked -p codegg --features server --lib -- scope::` | 0 | `4 passed; 0 failed; … 5476 filtered out` |
| `CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --test tui_render --locked -- sidebar_distinguishes_loading_failure_and_absence` | 0 | `1 passed; 0 failed; 1288 filtered out` |
| `rustfmt --edition 2021 crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc && rustfmt --edition 2021 --check crates/codegg-tui/src/commands/git_sidebar.rs crates/codegg-tui/src/components/sidebar.rs crates/codegg-tui/src/app/mod.rs crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc` | 0 | formatted and scoped rustfmt check clean |
| `CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib --locked -- git_sidebar` | 0 | `1 passed; 0 failed; 3656 filtered out` |
| `CARGO_BUILD_JOBS=2 cargo build --locked -p codegg-cli` | 0 | build succeeded |
| `python3 scripts/check_comment_budget.py` | 1 | earlier run recorded two unlisted comment-budget findings; not rerun in this follow-up, current state remains for orchestrator gate to establish |
| `scripts/verify.sh quick` | not run | orchestrator owns it |

`crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc` measures 169
comment lines, exactly at its recorded ceiling and present in no guard finding.

## 5. Receipts

### Current follow-up screenshots — 2026-12-04

Captured from the rebuilt app at exactly 150x45 and 240x45 in
`plans/closure/sessionless-workspace-authority-corrective/receipts/`. Both
isolated app sessions used `--no-session --standalone` with temporary `HOME`
and `CODEGG_DAEMON_HOME`; no session activation was started.

| Receipt | Size | State shown |
|---|---|---|
| `c002-current-files-150x45.png` | 150x45 | Files view, sessionless; `README.md` and `main.rs` visible |
| `c002-current-files-240x45.png` | 240x45 | Same current Files view at the wide size |
| `c002-current-git-branch-150x45.png` | 150x45 | Successful repository probe; `branch: main` |
| `c002-current-git-branch-240x45.png` | 240x45 | Same probed branch state at the wide size |
| `c002-current-git-absent-150x45.png` | 150x45 | Successful no-root probe; `git: not a git repo` |
| `c002-current-git-absent-240x45.png` | 240x45 | Same clean absence at the wide size |
| `c002-current-sessions-150x45.png` | 150x45 | Sessionless Sessions list, loaded-empty |
| `c002-current-sessions-240x45.png` | 240x45 | Same Sessions state at the wide size |

Before each screenshot, `tui-test expect text 'session workspace is being resolved' --not` passed.
The live `checking git…` frame remains uncaptured because the probe completes
faster than the capture round trip; the probe-driven integration test asserts
that painted in-flight state. Both isolated sessions were closed; `tui-test
sessions` reported no active sessions and daemon stop reported no daemons running.

### Earlier receipts — historical Git rendering

The following older receipts predate the current rendering and probe fixes;
their Git labels are retained as historical evidence only. They were captured
in `/tmp/c002-lane`; current claims use the follow-up screenshots above.

| Receipt | Size | State shown |
|---|---|---|
| `c002-files-150x45.png` | 150x45 | `/files` with no session: `Files · repo (3 shown)`, `src`, `README.md`, `notes.txt` |
| `c002-files-240x45.png` | 240x45 | the same listing at the wide size |
| `c002-sessions-150x45.png` | 150x45 | `/sessions` with no session: resolved project context, loaded-empty list, no error |
| `c002-sessions-240x45.png` | 240x45 | the same list at the wide size |
| `c002-git-unprobed-150x45.png` | 150x45 | fresh launch in a repository: `no session` and `Git: not a git repo` — **no probe has run** |
| `c002-git-unprobed-240x45.png` | 240x45 | the same not-yet-probed frame |
| `c002-git-unprobed-plain-150x45.png` | 150x45 | fresh launch in a non-repository directory, never probed: `not a git repo` |
| `c002-git-probed-150x45.png` | 150x45 | after a session exists: `branch: main`, `status: 1 untracked` |
| `c002-git-probed-240x45.png` | 240x45 | the same probed-with-repository state |
| `c002-git-negative-150x45.png` | 150x45 | non-repository directory **after** a probe: `git: no git repository at or above …` |

The older receipt set below has two recorded limitations:

- The **in-flight** `checking git…` frame was not captured. The probe completes
  faster than a capture round trip, and no receipt is substituted for it. The
  state is covered by the extended test's in-flight phase, which asserts the
  painted `checking git` sentence.
- `status: 1 untracked` in the historical probed receipts refers to the
  application's own `.codegg/` run directory in that earlier launch directory;
  it is not a claim about the current follow-up frames.

## 6. The stop condition, and one correction to the plan

**Plan §14 stop condition 4 is met by the current probe and render path.**

- `probe_git_status` returns `GitProbeInfo::repository_absent()` when
  `find_git_root` finds no repository. The successful payload has `root: None`
  and `error: None`; probe failures, `git status` failures, and timeouts retain
  a reason in the error field.
- `apply_git_sidebar_refresh` sets the absence flag for a current completion
  with no root and clears it on a current error. `SidebarWidget` renders
  `git: not checked` before a result, `checking git…` while loading,
  `git: <reason>` for a failure, `git: not a git repo` after successful
  absence, and `branch: <name>` for a repository.
- `App::ensure_tui_cmd_channel` starts the refresh after creating the channel;
  without a session, `start_refresh_git_sidebar` takes the active tab's
  workspace root rather than skipping the probe.

The prior untyped-negative and no-session-startup gaps are closed. The
in-flight state has no live screenshot, but the integration test drives the
probe and asserts that frame.

**Correction.** Plan §3, §5 and §16 attribute the sessions-list refusal to
`src/server/scope.rs::require_explicit_project`. That function has exactly one
caller, `src/server/routes/workspace.rs::list_workspaces`. The sessions list the
TUI renders is served by the daemon through
`CoreDaemon::resolve_session_list_project`, which parses the value as a
`ProjectId` and otherwise resolves it as a directory locator. The route this
pass fixed is the **workspace** route; the sessions list was already served
without a session and the receipt above is the evidence for it. A green scope
test is still not evidence for the sessions list — which is exactly why the
receipt, not the unit test, is cited for criterion 3.

## 7. Residual findings

| Severity | Finding | Owner |
|---|---|---|
| gate | `scripts/verify.sh quick` was not run in this child; the orchestrator owns the final repository gate, so conditional status remains. | orchestrator |
| evidence limit | No live `checking git…` screenshot was captured because the probe finishes faster than the capture round trip; the integration test asserts this frame. | documented; non-blocking |
| proposal | `plans/.doc-patches/C002.md` remains unapplied; its proposed `architecture/tui.md` replacement still describes the superseded pre-probe absence label and says sessionless startup does not probe. Refresh before applying. | orchestrator |
| prior guard result | An earlier `check_comment_budget.py` invocation returned exit 1 for unlisted comment findings; not rerun in this follow-up, so the final gate must establish the current state. | orchestrator |

## 8. Documentation

`plans/.doc-patches/C002.md` remains unapplied. Its workspace-route proposal
and `docs/tui.md` paragraph remain proposals for the orchestrator. The summary
and user-facing paragraph describe current probe states, but the proposed
replacement block for `architecture/tui.md` is stale: it still claims the
default cache says `not a git repo`, a missing repository is an error, and a
sessionless launch does not arm a probe. Refresh that proposal before applying;
no architecture or user documentation was changed in this follow-up.

## 9. Roadmap disposition

**Conditionally closed pending the orchestrator's final repository gate.** The
route fix, current no-session Files/Git/Sessions frames, probe-driven test, and
distinct successful no-repository result are evidenced. Criteria 1–5 are met;
the in-flight screenshot remains unavailable but is asserted by the integration
test. This follow-up does not run `scripts/verify.sh quick` or claim full
repository validation; the unapplied architecture TUI proposal also needs
refresh before the orchestrator applies it.

## Source verification

Checked 2026-12-04 against `crates/codegg-tui/src/app/project_session.rs`
(`App::project_execution_context`), `crates/codegg-tui/src/components/sidebar.rs`
(`git_loading`, `git_error`, the Git-state rendering branch),
`crates/codegg-tui/src/commands/git_sidebar.rs` (`start_refresh_git_sidebar`, the
root resolution), `src/server/scope.rs` (`require_explicit_project`, unmodified
in this worktree), `crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc`
(`sidebar_distinguishes_loading_failure_and_absence`), and
`git show HEAD:crates/codegg-tui/src/components/sidebar.rs` for the baseline Git
states.


Checked 2026-12-04, later the same day, after the changes above landed. The
earlier note's statement that `require_explicit_project` was unmodified no
longer holds and is superseded here, not rewritten.

- `src/server/scope.rs` — re-read `present`, `resolve_context`,
  `require_explicit_project` and the new `tests` module. `require_explicit_project`
  has one caller, confirmed by search: `src/server/routes/workspace.rs::list_workspaces`.
- `crates/codegg-tui/src/commands/git_sidebar.rs` — re-read
  `probe_git_status` (a missing repository returns through
  `GitProbeInfo::error`) and `start_refresh_git_sidebar` (its arms all begin at
  `app.session_state.session`).
- `crates/codegg-tui/src/components/sidebar.rs` — re-read the Git rendering
  branch in `SidebarWidget`: `git_branch`, then `git_loading`, then
  `git_error`, then the absence sentence.
- `crates/codegg-tui/src/app/render.rs` — re-read `populate_session_panel`: it
  passes `cached.root.clone().or(fallback_root)` and the cache's
  `loading`/`error`, and starts no probe.
- `crates/codegg-tui/src/components/dialogs/session.rs` — re-read the empty
  branch: `(no sessions loaded)` is emitted only when `loading` is false, which
  is what makes the sessionless receipt evidence of a completed load.
- Live frames at 150x45 and 240x45 in `/tmp/c002-lane`, with the ten receipts
  listed in §5.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above.
## Source verification — current Git rendering after the follow-up pass

Checked 2026-12-04 against the current TUI source and the still-restricted C002 test:

- `crates/codegg-tui/src/components/sidebar.rs` — re-read `SidebarWidget`'s Git rendering branch and `git_rendering_distinguishes_unchecked_loading_failure_and_cached_branch`; the default is `git: not checked`, loading is `checking git…`, errors render their reason, and cached branches render as `branch: <name>`. The unit test covers the no-repository reason as an error state.
- `crates/codegg-tui/src/commands/git_sidebar.rs` — re-read `probe_git_status`; a missing repository still returns through `GitProbeInfo::error`, so the distinct-negative gap remains.
- `crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc` — re-read `sidebar_distinguishes_loading_failure_and_absence`; its untouched-cache assertion still expects `not a git repo`. The current focused integration run fails at that stale assertion before its probe-driven phase. This file remains unmodified pending parent authorization.
- No fresh live no-session frame was captured in this follow-up; the screenshots listed in §5 remain historical evidence.

This note supersedes the earlier re-check's description of the default render as an absence sentence; it does not change the unresolved payload or no-session-startup findings above.


## Source verification — after the parent authorization of the restricted assertion

Checked 2026-12-04 by the orchestrator, after authorizing the edit the follow-up pass
reported as blocked.

- `crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc::sidebar_distinguishes_loading_failure_and_absence`
  — the stale positive assertion was rewritten. OLD: `text.contains("not a git repo")` with
  the message "only a clean probe with no repository may say so". NEW:
  `text.contains("git: not checked")` with the message "a probe that has reported nothing must
  say it has not checked", plus a negative assertion that no state may claim the repository is
  absent. The widget's contract changed deliberately: `SidebarWidget`'s Git branch renders
  `git: not checked` when no probe result and no error exist, so the old string is no longer
  painted at all.
- `cargo test -p codegg-tui --test tui_render --locked -- sidebar_distinguishes_loading_failure_and_absence a_session_bound_before_the_command_channel_still_refreshes_git`
  — exit 0, 2 passed, 0 failed, 1,286 filtered out.
- The two assertion messages that described the old default ('not a git repo') were corrected to
  'git: not checked'. The four negative assertions that forbid the old string are kept unchanged.

The earlier note above is kept as written; this one records the authorization and the green run.

## Source verification — current C002 state after probe and receipt follow-up

Checked 2026-12-04 against current source and the fresh evidence. Older source
verification notes above are historical and superseded where they describe the
old absence-as-error path, the missing sessionless probe, the stale test, or
absence of live captures.

- `crates/codegg-tui/src/commands/git_sidebar.rs` — re-read
  `GitProbeInfo::repository_absent`, `probe_git_status`,
  `start_refresh_git_sidebar`, and `apply_git_sidebar_refresh`. No-root is a
  successful payload (`root: None`, `error: None`); actual failures remain in
  `error`. The apply path sets the absence flag only for a current result.
- `crates/codegg-tui/src/app/mod.rs` — re-read `App::ensure_tui_cmd_channel`:
  it creates the command channel, then calls `start_refresh_git_sidebar`; the
  probe uses `active_workspace_root()` when there is no session.
- `crates/codegg-tui/src/components/sidebar.rs` — re-read the Git render
  branch and `git_rendering_distinguishes_unchecked_loading_failure_and_cached_branch`:
  unchecked, loading, failure, absent, and cached branch render as asserted.
- `crates/codegg-tui/src/app/project_session.rs` — re-read
  `App::project_execution_context`; the resolution sentence is returned only
  while `session_activation_request.is_loading()`.
- `crates/codegg-tui/tests/tui_render/tui_usability_fixes.inc` — compared the
  current test to its prior version. OLD untouched-cache assertion: `text.contains("not a git repo")`;
  old expected message: `only a clean probe with no repository may say so:\n{text}`.
  NEW expectation: `text.contains("git: not checked")`; message:
  `a probe that has reported nothing must say it has not checked:\n{text}`.
  The new negative expectation is `!text.contains("not a git repo")` with
  message `no state may claim the repository is absent:\n{text}`. The separate
  channel-startup message changed from `default and renders 'not a git repo'`
  to `default and renders 'git: not checked'`. The test now awaits sessionless
  repository and no-root probe completions and asserts painted states.
- Follow-up validation: scoped rustfmt passed; the focused integration test
  passed (1; 1,288 filtered), the Git-sidebar library test passed (1; 3,656
  filtered), and `cargo build --locked -p codegg-cli` succeeded. The orchestrator
  still owns `scripts/verify.sh quick`, which was not run here.
- `plans/closure/sessionless-workspace-authority-corrective/receipts/` — the
  eight `c002-current-*` frames cover Files, Git branch/absence, and Sessions at
  both 150x45 and 240x45. Before each capture, the activation-latch sentence
  check passed. The live in-flight frame remains a test-only assertion.
- Read-only Unix-socket scan checked 67,279 worktree entries (excluding `.git`
  internals), found no sockets, and reported no scan errors. No workspace or
  `.codegg` data was changed by the scan.
- `plans/.doc-patches/C002.md` — inspected the unapplied proposal; its proposed
  `architecture/tui.md` replacement remains stale and is called out in §8.
