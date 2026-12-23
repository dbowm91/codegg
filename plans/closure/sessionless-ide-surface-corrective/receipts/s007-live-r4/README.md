# S007 isolated live receipt package — `s007-live-r4`

Status: evidence package bound to the final S007+S006 candidate source HEAD
`330d767d4711781ff08aceedf61b6a34b762260d`. It supersedes `s007-live-r3` as the
candidate-bound S007 receipt for this HEAD; `s007-live-r3` remains the package bound to
`c0ddcfa9b` (before S006 landed) with its capture files unchanged since `fcf322a27` (only its
README carries the earlier acceptance annotation), and `s007-live-r2` remains the historical
mixed-tree package. Acceptance and closure are recorded in
`plans/closure/sessionless-ide-surface-corrective/007-status.md`.

Acceptance annotation (2026-12-15): independent re-acceptance on HEAD `a7c1204cf` returned PASS for S006 and S007 (and S002 ready to close); S006, S007 and S002 closed 2026-12-15 — see `007-status.md`. This annotation does not alter the capture files or `provenance.txt`.

This package records one complete isolated four-surface capture run (fresh, prompt, observe, task)
of the committed S007 TUI candidate on 2026-12-15, from `2026-12-15T02:35:45Z` to
`2026-12-15T02:36:33Z` (48s), plus the S007 focused tests, disposition guards and quick gate run
at the same HEAD. `provenance.txt` is authoritative for the exact tree and binary the run was
bound to.

## Why r4 exists

`s007-live-r3` was captured at `c0ddcfa9b`. S006 then landed at `3c5078a58` and added code to
files S007 exercises: the `TestRunHistory` arms in
`commands/workspace_dashboard.rs` and `commands/work_orders.rs`, the `PromoteShellOutput`
deferred action in `commands/session_seam.rs`, and the rerun authority in
`src/core/daemon_jobs.rs`. The prompt-submit, observe and task paths were not rewritten, but r3
predated those edits, so S007 was re-captured at the final HEAD rather than resting closure on a
pre-S006 frame set. Commits `b07b08878` and `330d767d4` changed only `plans/`; the source tree
content at `330d767d4` is identical to `3c5078a58` and the binary is the same build
(SHA-256 `ad5c91bf…`, built 2026-12-15T02:02:12Z from `3c5078a58`), which is also the binary
`s006-live-r1` used.

## Candidate identity at capture

| Item | Value |
|---|---|
| Repository | `/Users/davidbowman/projects/codegg/.worktrees/s007cand` |
| Branch / HEAD | `work/s007-reviewable-candidate-20261214` / `330d767d4711781ff08aceedf61b6a34b762260d` |
| Tree state | clean tracked tree; `git_diff_stat_lines=0`, `git_diff_sha256=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`, `git_status_sha256=eefd8ffbaab6ce8b75188da679b00df3bda3e4f73cac50288c2d7740b9935570` (only this untracked receipt package) |
| Binary | `target/debug/codegg` SHA-256 `ad5c91bfb3dc63b8229400265a0e477a511ff5ddf1e553653b27af855b495d5b`, 521,817,872 bytes, mtime `2026-12-15T02:02:12Z` |
| Build | `cargo build --locked -p codegg-cli --bin codegg`; rustc/cargo 1.100.0; macOS 26.6.2 arm64 |
| Runner | `tui-test 0.1.1` (`/Users/davidbowman/.local/bin/tui-test`), tui-test home `target/t` |
| Runtime root | `target/s7r` (isolated `HOME`, `CODEGG_DAEMON_HOME`, `CODEGG_TUI_CONFIG` and workspaces per surface; cleared before the run) |

All evidence was captured with that binary and tree. Do not edit the candidate and reuse these
captures without re-attesting provenance and rerunning the affected checks.

## Isolation and synthetic provider

- Every surface uses its own fresh action HOME/daemon config and workspaces under `target/s7r`;
  `tui-test` sessions use short names (`f1`, `p1`-`p3`, `o1`-`o3`, `t1`-`t3`) and the
  isolated `target/t` home. The owner catalog, owner trust state,
  `~/Library/Application Support/codegg/` and `~/.codegg/sessions.db` were not read or modified.
- Trust rows confirm only synthetic directories were allowed (`fresh/trust-rows.txt`:
  `.../target/s7r/w/fresh-project|allowed`). Workspace bindings confirm the `tui-launch` binding
  for the synthetic fresh project:
  `ddb8605d-1658-47f3-a10a-6c036faa59e0|.../target/s7r/w/fresh-project|a12f70fc-bd5d-4228-bbac-826547c84bab|tui-launch`.
- Provider: `provider/mock_provider.py`, PID 57015, bound to IPv4 loopback `127.0.0.1:57015`
  only, model `openai/s007-synthetic`, dummy token `s007-local-dummy-token`; no real credentials
  or external provider traffic. The request log contains only 14 `GET /v1/models` and 8
  `POST /v1/chat/completions` requests (provider log and request log are in `provider/`). The
  driver's `trap cleanup EXIT` stopped the provider at the end of the run.

## Capture method and bootstrap caveat

For each of `prompt`, `observe` and `task`, the driver:

1. Creates a fresh seed HOME/daemon and a target workspace with a seed session and seed turn
   (canned reply `S007_SEED_REPLY`), establishing the target project/workspace.
2. Launches the action TUI in an anchor workspace with a separate fresh action HOME against the
   same daemon. Because a clean launch does not schedule a tab-manifest write, the anchor-only
   tab snapshot is flushed by exiting a bootstrap action TUI through two `Ctrl+C` presses
   (`prepare_shutdown`), then restored by a second action TUI in the same action HOME. This
   transition is documented in `action-setup-note.txt` and `manifest-bootstrap-collection.txt`
   for each surface; the before-state is therefore a restored live state in a second process, not
   continuous first-launch state. The live PID, manifest mtime at/after the launch marker,
   F12 text-stability check and copy hash bind each capture to the running action TUI.
3. Captures `before` (anchor-only manifest, target absent), performs the surface action, captures
   `after` (or task-mode/after/after-cancel), the manifest, session rows, schedule count, and
   frame screenshots/text. Processes are listed only for this run's `target/s7r` runtime root;
   unrelated pre-existing `codegg` processes are excluded.
4. The manifest schema currently leaves `written_at` null and `daemon_instance_hint` null; the
   collection files record the actual copy time, source stat and collection method.

No visible tab strip exists in this TUI build; the live client's tab manifest is the tab evidence.

## Surface results

### fresh — never-seen launch

Directory: `fresh/`. Frames `fresh-first-frame`, `fresh-trust-box`, `fresh-workspace` show the
painted IDE with the `Agent Access` trust box, then `Ask anything` after trust is allowed, with
`PROJECTS` listing `fresh-project`. `trust-rows.txt` shows the synthetic fresh project
`allowed`; `workspace-bindings.txt` shows the `tui-launch` binding named above.

### prompt — tab-less selected project materializes on prompt

Directory: `prompt/`. `identity.txt` records seed session
`291f5405-b23d-4831-894e-b7f93fcdfff6`, anchor project
`96584f35-c80b-4a8b-9628-08377140d47f`, target project
`5bffb4f3-0c0f-434f-9feb-5fef6d0ddd39`, target workspace
`81a9d241-7be2-4ca4-b8f7-63ce46c808e7`.

- `before-tab-manifest.json`: anchor project only; target project absent (`mode=target_absent`).
- `focused.txt` and `after.txt`: Workspace view with `anchor-prompt` and `target-prompt`,
  composer focused on `target-prompt`; after the prompt `S007_PROMPT_NO_TAB_ACTION`, the frame
  shows that prompt and `S007_SEED_REPLY` in `target-prompt`.
- `after-tab-manifest.json`: anchor tab preserved and target tab materialized with new session
  `6a5fd41a-dfbc-4fac-9812-fe09d2002657`, active project `5bffb4f3…` (`mode=target_present_session`).

### observe — read-only observer attaches without a session

Directory: `observe/`. `identity.txt` records seed session
`ff36c625-adf0-471c-9512-7bb4a2bfe393`, anchor project
`779c188d-3f88-42f2-9592-a0c240b21ba1`, target project
`996b2fbc-8600-4860-b2fd-9d6ecd58e99c`, target workspace
`8b3b9349-5514-4a8d-acac-961bec7f1949`.

- `before-tab-manifest.json`: anchor project only; target project absent (`mode=target_absent`).
- `after.txt` frame: `OBSERVING ff36c625-adf0-471c-9512-… (read-only) · live`,
  `OBSERVED SESSION · READ-ONLY`, `Recent turn: completed`.
- `after-tab-manifest.json`: anchor tab preserved, target tab materialized for target project
  and workspace with `active_session_id=None` (observation creates no session).
- `sessions-after.txt`: only the seed session `ff36c625…` exists. `schedule-count.txt` is `0`.

### task — task sheet opens for the captured target, then cancels without scheduling

Directory: `task/`. `identity.txt` records seed session
`cfc319f0-677a-42ca-a27f-4c3e38ea3c9b`, anchor project
`d9e63e9d-1355-4f76-9787-6331675ac28f`, target project
`a235dc6d-b707-4174-a875-990a7af66723`, target workspace
`c1bb8b05-6c82-41e3-a6a7-339df4f2b9ca`.

- `before-tab-manifest.json`: anchor project only; target project absent (`mode=target_absent`).
- `task-mode-tab-manifest.json` and `after-tab-manifest.json` show anchor plus target tab
  materialized with `active_session_id=None`. `after.png|txt`: `Schedule Task` sheet open for
  `target-task`, task `S007 task-sheet evidence draft; do not schedule`, model
  `openai/s007-synthetic`.
- `after-cancel.png|txt`: sheet absent, draft remains in the composer.
  `sessions-after.txt` contains only the seed session `cfc319f0…`; `schedule-count.txt` is
  `0` (no durable task was scheduled).

## Final-tree verification logs

All logs in `verification/` were written on HEAD `330d767d4` (source identical to `3c5078a58`)
after the receipt captures.

| Check | Result |
|---|---|
| `cargo test -p codegg-tui --lib -- composer` | 133 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- seam` | 9 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- workspace_dashboard` | 83 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- task` | 108 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- observe` | 38 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- prompt` | 126 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- presence` | 10 passed; 0 failed |
| `check_no_session_named_refusals.py --self-test` | pass |
| `check_no_session_named_refusals.py` | `refusal-disposition ok: 104 observed site(s), 119 recorded entry(ies)` |
| `check_toast_disposition.py --self-test` | pass (14 cases) |
| `check_toast_disposition.py` | `toast-disposition ok: 556 site(s) across 55 file(s), 644 entr(ies)` |
| `scripts/verify.sh quick` | exit 0 — **148 guards passed, 0 failed** in 76.7s; workspace type-check passed |

Counts differ slightly from `s007-live-r3/verification/` because S006 added and renamed tests in
the same filter families (`workspace_dashboard` 82→83, `task` 107→108, `prompt` 129→126).

No manifest was hand-edited, no guard was weakened or skipped, and no policy was inferred. The
candidate tree is clean at `330d767d4` with this receipt package as its only untracked addition.

## What this package does not claim

- No task mutation: opening and cancelling the task sheet proves sheet opening/cancellation and
  captured-target materialization only.
- No live post-subscription observer forwarding turn; the observation proves read-only attachment
  to the existing seed session and no new session.
- No live capacity-refusal capture; capacity behavior is covered by unit tests.
- No visible tab strip; manifest snapshots are the tab evidence.
- Before-state for prompt/observe/task is a restored live state after the documented bootstrap
  graceful shutdown/relaunch; the manifest mtime has 1-second granularity and is bound with the
  live PID, F12 stability check and copy hash.
- Acceptance itself is recorded in `007-status.md`, not claimed by this README.

## Files and reproduction

- `provenance.txt` — tree hashes, binary hash/size/mtime, build and runner environment.
- `driver/run-s007-live-r4.sh` — the capture driver, copied unchanged from `s007-live-r3`
  (`bash -n` passes) and parameterized only by its own package path; `driver.log` and
  `captures.log` are the final run's logs.
- `git-status-at-run.txt`, `git-diff-stat-at-run.txt` — tree snapshot identity at run time.
- `provider/` — synthetic provider script/config/log/request log/provenance/port.
- `fresh/`, `prompt/`, `observe/`, `task/` — per-surface frames, manifests, collection records,
  identities, session/schedule/trust observations.
- `verification/` — focused tests, guard self-tests, live-guard outputs and quick-gate logs.

To reproduce, build `target/debug/codegg` from the candidate tree, ensure the owned runtime paths
under `target/s7r` and the `tui-test` sessions for this package are absent (the driver refuses to
mix runs), and run
`plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r4/driver/run-s007-live-r4.sh`
from the repository root. Leave owner catalog/trust state untouched.

## Source verification

Verified 2026-12-15 against `provenance.txt`, the final `driver.log` / `captures.log`, the
per-surface identity/manifest/session/schedule/trust records, `provider/provider-port.txt`,
`provider/provider-requests.log`, and the `verification/` logs listed above. The candidate tree
hashes and binary hash were rechecked after the run; see `provenance.txt` for the authoritative
values.
