# S007 isolated live receipt package — `s007-live-r2`

Status: evidence package for open S007. This is not an acceptance or closure record; S007 remains
active and not closed. The actual status and blockers are recorded in
`plans/closure/sessionless-ide-surface-corrective/007-status.md`.

This package records one complete isolated four-surface capture run (fresh, prompt, observe, task)
of the S007 TUI candidate on 2026-12-14, from `2026-12-14T18:56:42Z` to `2026-12-14T18:57:29Z`.
`provenance.txt` is authoritative for the exact tree and binary the run was bound to.

## Candidate identity at capture

| Item | Value |
|---|---|
| Repository | `/Users/davidbowman/projects/codegg/.worktrees/feat-auto-20261128-eff72923` |
| Branch / HEAD | `feat/auto-20261128-eff72923` / `8e8af4aa3386c2f474d68e30128d02c56a3aeab0` |
| Dirty tree | mixed candidate: 163 status entries, 106 tracked files changed; `git_status_sha256=02a8bf1577f1f2e279894cfa160942ca117341a3d6ce8f01d2ceb9d1931c602c`, `git_diff_sha256=7cd2e973ca59ae67614261ff57ccafdab6ac7a8da546d9e99ea4c7858361c77f` |
| Binary | `target/debug/codegg` SHA-256 `023d0ca6141119d67a82b6e1403cb79a8f44d69c1b5df8895a389691624f7656`, 522,339,376 bytes, mtime `2026-12-14T18:39:18Z` |
| Build | `cargo build --locked -p codegg-cli --bin codegg`; rustc/cargo 1.100.0; macOS 26.6.2 arm64 |
| Runner | `tui-test 0.1.1` (`/Users/davidbowman/.local/bin/tui-test`), tui-test home `target/t` |
| Runtime root | `target/s7r` (isolated `HOME`, `CODEGG_DAEMON_HOME`, `CODEGG_TUI_CONFIG` and workspaces per surface) |

All evidence was captured with that binary and tree. Do not edit the candidate and reuse these
captures without re-attesting provenance and rerunning the affected checks.

## Isolation and synthetic provider

- Every surface uses its own fresh action HOME/daemon config and workspaces under `target/s7r`;
  `tui-test` sessions use short names (`f1`, `p1`-`p3`, `o1`-`o3`, `t1`-`t3`) and the
  isolated `target/t` home. The owner catalog, owner trust state, `~/Library/Application Support/codegg/`
  and `~/.codegg/sessions.db` were not read or modified.
- Trust rows confirm only synthetic directories were allowed (for example
  `fresh/trust-rows.txt`: `.../target/s7r/w/fresh-project|allowed`). Workspace bindings confirm
  `tui-launch` binding for the synthetic fresh project.
- Provider: `provider/mock_provider.py`, PID 67393 at capture time, bound to IPv4 loopback
  `127.0.0.1:55902` only, model `openai/s007-synthetic`, dummy token
  `s007-local-dummy-token`; no real credentials or external provider traffic. The request log
  contains only 14 `GET /v1/models` and 8 `POST /v1/chat/completions` requests (provider log and
  request log are in `provider/`). The provider process is stopped by the driver trap at the end
  of the run.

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
   F12 text-stability check (1 attempt in every collection in this run), and copy hash bind each
   capture to the running action TUI.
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
trust box over the painted IDE, then `Ask anything` after trust is allowed, with `PROJECTS`
listing `fresh-project`. `trust-rows.txt` shows the synthetic fresh project `allowed`;
`workspace-bindings.txt` shows workspace binding
`874484cb-ff87-4685-b6e1-d297088154b8|.../target/s7r/w/fresh-project|ce5f2d2b-7089-4ab4-8874-6ae253170db4|tui-launch`.

### prompt — tab-less selected project materializes on prompt

Directory: `prompt/`. `identity.txt` records seed session
`c7cb4b4c-7782-449d-bda3-d4b247c433a6`, anchor project
`711353d4-cb04-42f8-83e5-7c2378c7c009`, target project
`7e578553-3fb6-4ced-9434-d14a749446d4`, target workspace
`306fb892-4498-42c5-a5c6-ffc6da010912`.

- `before-tab-manifest.json`: anchor project only; target project absent.
- `focused.txt` and `after.txt`: Workspace view with `anchor-prompt` and `target-prompt`,
  composer focused on `target-prompt`; after the prompt `S007_PROMPT_NO_TAB_ACTION`, the frame
  shows that prompt and `S007_SEED_REPLY` in `target-prompt` with `S007_PROMPT_NO_TAB_ACTION` in
  the transcript.
- `after-tab-manifest.json`: anchor tab preserved and target tab materialized with new session
  `f264bfe9-8ba0-4dcf-ae95-c1319d6263a7`, active project target, `active_session_id=f264bfe9-8ba0-4dcf-ae95-c1319d6263a7`.
- `sessions-after.txt`: two rows for the target workspace — new session `f264bfe9...` and seed
  session `c7cb4b4c...` — both carrying `S007_SEED_REPLY`. `schedule-count.txt` is `0`.
  `trust-at-action.txt` confirms unchanged synthetic trust.

### observe — read-only observation in the same tab-less state

Directory: `observe/`. `identity.txt` records seed session
`3c487566-d776-4203-acd7-4285505bd975`, anchor project
`9df9b07c-e59a-4cc4-9921-7361552da840`, target project
`ff864975-cd97-4cf8-b9cc-4889f1350f8b`, target workspace
`b72c5e59-9120-4999-8c93-be0a4aaa8752`.

- `before-tab-manifest.json`: anchor project only; target project absent.
- `after.txt` frame: `OBSERVING 3c487566-d776-4203-acd7-… (read-only) · live`,
  `OBSERVED SESSION · READ-ONLY`, `Recent turn: completed`.
- `after-tab-manifest.json`: anchor tab preserved, target tab materialized for target project
  and workspace with `active_session_id=None` (observation creates no session).
- `sessions-after.txt`: only the seed session `3c487566...` exists.
  `schedule-count.txt` is `0`.

### task — task sheet opens for the captured target, then cancels without scheduling

Directory: `task/`. `identity.txt` records seed session
`1999a3f5-1f60-4f58-912e-18f25f4884ab`, anchor project
`63e173d4-15d3-472f-9990-389c547c4898`, target project
`070b45ce-acad-4bea-b064-af95061be6dc`, target workspace
`221c710d-28f9-41d2-9b21-c6f4a4c5de8d`.

- `before-tab-manifest.json`: anchor project only; target project absent.
- `task-mode.png|txt` and `after.png|txt`: `Schedule Task` sheet open for `target-task`, draft
  `S007 task-sheet evidence draft; do not schedule`, model `openai/s007-synthetic`, footer
  `target-task`. `task-mode-tab-manifest.json` and `after-tab-manifest.json` show anchor plus
  target tab materialized with `active_session_id=None`.
- `after-cancel.png|txt`: sheet absent, draft remains in the composer.
  `sessions-after.txt` contains only the seed session `1999a3f5...`; `schedule-count.txt` is
  `0` (no durable task was scheduled).

## Final-tree verification logs

All logs in `verification/` were written on the final tracked tree before this receipt capture.

| Check | Result |
|---|---|
| `cargo test -p codegg-tui --lib -- composer` | 133 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- seam` | 9 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- task` | 110 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- observe` | 38 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- workspace_dashboard` | 84 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- prompt` | 127 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- presence` | 10 passed; 0 failed |
| `check_no_session_named_refusals.py --self-test` | pass |
| `check_toast_disposition.py --self-test` | pass (14 cases) |
| `check_no_session_named_refusals.py` | exit 1 — 31 problem(s); 107 observed site(s), 116 recorded entry(ies) |
| `check_toast_disposition.py` | exit 1 — 35 problem(s); 540 observed site(s), 623 recorded entry(ies) |
| `scripts/verify.sh quick` | exit 1 — 146 guards passed, 2 failed in 84.5s (the two disposition guards only; stops before workspace type-check) |

Thus S007 §13.5 is not met: the quick gate is red pending the owner manifest-policy decision, and
the candidate tree remains a mixed multi-milestone worktree. No manifest was hand-edited, no guard
was weakened or skipped, and no policy was inferred.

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
- Acceptance itself is not claimed. Independent acceptance review on 2026-12-14 returned FAIL on
  open gates (red quick/manifest-policy decision, mixed unreviewable tree); see `007-status.md`.

## Files and reproduction

- `provenance.txt` — tree hashes, binary hash/size/mtime, build and runner environment.
- `driver/run-s007-live-r2.sh` — the capture driver (`bash -n` passes); `driver.log` and
  `captures.log` are the final run's logs.
- `git-status-at-run.txt`, `git-diff-stat-at-run.txt` — tree snapshot identity at run time.
- `provider/` — synthetic provider script/config/log/request log/provenance/port.
- `fresh/`, `prompt/`, `observe/`, `task/` — per-surface frames, manifests, collection records,
  identities, session/schedule/trust observations.
- `verification/` — final-tree test, self-test, live-guard and quick-gate logs.

To reproduce, build `target/debug/codegg` from the candidate tree, ensure the owned runtime paths
under `target/s7r` and the `tui-test` sessions for this package are absent (the driver refuses to
mix runs), and run `plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r2/driver/run-s007-live-r2.sh`
from the repository root. Leave owner catalog/trust state untouched.

## Source verification

Verified 2026-12-14 against `provenance.txt`, the final `driver.log` / `captures.log`, the
per-surface identity/manifest/session/schedule/trust records, `provider/provider-provenance.txt`
and `provider/provider-requests.log`, and the `verification/` logs listed above. The candidate
tree hashes and binary hash were rechecked after the run; see `provenance.txt` for the
authoritative values.
