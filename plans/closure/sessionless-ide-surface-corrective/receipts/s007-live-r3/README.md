# S007 isolated live receipt package — `s007-live-r3`

Status: evidence package for open S007. This is not an acceptance or closure record; S007 remains
active and not closed. The actual status and blockers are recorded in
`plans/closure/sessionless-ide-surface-corrective/007-status.md`.

This package records one complete isolated four-surface capture run (fresh, prompt, observe, task)
of the committed S007 TUI candidate on 2026-12-14, from `2026-12-14T21:27:03Z` to
`2026-12-14T21:27:55Z`. `provenance.txt` is authoritative for the exact tree and binary the run
was bound to. It supersedes `s007-live-r2` only as candidate-bound evidence: `r2` remains the
historical mixed-tree receipt and was not edited.

## Candidate identity at capture

| Item | Value |
|---|---|
| Repository | `/Users/davidbowman/projects/codegg/.worktrees/s007cand` |
| Branch / HEAD | `work/s007-reviewable-candidate-20261214` / `c0ddcfa9b0499f891f05bbe4d2b3952eb763c744` |
| Tree state | clean tracked tree; `git_diff_stat_lines=0`, `git_diff_sha256=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`, `git_status_sha256=621faa59d23f7c673f2244c07d23526210837e1b0fa0da2293b5ce59c3e24f71` (only this untracked receipt package) |
| Binary | `target/debug/codegg` SHA-256 `2f347d0a0d22e0e9f794921b5dc41f3ffbf112575a463f901951aa4c4882d872`, 521,106,064 bytes, mtime `2026-12-14T21:26:49Z` |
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
  `tui-launch` binding for the synthetic fresh project:
  `9b09f309-3585-4175-8ed3-bb21fa81160f|.../target/s7r/w/fresh-project|a16fc205-d6cb-476e-bac4-de9be4f33069|tui-launch`.
- Provider: `provider/mock_provider.py`, PID 28986 at capture time, bound to IPv4 loopback
  `127.0.0.1:62248` only, model `openai/s007-synthetic`, dummy token
  `s007-local-dummy-token`; no real credentials or external provider traffic. The request log
  contains only 14 `GET /v1/models` and 8 `POST /v1/chat/completions` requests (provider log and
  request log are in `provider/`). The driver's `trap cleanup EXIT` stopped the provider at the end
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
painted IDE with the `Agent Access` trust box, then `Ask anything` after trust is allowed, with
`PROJECTS` listing `fresh-project`. `trust-rows.txt` shows the synthetic fresh project
`allowed`; `workspace-bindings.txt` shows the `tui-launch` workspace binding named above.

### prompt — tab-less selected project materializes on prompt

Directory: `prompt/`. `identity.txt` records seed session
`651320d0-c6bb-4cf7-ba42-68e79c6eeba7`, anchor project
`5aecfeeb-9a1c-492d-b442-d8755c107444`, target project
`854b8cc5-5c01-44f6-8892-f2a9624ad190`, target workspace
`51864593-33e3-44de-a509-07e559420015`.

- `before-tab-manifest.json`: anchor project only; target project absent (`mode=target_absent`).
- `focused.txt` and `after.txt`: Workspace view with `anchor-prompt` and `target-prompt`,
  composer focused on `target-prompt`; after the prompt `S007_PROMPT_NO_TAB_ACTION`, the frame
  shows that prompt and `S007_SEED_REPLY` in `target-prompt`.
- `after-tab-manifest.json`: anchor tab preserved and target tab materialized with new session
  `d6f5f530-1d52-4d55-a865-2d5125663f66`, active project target,
  `active_session_id=d6f5f530-1d52-4d55-a865-2d5125663f66`.
- `sessions-after.txt`: two rows for the target workspace — new session `d6f5f530...` and seed
  session `651320d0...` — both carrying `S007_SEED_REPLY`. `schedule-count.txt` is `0`.
  `trust-at-action.txt` confirms unchanged synthetic trust.

### observe — read-only observation in the same tab-less state

Directory: `observe/`. `identity.txt` records seed session
`d6832e59-a990-49af-b7c3-4f2193676fa7`, anchor project
`e6ceb9b9-a844-4ee9-be05-42c4c4d121bf`, target project
`f685830e-4460-4fdc-88b6-b412360c3e21`, target workspace
`da240dce-ca98-4454-916e-1cc12bf94d51`.

- `before-tab-manifest.json`: anchor project only; target project absent (`mode=target_absent`).
- `after.txt` frame: `OBSERVING d6832e59-a990-49af-b7c3-… (read-only) · live`,
  `OBSERVED SESSION · READ-ONLY`, `Recent turn: completed`.
- `after-tab-manifest.json`: anchor tab preserved, target tab materialized for target project
  and workspace with `active_session_id=None` (observation creates no session).
- `sessions-after.txt`: only the seed session `d6832e59...` exists.
  `schedule-count.txt` is `0`.

### task — task sheet opens for the captured target, then cancels without scheduling

Directory: `task/`. `identity.txt` records seed session
`6e42c3db-7b4c-45af-9900-3b8549816dff`, anchor project
`28d613ac-f14b-4016-8c26-e8a0b4611364`, target project
`94493cd6-d576-48ea-89e1-c6a9fe3629bc`, target workspace
`74d0b55f-3b34-450f-bd50-67f811d3491a`.

- `before-tab-manifest.json`: anchor project only; target project absent (`mode=target_absent`).
- `task-mode-tab-manifest.json` and `after-tab-manifest.json` show anchor plus target tab
  materialized with `active_session_id=None`. `after.png|txt`: `Schedule Task` sheet open for
  `target-task`, task `S007 task-sheet evidence draft; do not schedule`, model
  `openai/s007-synthetic`.
- `after-cancel.png|txt`: sheet absent, draft remains in the composer.
  `sessions-after.txt` contains only the seed session `6e42c3db...`; `schedule-count.txt` is
  `0` (no durable task was scheduled).

## Final-tree verification logs

All logs in `verification/` were written on the committed candidate source tree (`c0ddcfa9b`)
after the receipt captures.

| Check | Result |
|---|---|
| `cargo test -p codegg-tui --lib -- composer` | 133 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- seam` | 9 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- task` | 107 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- observe` | 38 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- workspace_dashboard` | 82 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- prompt` | 129 passed; 0 failed |
| `cargo test -p codegg-tui --lib -- presence` | 10 passed; 0 failed |
| `check_no_session_named_refusals.py --self-test` | pass |
| `check_toast_disposition.py --self-test` | pass (14 cases) |
| `check_no_session_named_refusals.py` | pass — candidate's committed fragment refusal guard (`no session-named refusal in production source`); S006's manifest-backed refusal interface is not in this candidate |
| `check_toast_disposition.py` | pass — `555 site(s) across 55 file(s), 645 entr(ies)` |
| `scripts/verify.sh quick` | exit 0 — **148 guards passed, 0 failed** in 83.8s; workspace type-check passed |

No manifest was hand-edited, no guard was weakened or skipped, and no policy was inferred. The
candidate tree is clean at `c0ddcfa9b` with this receipt package as its only untracked addition.
S007 §13.5's separate S006 refusal-manifest interface dependency (and S006's rerun/session-residue
decision) remains outside this package; see `007-status.md`. The candidate's own quick gate is
green, but S007 is **not closed** pending independent acceptance and resolution of that S006
interface/dependency.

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
- Acceptance itself is not claimed. The prior independent acceptance review on 2026-12-14 returned
  FAIL on the open gates (then-red quick/manifest-policy, mixed unreviewable tree); independent
  re-acceptance on the committed candidate plus this r3 package (receipt HEAD `fcf322a27`)
  returned FAIL solely on the unmet S006 refusal-manifest interface and open S006
  rerun/session-residue owner decision, while confirming the S007 product outcome, clean tree and
  §11 logs with no confirmed high/medium product defect; see `007-status.md`.

## Files and reproduction

- `provenance.txt` — tree hashes, binary hash/size/mtime, build and runner environment.
- `driver/run-s007-live-r3.sh` — the capture driver (`bash -n` passes); `driver.log` and
  `captures.log` are the final run's logs.
- `git-status-at-run.txt`, `git-diff-stat-at-run.txt` — tree snapshot identity at run time.
- `provider/` — synthetic provider script/config/log/request log/provenance/port.
- `fresh/`, `prompt/`, `observe/`, `task/` — per-surface frames, manifests, collection records,
  identities, session/schedule/trust observations.
- `verification/` — final-tree focused tests, guard self-tests, live-guard outputs and quick-gate
  logs.

To reproduce, build `target/debug/codegg` from the candidate tree, ensure the owned runtime paths
under `target/s7r` and the `tui-test` sessions for this package are absent (the driver refuses to
mix runs), and run
`plans/closure/sessionless-ide-surface-corrective/receipts/s007-live-r3/driver/run-s007-live-r3.sh`
from the repository root. Leave owner catalog/trust state untouched.

## Source verification

Verified 2026-12-14 against `provenance.txt`, the final `driver.log` / `captures.log`, the
per-surface identity/manifest/session/schedule/trust records, `provider/provider-provenance.txt`
and `provider/provider-requests.log`, and the `verification/` logs listed above. The candidate
tree hashes and binary hash were rechecked after the run; see `provenance.txt` for the
authoritative values.
