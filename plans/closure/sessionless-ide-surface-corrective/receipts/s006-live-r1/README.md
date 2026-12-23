# S006 isolated live receipt package — `s006-live-r1`

Status: evidence package for S006. The closure record is
`plans/closure/sessionless-ide-surface-corrective/006-status.md`; this package does not itself
accept or close the milestone.

This package records one complete isolated five-surface capture run
(`reload`, `share`, `shell`, `goal`, `rerun`) of the committed S006 candidate on 2026-12-15,
from `2026-12-15T02:16:16Z` to `2026-12-15T02:16:48Z`. `provenance.txt` is authoritative for
the exact tree and binary the run was bound to.

## Candidate identity at capture

| Item | Value |
|---|---|
| Repository | `/Users/davidbowman/projects/codegg/.worktrees/s007cand` |
| Branch / HEAD | `work/s007-reviewable-candidate-20261214` / `3c5078a58675d9c06a35b02a41d8bc779b244a4a` |
| Tree state | clean tracked tree; `git_diff_stat_lines=0`, `git_diff_sha256=e3b0c442…`, `git_status_sha256=d80f61a4…` (only this untracked receipt package) |
| Binary | `target/debug/codegg` SHA-256 `ad5c91bfb3dc63b8229400265a0e477a511ff5ddf1e553653b27af855b495d5b`, 521,817,872 bytes, mtime `2026-12-15T02:02:12Z` |
| Sandbox helper | `target/debug/codegg-sandbox-helper` SHA-256 `8c47d91ea718436127a1980f2899ae7e15643f8b6e878f68bc67d455c901219d`, 1,504,176 bytes, mtime `2026-12-15T02:03:44Z` |
| Build | `cargo build --locked -p codegg-cli --bin codegg` and `cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper`; rustc/cargo 1.100.0; macOS 26.6.2 arm64 |
| Runner | `tui-test 0.1.1` (`/Users/davidbowman/.local/bin/tui-test`), isolated tui-test home `target/t6` |
| Runtime root | `target/s6r` (per-surface `HOME`, `CODEGG_DAEMON_HOME`, `CODEGG_TUI_CONFIG` and never-seen workspaces) |

The receipts were captured before the S006 closure/documentation commits. Do not reuse these
captures without re-attesting provenance and rerunning the affected checks.

## Isolation and synthetic provider

- Every surface uses its own fresh action HOME, daemon home and workspace under `target/s6r`; the
  tui-test sessions are short names `a1`–`e2`. The owner catalog, owner trust state,
  `~/Library/Application Support/codegg/` and `~/.codegg/sessions.db` were not read or modified.
- Workspace bindings and trust rows were queried read-only from each surface's isolated database;
  `workspace-bindings.txt` and session dumps are part of each surface directory.
- Provider: `provider/mock_provider.py`, bound to IPv4 loopback only, model
  `openai/s006-synthetic`, dummy token `s006-local-dummy-token`. The request log contains only
  **11 `GET /v1/models`** requests and no chat completions: these surfaces prove frontend actions
  and job history/rerun, not model inference. No real credentials or external provider traffic.
- Two host facilities are required by the fresh runtime and recorded in `provenance.txt`:
  the sibling `codegg-sandbox-helper` (fresh runtime policy is `workspace_write`) and the host
  `RUSTUP_HOME=/Users/davidbowman/.rustup` for `/test`'s `cargo test` dispatch. Without the
  helper a sandboxed process fails to start; without `RUSTUP_HOME` the test runner resolves the
  rustup shim instead of the real cargo. The driver fails early and names both when missing.

## Capture method

For each surface the driver:

1. Creates a fresh HOME, daemon home and never-seen workspace with only an ownership marker.
2. Launches the TUI with isolated `HOME`, `CODEGG_DAEMON_HOME`, `CODEGG_TUI_CONFIG`, `PATH`
   and `RUSTUP_HOME`, answers the first-launch trust box with `Enter`, waits for `Ask anything`,
   and records the first frame and DB workspace binding.
3. Performs the surface action, captures text and SVG frames (plus a filtered panel-manager frame
   for `goal`), and records session rows and workspace bindings from the isolated database.
4. Stops the TUI and daemon; the provider is stopped by the driver's `trap cleanup EXIT`.

The driver refuses to overwrite a screenshot or surface directory, refuses a non-empty runtime
root, and refuses an existing surface directory, so a run cannot mix with an earlier one.

## Surface results

### reload — WP-A

`/reload skills` in a fresh sessionless launch publishes
`Runtime assets published (generation 1): +38 -0 ~0 shadowed 0 invalid 1 retained 0`.
The session count before and after is `0` (`sessions-before.txt`, `sessions-after.txt`); no
session-named refusal appears. A bare `/reload` stays in the composer at baseline (it requires an
argument), which is why the receipt invokes `/reload skills`.

### share — WP-D

`/share` with no bound session opens the `Sessions` chooser (`sort: date`, `scope: this`) instead
of printing guidance to choose a session in `/sessions`. Session count remains `0`.

### shell — WP-C

`!!echo S006_SHELL_PROMOTE_OK` is staged and auto-promoted: the frame contains the command output
`S006_SHELL_PROMOTE_OK` and the toast
`Redacted shell output staged by the session; it will be included once in the next accepted turn`,
with `not in model context; /shell show 1, then press i to include`. The database then contains
exactly one session, `origin=action`, `title=Untitled`, bound to the launch project and workspace
(`156e568f-59f5-4bfe-b6f1-dcb55ee7a550`). No conversation-choice refusal appears. The fresh
`Route::Home` does not paint shell cells until promotion binds a session; the staged toast, the
output line and the retained Action row are the evidence.

### goal — WP-F

The panel manager is opened with `Shift+S`, filtered with `budget` (the only match for
`SidePanelId::Goal`'s hint; filtering `goal` also matches the Session row), and `Enter` loads
Goal. The panel renders `Nothing to show.` and the scope `the current project has no goal`
(`empty.txt`, plus whitespace-normalized `empty-normalized.txt` because the 29-column panel wraps
the scope). `Loading Goal`, `It opens here when it arrives.` and `No active goal` are absent.
Selecting Goal goes through the session seam, so the database contains one retained
`origin=action` locator (`2de549e8-0cfd-4b2d-afb2-4059ed2282d4`); that is seam behavior, not a
session-named refusal.

### rerun — WP-B

A synthetic Cargo workspace is created in the launch directory. `/test` starts with no bound
session and completes as a test run (`924397e8-cf90-4acd-9392-16fb626c69d2`, status `complete`,
`cargo test`, 0 sessions before it). The seed TUI is closed and the daemon kept alive. A second
fresh action HOME attaches to the same daemon and workspace; it is sessionless and shows
`Ask anything` with no trust box.

`/test history` opens `Test Run History` listing the parent run and `cargo test`. Pressing `r`
shows `Rerun accepted for 924397e8-cf90-4acd-9392-16fb626c69d2; child job … queued`. The child
test run `c2994f3d-a6d0-4369-982e-fb533bc2db67` reaches `complete`; its manifest records
`rerun.parent_run_id=924397e8-cf90-4acd-9392-16fb626c69d2`. The daemon retains exactly one
`origin=action` locator session (`08db34fa-d47d-41d3-98b9-702f629769d3`) and the refusal copy
`Rerun refused` / `bound session is required` is absent.

## What this package does not claim

- No agent turn or model reply: the synthetic provider is used for the model catalog only.
- No live capture of the denied-rerun or ambiguous-create residue path. That policy (retain and
  report, no automatic cleanup or retry) is covered by the S006 unit and daemon integration tests
  and is not exercised by this happy-path receipt.
- No durable idempotency or deletion/admission serialization; ADR-0093 records the residual race.
- No recorded-source rerun live capture; unit and daemon tests cover recorded-source precedence.
- No task mutation, no live observer forwarding, and no capacity-refusal frame.
- Acceptance or closure is not claimed by this package; see `006-status.md`.

## Files and reproduction

- `provenance.txt` — tree hashes, binary/sandbox-helper hashes and sizes, build/runner environment.
- `driver/run-s006-live-r1.sh` — the capture driver; `driver.log` and `captures.log` are the
  final run's logs.
- `git-status-at-run.txt`, `git-diff-stat-at-run.txt` — tree snapshot identity at run time.
- `provider/` — synthetic provider script/config/log/request log/provenance/port.
- `reload/`, `share/`, `shell/`, `goal/`, `rerun/` — per-surface frames, text captures,
  session/workspace observations, and (for rerun) parent/child manifests and run indexes.

To reproduce:

```bash
cd /Users/davidbowman/projects/codegg/.worktrees/s007cand
CARGO_BUILD_JOBS=2 cargo build --locked -p codegg-cli --bin codegg
CARGO_BUILD_JOBS=2 cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper
plans/closure/sessionless-ide-surface-corrective/receipts/s006-live-r1/driver/run-s006-live-r1.sh
```

The run leaves only this untracked package in `git status` and removes no owner state.
