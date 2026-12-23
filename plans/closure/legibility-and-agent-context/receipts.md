# Legibility and Agent Context — Live List-Scroll Receipts

Status: closing

Source subsystem roadmap: `plans/subsystems/legibility-and-agent-context-roadmap.md` §7
List contract plan: `plans/implementation/legibility-and-agent-context/002-tui-list-contract.md`
Repository baseline: `d32161e87` (2026-12-03), built from a working tree with concurrent edits.

## 1. How these receipts were taken

The receipts are live screenshots of the real `target/debug/codegg` binary driving
the `tui-test` CLI over the `xtermjs` backend. Each is an SVG render of the
terminal at the stated size. The binary is:

| Field | Value |
|---|---|
| Path | `target/debug/codegg` |
| Size | 465,219,488 bytes |
| mtime | 2026-12-03T02:40:04+0000 |
| SHA-256 | `279ce8a49dc2a48094c784a9cf4fef56bc052ba0c04303d099c84cce5885e734` |

`tui-test` is version 0.1.1. Each surface was captured at 150x45 and 240x45;
`/themes` in both wrap states at each size. The backend was `xtermjs` and the
output format SVG. The 240x45 receipts repeat each block below with
`run leg240 240` and `--session leg240`.

The run used an **isolated lane**, not the owner's live daemon. The lane sets
`HOME`, `CODEGG_DAEMON_HOME`, `CODEGG_DATA_HOME`, `CODEGG_TUI_CONFIG`,
`XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `XDG_CACHE_HOME` under
`/tmp/codegg-receipt-legibility`, and runs its own daemon on
`/tmp/codegg-receipt-legibility/daemon/core.sock`. The lane repository is a fresh
`git init -b main` with one commit.

The owner's daemon socket is `~/Library/Application Support/codegg/core.sock`.
Its metadata was read before and after the run: `mtime=2026-12-02T23:23:30+0000,
size=0` both times. The daemon was never contacted, restarted, or stopped.

### Lane and daemon

```bash
repo=/Users/davidbowman/projects/codegg/.worktrees/feat-auto-20261128-eff72923
lane=/tmp/codegg-receipt-legibility
codegg=$repo/target/debug/codegg
T=/Users/davidbowman/.local/bin/tui-test

mkdir -p "$lane"/{home,daemon,data,run,state,cache,config}
git -C "$lane" init -q -b main repo
printf '# lane repo\n\nIsolated repository for legibility receipts.\n' > "$lane/repo/README.md"
git -C "$lane/repo" add README.md
git -C "$lane/repo" -c user.email=receipts@example.invalid \
  -c user.name=receipts commit -q -m seed

export HOME=$lane/home
export CODEGG_DAEMON_HOME=$lane/daemon
export CODEGG_DATA_HOME=$lane/data
export CODEGG_TUI_CONFIG=$lane/config/config.json
export XDG_RUNTIME_DIR=$lane/run
export XDG_STATE_HOME=$lane/state
export XDG_CACHE_HOME=$lane/cache

# `daemon start` blocks in the foreground, so it is run in the background.
(cd "$lane/repo" && "$codegg" daemon start --endpoint "$lane/daemon/core.sock") &
for i in $(seq 1 30); do [ -S "$lane/daemon/core.sock" ] && break; sleep 1; done
```

The roster was reloaded by restarting the lane daemon and starting the TUI
session with `--restart`. Reusing a running session kept the earlier roster.

### Driver helpers

```bash
run() {  # run <session> <cols>
  "$T" --session "$1" run --restart --backend xtermjs --cols "$2" --rows 45 \
    --cwd "$lane/repo" \
    --env "HOME=$HOME" \
    --env "CODEGG_DAEMON_HOME=$CODEGG_DAEMON_HOME" \
    --env "CODEGG_DATA_HOME=$CODEGG_DATA_HOME" \
    --env "CODEGG_TUI_CONFIG=$CODEGG_TUI_CONFIG" \
    --env "XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" \
    --env "XDG_STATE_HOME=$XDG_STATE_HOME" \
    --env "XDG_CACHE_HOME=$XDG_CACHE_HOME" \
    "$codegg"
}

press() {  # press <session> <count> <key>
  local keys=() i
  for ((i = 0; i < $2; i++)); do keys+=("$3"); done
  "$T" --session "$1" key press "${keys[@]}"
}

shot() {  # shot <session> <file>
  "$T" --session "$1" screenshot \
    -o "$repo/plans/closure/legibility-and-agent-context/receipts/$2"
}
```

### /agents

The built-in roster is ten rows, which fits the box, so the lane's global agent
root was seeded with thirty one-line definitions. They are ordinary agent files,
read through the product's own discovery; no UI state was injected.

```bash
agents="$HOME/Library/Application Support/codegg/agents"
mkdir -p "$agents"
for i in $(seq -w 1 30); do
  printf '[agent]\nname = "lane-scroll-%s"\ndescription = "Lane-local roster row %s, created to exercise list scrolling."\nmode = "All"\nselectable = false\nsubagent = true\ndefault = false\n' \
    "$i" "$i" > "$agents/lane-scroll-$i.toml"
done

"$codegg" daemon stop
(cd "$lane/repo" && "$codegg" daemon start --endpoint "$lane/daemon/core.sock") &
for i in $(seq 1 30); do [ -S "$lane/daemon/core.sock" ] && break; sleep 1; done

run leg150 150
"$T" --session leg150 wait idle --timeout 10000
"$T" --session leg150 submit '/agents'
"$T" --session leg150 wait idle --timeout 8000
press leg150 25 Down
shot leg150 agents-150x45.svg

run leg240 240
# repeated for 240x45: submit '/agents', press 25 Down, shot leg240 agents-240x45.svg
```

### /themes

The picker opens on the active theme, `Cyber Red`, which is the twelfth entry.
Eleven `Up` presses reach `acton`, the first. One `k` then wraps to `Zenburn`,
the last; one `j` returns to `acton`.

```bash
run leg150 150
"$T" --session leg150 wait idle --timeout 10000
"$T" --session leg150 submit '/themes'
"$T" --session leg150 wait idle --timeout 8000
press leg150 11 Up
press leg150 1 k
shot leg150 themes-wrap-150x45.svg
press leg150 1 j
shot leg150 themes-ring-150x45.svg
```

### /models

The lane has no provider, so the list is empty. The filter is still driven: `i`,
then `gpt`.

```bash
run leg150 150
"$T" --session leg150 wait idle --timeout 10000
"$T" --session leg150 submit '/models'
"$T" --session leg150 wait idle --timeout 8000
"$T" --session leg150 key press i
"$T" --session leg150 type 'gpt'
press leg150 2 Down
shot leg150 models-150x45.svg
```

### /files

The lane repository was given forty root-level files so the list exceeds the
box. They are ordinary files in the tree.

```bash
for i in $(seq -w 1 40); do
  printf '# module %s\n\nLane fixture file for the file-list receipt.\n' "$i" \
    > "$lane/repo/module-$i.md"
done

run leg150 150
"$T" --session leg150 wait idle --timeout 10000
"$T" --session leg150 submit '/files'
"$T" --session leg150 wait idle --timeout 8000
press leg150 30 Down
shot leg150 files-150x45.svg
```

### /sessions

The lane had no sessions. `Ctrl+N` opens a session, and a one-line submit makes
it durable. No provider is configured, so the turn cannot run and every record
is `Untitled  0msgs`. The records were created in batches of five; a single
loop of thirty-eight tripped the composer's multiline editor and was abandoned.

```bash
for i in 1 2 3 4 5; do
  "$T" --session leg150 key press 'Ctrl+N'
  "$T" --session leg150 type "lane session $i"
  "$T" --session leg150 key press Enter
  "$T" --session leg150 wait idle --timeout 4000
done
# repeated in batches of five until the list exceeded the viewport

"$T" --session leg150 submit '/sessions'
"$T" --session leg150 wait idle --timeout 8000
press leg150 20 Down
shot leg150 sessions-150x45.svg
```

## 2. The receipts

`/themes` carries two file names per size because the ring has two states:
`themes-wrap` records the top-to-last step, `themes-ring` records the
last-to-first step.

| Receipt | What it shows |
|---|---|
| `receipts/agents-150x45.svg` | `/agents` at 150x45 after 25 `Down`: the pointer is on `lane-scroll-22`, and `lane-scroll-16` through `lane-scroll-21` are still painted above it. |
| `receipts/agents-240x45.svg` | The same state at 240x45: pointer on `lane-scroll-22`, six rows still painted above it. |
| `receipts/themes-wrap-150x45.svg` | `/themes` at 150x45 after one `k` from `acton`: the pointer is on `Zenburn`, the last entry, with nineteen rows above it painted. |
| `receipts/themes-ring-150x45.svg` | `/themes` at 150x45 after one `j` from `Zenburn`: the pointer is back on `acton`, the first entry. |
| `receipts/themes-wrap-240x45.svg` | The same one-`k` wrap at 240x45. |
| `receipts/themes-ring-240x45.svg` | The same one-`j` return at 240x45. |
| `receipts/models-150x45.svg` | `/models` at 150x45 after `i` and `gpt`: the filter row reads `filter: gpt` and the body says `(no matches)`. No provider is configured. |
| `receipts/models-240x45.svg` | The same filtered empty state at 240x45. |
| `receipts/files-150x45.svg` | `/files` at 150x45 after 30 `Down`: the highlighted row is `module-30`, and `module-20` through `module-29` are still painted above it. |
| `receipts/files-240x45.svg` | The same state at 240x45: highlighted `module-30` with ten rows painted above it. |
| `receipts/sessions-150x45.svg` | `/sessions` at 150x45 after 20 `Down`: the newest rows have scrolled off and the pointer is five rows below the top of the painted window. |
| `receipts/sessions-240x45.svg` | The same scrolled state at 240x45. The dialog has no filter input. |

## 3. What the receipts prove

The property is the same on every scrolled surface: **after moving the pointer
below the first screenful, the rows above the pointer are still painted.** The
pointer is not the first row of the window. That is the regression the milestone
targets; a box that re-derived its window from the cursor put the pointer on the
top row and pushed every earlier row off.

- **/agents, 150x45.** `receipts/agents-150x45.svg`. Twenty-five `Down` presses
  from `build` put the pointer on `lane-scroll-22`, the twenty-sixth row of
  forty. The window starts at `lane-scroll-16`, the twentieth row. Six rows
  between the top of the window and the pointer are painted, and the nineteen
  rows above the window are scrolled off.
- **/agents, 240x45.** `receipts/agents-240x45.svg`. The same twenty-five
  presses and the same window at the wider size.
- **/files, 150x45.** `receipts/files-150x45.svg`. Thirty `Down` presses from
  `README.md` put the pointer on `module-30`. The window starts at
  `module-20`, so ten rows above the pointer are painted.
- **/files, 240x45.** `receipts/files-240x45.svg`. The same ten rows above the
  pointer at the wider size.
- **/sessions, 150x45.** `receipts/sessions-150x45.svg`. Twenty `Down` presses
  leave the pointer on the sixth painted row, with five rows above it and the
  newest rows scrolled off.
- **/sessions, 240x45.** `receipts/sessions-240x45.svg`. The same movement at
  the wider size. The list is unfiltered: the header carries `sort`, `search`
  and `scope` labels, but there is no filter input and no `i filter` verb.
- **/themes, 150x45 and 240x45.** `receipts/themes-wrap-150x45.svg` and
  `receipts/themes-wrap-240x45.svg` show one `k` from `acton` landing on
  `Zenburn`, the last entry, with nineteen rows still painted above it. This is
  `ScrollPolicy::Wrap` on the one ring list. `receipts/themes-ring-150x45.svg`
  and `receipts/themes-ring-240x45.svg` show one `j` from `Zenburn` returning
  to `acton`.

## 4. What these receipts do not show

- **The lane has no provider.** `/models` is empty. Its receipts show the
  filter row staying put over an empty body, not a list moving under it. That is
  the honest state of this lane, not a defect.
- **The session rows are contentless.** The turn could not run without a
  provider, so every row is `Untitled  0msgs`. The list movement is real; the
  row text is not representative of a working session.
- **Two lists were made long enough to scroll.** Thirty agent definitions and
  forty repository files are lane setup this receipt depends on. Without them
  the roster is ten rows and the file list is one row, and neither scrolls.
- **No before-and-after.** The pre-milestone binary was not run. The receipts
  show the current behaviour; they do not compare it with the defect.
- **The worktree was dirty.** Other agents were editing the tree during the
  build. `crates/codegg-tui/src/components/list_paint.rs` and the list contract
  plan were untracked at this build, and the build reported
  `paint_list_lines` as unused. The receipts measure the binary's behaviour,
  not the completed unification of every list box onto one painter.
- **One pre-existing banner.** `run_store_unavailable` and the sidebar's
  `not a git repo` appear in some receipts. They are documented in
  `plans/closure/tui-workspace-and-panel-surface-corrective/m009-m010-receipt.md`
  and are not from this line.
- **macOS only.** Every receipt is macOS. The terminal is the `xtermjs`
  backend driven through a PTY, rendered to SVG by `tui-test`; it is not a
  photograph of a native terminal window.
- **The owner's daemon is out of scope.** The receipts were taken against a
  lane daemon that matches this tree. They say nothing about what the owner's
  running daemon will show until it is restarted on this tree.

## 5. Verification of the workstream as a whole

Taken on `d32161e87` plus the seven milestones, 2026-12-03.

| Command | Result |
|---|---|
| `scripts/verify.sh quick` | exit 0, "Quick verification passed." |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | exit 0 |
| `cargo fmt --all --check` | exit 0 |
| `cargo nextest run --workspace --locked --profile ci` | 18,357 run, 18,357 passed (2 leaky), 12 skipped |
| `cargo test -p codegg-tui --lib` | 3,491 passed, 1 ignored |
| `cargo test -p codegg --lib` | 5,343 passed, 5 ignored |
| `cargo test -p codegg --test core_daemon` | 488 passed |
| `cargo test -p codegg-tui --test security_permission` | 55 passed |
| `python3 scripts/audit_legibility.py --check` | nine gated metrics, all `ok` |
| `python3 scripts/check_comment_budget.py` | R1–R7 pass |
| `python3 scripts/check_doc_budget.py`, `check_first_party_skills.py` | pass |

`scripts/verify.sh full` **does not pass**, and no milestone record claims it
does. It ran quick, clippy, the sandbox helper build and the whole nextest sweep
clean, then exited 100 in the bounded feature pass: 5,397 of 5,531 tests passed
and 2 failed, both in `codegg::lsp_test_support lsp_completion_trajectory` —
`a_document_the_server_never_saw_is_unsynced_despite_a_warm_server` (panics on
"the txt push must fail") and
`a_warmed_server_returns_typed_candidates_with_explicit_applicability`
(`NotReady` where the test expects `Ready`). Six members of that family fail the
same way when the family runs alone, on three consecutive runs including
`--test-threads=1`.

The failures are not this workstream's:

- every source file the family depends on — `tests/lsp_test_support/`,
  `src/lsp/`, `crates/egglsp/`, `src/core/daemon_documents.rs` and
  `src/core/daemon_lsp*.rs` — is token-identical to `d32161e87` once comments
  and whitespace are normalised, apart from one test appended to
  `crates/egglsp/src/restart.rs` that compiles only under `cfg(test)`;
- `handle_request` and `handle_request_for_client` are identical, and
  `src/core/daemon.rs` changes code only inside `handle_chat_request`,
  `handle_chat_action_submit`, the 28 `chat_*` helpers they were split into and
  two argument bundles — no LSP arm, and no LSP path reaches them;
- the family was last modified in `4f89b4b05` (2026-10-22).

A baseline rebuild was not run to confirm the failure at `d32161e87` directly:
the target directory holds 174 GB against 21 GB free on this machine, so a
second tree does not fit. The evidence is source equivalence, not a second run.
