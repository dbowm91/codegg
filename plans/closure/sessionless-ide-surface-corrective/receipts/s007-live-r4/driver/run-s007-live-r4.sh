#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$SCRIPT_DIR/../../../../../.." && pwd)"
PKG="$(cd "$SCRIPT_DIR/.." && pwd)"
RT="$REPO/target/s7r"
TUI_TEST="/Users/davidbowman/.local/bin/tui-test"
CODEGG="$REPO/target/debug/codegg"
TUI_HOME="$REPO/target/t"
SAFE_PATH="/Users/davidbowman/.local/bin:/usr/local/bin:/usr/bin:/bin"
APP_PATH="$REPO/target/debug:/Users/davidbowman/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
SURFACES="$*"
if [ -z "$SURFACES" ]; then SURFACES="fresh prompt observe task"; fi
LOG="$PKG/driver.log"
CAP_LOG="$PKG/captures.log"
CFG="$PKG/provider/config.jsonc"
PROVIDER_DIR="$PKG/provider"
PROVIDER_PORT_FILE="$PROVIDER_DIR/provider-port.txt"
PROVIDER_PID=""
S=""
CUR_DAEMON_HOME=""
CUR_DAEMON_HOME_ROOT=""
CUR_CHILD_HOME=""
CUR_MANIFEST_FLOOR=""
TUI_PREFIX=""
OUT=""
PS=""
PA=""
PD=""
ANCHOR=""
TARGET=""
SEED_SESSION_ID=""
TARGET_PROJECT_ID=""
ANCHOR_PROJECT_ID=""
TARGET_WORKSPACE_ID=""

mkdir -p "$PROVIDER_DIR" "$TUI_HOME"
printf '' > "$LOG"
printf '' > "$CAP_LOG"

log() { printf '[%s] %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" | tee -a "$LOG"; }
die() { log "ERROR: $*"; exit 1; }

cleanup() {
  if [ -n "$S" ]; then
    tui close >> "$LOG" 2>&1 || true
    tui daemon stop >> "$LOG" 2>&1 || true
    S=""
  fi
  if [ -n "$CUR_DAEMON_HOME" ] && [ -n "$CUR_DAEMON_HOME_ROOT" ]; then
    env -i HOME="$CUR_CHILD_HOME" CODEGG_DAEMON_HOME="$CUR_DAEMON_HOME_ROOT" PATH="$APP_PATH" \
      "$CODEGG" daemon stop >> "$LOG" 2>&1 || true
    CUR_DAEMON_HOME=""
    CUR_DAEMON_HOME_ROOT=""
  fi
  if [ -n "$PROVIDER_PID" ]; then
    kill "$PROVIDER_PID" 2>/dev/null || true
    wait "$PROVIDER_PID" 2>/dev/null || true
    PROVIDER_PID=""
  fi
}
trap cleanup EXIT

tui() {
  env -i HOME="$TUI_HOME" PATH="$SAFE_PATH" TERM=xterm-256color TMPDIR=/tmp \
    USER=davidbowman LOGNAME=davidbowman LANG=en_US.UTF-8 \
    "$TUI_TEST" --session "$S" "$@"
}

wait_idle() {
  tui wait idle --timeout 30000 >> "$LOG" 2>&1 || log "warning: wait idle timed out"
}

shot() {
  local out="$1"
  [ ! -e "$out" ] || die "refusing to overwrite screenshot $out"
  wait_idle
  tui screenshot "$out" >> "$LOG" 2>&1 || die "screenshot failed: $out"
  printf 'screenshot %s at %s sha256=%s\n' "$out" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(shasum -a 256 "$out" | awk '{print $1}')" >> "$CAP_LOG"
}

capture_text() {
  local out="$1"
  [ ! -e "$out" ] || die "refusing to overwrite text capture $out"
  tui text > "$out" || die "text capture failed: $out"
  printf 'text %s at %s sha256=%s\n' "$out" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(shasum -a 256 "$out" | awk '{print $1}')" >> "$CAP_LOG"
}

live_tui_pid() {
  local daemon_home="$1"
  local child_home="$2"
  ps eww -ax -o pid=,command= | awk -v bin="$CODEGG" -v env="CODEGG_DAEMON_HOME=$daemon_home" -v home="HOME=$child_home" 'index($0, bin) > 0 && index($0, "daemon start") == 0 && index($0, env) > 0 && index($0, home) > 0 {print $1}' | head -1
}

capture_live_manifest() {
  local outdir="$1" label="$2" daemon_home="$3" child_home="$4" floor="${5:-}"
  local out="$outdir/$label-tab-manifest.json"
  local collection="$outdir/$label-manifest-collection.txt"
  local src="$child_home/Library/Application Support/codegg/tui/tab_manifest.json"
  [ ! -e "$out" ] || die "refusing to overwrite manifest copy $out"
  [ -f "$src" ] || die "live manifest absent: $src"
  local before_hash after_hash pid src_stat collected_at src_epoch="" floor_epoch=""
  local attempt=1 attempts_used=0 attempt_notes=""
  while [ "$attempt" -le 4 ]; do
    wait_idle
    sleep 1
    before_hash="$(tui text | shasum -a 256 | awk '{print $1}')"
    tui key press F12 >> "$LOG" 2>&1 || die "F12 wake failed for $outdir/$label"
    sleep 0.5
    after_hash="$(tui text | shasum -a 256 | awk '{print $1}')"
    if [ "$before_hash" = "$after_hash" ]; then
      attempts_used="$attempt"
      break
    fi
    tui text > "$outdir/$label-f12-attempt-$attempt-before.txt"
    sleep 0.8
    tui text > "$outdir/$label-f12-attempt-$attempt-after.txt"
    attempt_notes+="f12_attempt_$attempt_text_changed=before_hash=$before_hash after_hash=$after_hash; saved $outdir/$label-f12-attempt-$attempt-{before,after}.txt for comparison\n"
    attempt=$((attempt + 1))
    sleep 1
  done
  [ -n "$before_hash" ] && [ "$before_hash" = "$after_hash" ] || die "visible text did not stabilize across unbound F12 after $attempt attempts for $outdir/$label"
  src_epoch="$(stat -f '%m' "$src")"
  if [ -n "$floor" ]; then
    [ -f "$floor" ] || die "missing manifest mtime floor $floor"
    floor_epoch="$(stat -f '%m' "$floor")"
    [ "$src_epoch" -ge "$floor_epoch" ] || die "live manifest predates launch marker ($src_epoch < $floor_epoch) for $outdir/$label"
  fi
  pid="$(live_tui_pid "$daemon_home" "$child_home")"
  [ -n "$pid" ] || die "no live TUI pid found for daemon=$daemon_home home=$child_home"
  kill -0 "$pid" 2>/dev/null || die "TUI pid $pid not alive at manifest capture"
  collected_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  src_stat="$(stat -f 'size=%z mtime=%Sm' -t '%Y-%m-%dT%H:%M:%SZ' "$src")"
  cp "$src" "$out"
  {
    echo "label=$label"
    echo "collected_at_utc=$collected_at"
    echo "source_manifest=$src"
    echo "source_stat_at_capture=$src_stat"
    echo "source_mtime_epoch=$src_epoch"
    echo "launch_marker=$floor"
    echo "launch_marker_mtime_epoch=$floor_epoch"
    echo "copy_sha256=$(shasum -a 256 "$out" | awk '{print $1}')"
    echo "live_tui_pid=$pid"
    echo "live_tui_alive_at_capture=yes"
    echo "live_tui_ps=$(ps -p "$pid" -o pid=,lstart=,etime=,command=)"
    echo "visible_text_hash_before_f12=$before_hash"
    echo "visible_text_hash_after_f12=$after_hash"
    echo "f12_stability_attempts=$attempts_used"
    if [ -n "$attempt_notes" ]; then printf '%b' "$attempt_notes"; fi
    echo "receipt_related_codegg_processes (command contains runtime_root $RT; unrelated pre-existing codegg processes excluded):"
    ps eww -ax -o pid=,command= | grep -F "$CODEGG" | grep -F "$RT" | grep -v grep || true
    echo "collection_method=while the action TUI process (pid above) was alive: waited 1s past the 500ms manifest debounce, sent unbound F12 to wake the event loop so the pending snapshot flushed, verified the visible text hash was unchanged, verified the manifest mtime is at or after the action launch marker, then copied the manifest file. The collection timestamp and source stat are recorded here; the manifest schema currently leaves written_at null."
  } > "$collection"
  printf 'manifest %s at %s sha256=%s pid=%s\n' "$out" "$collected_at" "$(shasum -a 256 "$out" | awk '{print $1}')" "$pid" >> "$CAP_LOG"
}

daemon_db() { printf '%s/Library/Application Support/codegg/codegg.db' "$1"; }

q_db() {
  local db="$1" sql="$2"
  sqlite3 "file:$db?mode=ro" "$sql"
}

manifest_check() {
  local manifest="$1" mode="$2" target_id="$3" anchor_id="$4" out="$5"
  python3 - "$manifest" "$mode" "$target_id" "$anchor_id" > "$out" <<'PY'
import json, sys
path, mode, target, anchor = sys.argv[1:5]
data = json.load(open(path, encoding="utf-8"))
tabs = data.get("ordered_tabs", [])
ids = [t.get("project_id") for t in tabs]
lines = [
    f"manifest={path}",
    f"mode={mode}",
    f"target_project_id={target}",
    f"anchor_project_id={anchor}",
    f"written_at={data.get('written_at')!r}",
    f"daemon_instance_hint={data.get('daemon_instance_hint')!r}",
    f"tab_project_ids={ids}",
    f"active_project_id={data.get('active_project_id')}",
    f"active_session_id={data.get('active_session_id')}",
]
if mode == "target_absent":
    assert len(tabs) == 1, f"expected one tab before action, got {len(tabs)}"
    assert ids == [anchor], f"expected anchor-only tab {anchor}, got {ids}"
    assert target not in ids, "target project must have no tab before action"
    assert data.get("active_project_id") == anchor
elif mode == "target_present":
    matches = [t for t in tabs if t.get("project_id") == target]
    assert len(matches) == 1, f"expected exactly one target tab, got {matches}"
    assert anchor in ids and len(tabs) == 2, f"anchor tab must be preserved; tabs={ids}"
    assert data.get("active_project_id") == target, "target tab must be active"
    lines.append(f"target_tab={matches[0]}")
elif mode == "target_present_session":
    matches = [t for t in tabs if t.get("project_id") == target]
    assert len(matches) == 1, f"expected exactly one target tab, got {matches}"
    assert anchor in ids and len(tabs) == 2, f"anchor tab must be preserved; tabs={ids}"
    assert data.get("active_project_id") == target, "target tab must be active"
    assert matches[0].get("session_id"), "prompt path must bind a session to the target tab"
    assert data.get("active_session_id") == matches[0].get("session_id")
    lines.append(f"target_tab={matches[0]}")
else:
    raise SystemExit(f"unknown mode {mode}")
print("\n".join(lines))
PY
  cat "$out" >> "$LOG"
}

start_provider() {
  [ -x "$CODEGG" ] || die "missing candidate binary $CODEGG"
  [ -x "$TUI_TEST" ] || die "missing tui-test $TUI_TEST"
  pgrep -f "python3 $PROVIDER_DIR/mock_provider.py" >/dev/null 2>&1 && die "provider already running"
  printf '' > "$PROVIDER_DIR/provider-requests.log"
  rm -f "$PROVIDER_PORT_FILE"
  python3 "$PROVIDER_DIR/mock_provider.py" > "$PROVIDER_DIR/provider.log" 2>&1 &
  PROVIDER_PID=$!
  local i=0
  while [ ! -s "$PROVIDER_PORT_FILE" ]; do
    i=$((i + 1))
    [ "$i" -lt 100 ] || die "mock provider port file did not appear"
    sleep 0.1
  done
  local port
  port="$(cat "$PROVIDER_PORT_FILE")"
  cat > "$CFG" <<JSON
{
  "model": "openai/s007-synthetic",
  "provider": {
    "openai": {
      "base_url": "http://127.0.0.1:$port/v1",
      "api_key": "s007-local-dummy-token",
      "models": {
        "s007-synthetic": {
          "name": "S007 synthetic loopback"
        }
      }
    }
  }
}
JSON
  {
    echo "provider_pid=$PROVIDER_PID"
    echo "provider_port=$port"
    echo "provider_bind=127.0.0.1 (IPv4 loopback only)"
    echo "provider_model=openai/s007-synthetic"
    echo "provider_credentials=dummy token s007-local-dummy-token; no real credentials"
    echo "provider_script=$PROVIDER_DIR/mock_provider.py"
    echo "provider_config=$CFG"
  } > "$PROVIDER_DIR/provider-provenance.txt"
  log "mock provider listening on 127.0.0.1:$port pid=$PROVIDER_PID"
}

write_provenance() {
  {
    echo "run_started_utc=$1"
    echo "repo=$REPO"
    echo "git_branch=$(git -C "$REPO" rev-parse --abbrev-ref HEAD)"
    echo "git_head=$(git -C "$REPO" rev-parse HEAD)"
    echo "git_status_sha256=$(git -C "$REPO" status --porcelain=v1 | shasum -a 256 | awk '{print $1}')"
    echo "git_diff_sha256=$(git -C "$REPO" diff | shasum -a 256 | awk '{print $1}')"
    echo "git_diff_stat_lines=$(git -C "$REPO" diff --stat | wc -l | tr -d ' ')"
    echo "binary_path=$CODEGG"
    echo "binary_sha256=$(shasum -a 256 "$CODEGG" | awk '{print $1}')"
    echo "binary_size=$(stat -f '%z' "$CODEGG")"
    echo "binary_mtime=$(stat -f '%Sm' -t '%Y-%m-%dT%H:%M:%SZ' "$CODEGG")"
    echo "build_command=cargo build --locked -p codegg-cli --bin codegg"
    echo "build_completed_utc=$(stat -f '%Sm' -t '%Y-%m-%dT%H:%M:%SZ' "$CODEGG")"
    echo "rustc=$(rustc --version)"
    echo "cargo=$(cargo --version)"
    echo "os=$(uname -a)"
    echo "tui_test=$TUI_TEST"
    echo "tui_test_version=$("$TUI_TEST" --version 2>&1 | head -1)"
    echo "tui_test_home=$TUI_HOME"
    echo "runtime_root=$RT"
    echo "surfaces=$SURFACES"
  } > "$PKG/provenance.txt"
  git -C "$REPO" status --short > "$PKG/git-status-at-run.txt"
  git -C "$REPO" diff --stat > "$PKG/git-diff-stat-at-run.txt"
}

create_root() {
  local dir="$1"
  mkdir -p "$dir"
  printf 'synthetic S007 receipt fixture owned by this run; safe to delete\n' > "$dir/.s007-live-owned"
}

prepare_surface() {
  local s="$1"
  case "$s" in
    prompt)  OUT="$PKG/prompt";  PS="$RT/ps";  PA="$RT/pa";  PD="$RT/pd";  ANCHOR="$RT/w/anchor-prompt";  TARGET="$RT/w/target-prompt";  TUI_PREFIX="p" ;;
    observe) OUT="$PKG/observe"; PS="$RT/os";  PA="$RT/oa";  PD="$RT/od";  ANCHOR="$RT/w/anchor-observe"; TARGET="$RT/w/target-observe"; TUI_PREFIX="o" ;;
    task)    OUT="$PKG/task";    PS="$RT/ts";  PA="$RT/ta";  PD="$RT/td";  ANCHOR="$RT/w/anchor-task";    TARGET="$RT/w/target-task";    TUI_PREFIX="t" ;;
    *) die "unknown surface $s" ;;
  esac
  mkdir -p "$OUT"
  create_root "$PS"; create_root "$PA"; create_root "$PD"; create_root "$ANCHOR"; create_root "$TARGET"
  [ ! -e "$PS/Library" ] || die "seed home not fresh: $PS"
  [ ! -e "$PA/Library" ] || die "action home not fresh: $PA"
  [ ! -e "$PD/core.sock" ] || die "daemon home already has socket: $PD"
  [ ! -e "$ANCHOR/.codegg" ] || die "anchor workspace not fresh: $ANCHOR"
  [ ! -e "$TARGET/.codegg" ] || die "target workspace not fresh: $TARGET"
  {
    echo "surface=$s"
    echo "seed_home=$PS"
    echo "action_home=$PA"
    echo "daemon_home=$PD"
    echo "anchor_workspace=$ANCHOR"
    echo "target_workspace=$TARGET"
    echo "seed_home_before=empty (only marker)"
    echo "action_home_before=empty (only marker)"
    echo "daemon_home_before=empty (only marker)"
    echo "anchor_workspace_before=never-seen (only marker; no .codegg)"
    echo "target_workspace_before=never-seen (only marker; no .codegg)"
  } > "$OUT/runtime-layout.txt"
  CUR_DAEMON_HOME="$PD"
  CUR_DAEMON_HOME_ROOT="$PD"
  CUR_CHILD_HOME="$PS"
}

launch_tui() {
  local cwd="$1" home="$2" daemon_home="$3"
  tui run "$CODEGG" --cols 150 --rows 45 --cwd "$cwd" --no-wait-ready --timeout-text 30000 \
    --env "HOME=$home" \
    --env "CODEGG_DAEMON_HOME=$daemon_home" \
    --env "CODEGG_TUI_CONFIG=$CFG" \
    --env "PATH=$APP_PATH" \
    --env "SHELL=/bin/bash" \
    --env "LANG=en_US.UTF-8" >> "$LOG" 2>&1 || die "tui-test run failed for session $S"
}

run_fresh() {
  log "=== surface: fresh launch in never-seen directory ==="
  local OUT="$PKG/fresh" FH="$RT/fh" FD="$RT/fd" FW="$RT/w/fresh-project"
  mkdir -p "$OUT"
  create_root "$FH"; create_root "$FD"; create_root "$FW"
  [ ! -e "$FH/Library" ] || die "fresh home not fresh"
  [ ! -e "$FD/core.sock" ] || die "fresh daemon home not fresh"
  [ ! -e "$FW/.codegg" ] || die "fresh workspace not fresh"
  {
    echo "fresh_home=$FH"
    echo "fresh_daemon_home=$FD"
    echo "fresh_workspace=$FW"
    echo "before: home only marker; daemon only marker; workspace only marker; no .codegg; no prior catalog/trust"
  } > "$OUT/runtime-layout.txt"
  CUR_CHILD_HOME="$FH"
  CUR_DAEMON_HOME_ROOT="$FD"
  CUR_DAEMON_HOME="$FD"
  S="f1"
  launch_tui "$FW" "$FH" "$FD"
  tui expect text "Allow agents to run in this project directory?" --timeout 30000 >> "$LOG" 2>&1 || die "fresh trust box not shown"
  wait_idle
  shot "$OUT/fresh-trust-box.png"
  capture_text "$OUT/fresh-trust-box.txt"
  tui key press Enter >> "$LOG" 2>&1
  tui expect text "Ask anything" --timeout 30000 >> "$LOG" 2>&1 || die "fresh first frame did not reach Ask anything"
  wait_idle
  shot "$OUT/fresh-first-frame.png"
  capture_text "$OUT/fresh-first-frame.txt"
  tui key press Ctrl+O >> "$LOG" 2>&1
  tui expect text "PROJECTS" --timeout 15000 >> "$LOG" 2>&1 || die "fresh Workspace panel did not open"
  tui expect text "fresh-project" --timeout 15000 >> "$LOG" 2>&1 || die "fresh project not listed in Workspace"
  wait_idle
  shot "$OUT/fresh-workspace.png"
  capture_text "$OUT/fresh-workspace.txt"
  local db
  db="$(daemon_db "$FH")"
  q_db "$db" "select canonical_root, state from project_agent_trust order by canonical_root;" > "$OUT/trust-rows.txt"
  q_db "$db" "select w.id, w.canonical_root, b.project_id, b.source from workspace w join workspace_project_binding b on b.workspace_id = w.id order by w.time_created;" > "$OUT/workspace-bindings.txt"
  { echo "receipt_related_codegg_processes (command contains runtime_root $RT; unrelated pre-existing codegg processes excluded):"; ps eww -ax -o pid=,command= | grep -F "$CODEGG" | grep -F "$RT" | grep -v grep || true; } > "$OUT/processes-during-fresh.txt"
  tui close >> "$LOG" 2>&1 || true
  tui daemon stop >> "$LOG" 2>&1 || true
  S=""
  env -i HOME="$FH" CODEGG_DAEMON_HOME="$FD" PATH="$APP_PATH" "$CODEGG" daemon stop >> "$LOG" 2>&1 || true
  CUR_DAEMON_HOME=""
  CUR_DAEMON_HOME_ROOT=""
  log "fresh surface complete"
}

run_seed_and_action_setup() {
  local s="$1"
  prepare_surface "$s"
  S="${TUI_PREFIX}1"
  CUR_CHILD_HOME="$PS"
  launch_tui "$TARGET" "$PS" "$PD"
  tui expect text "Allow agents to run in this project directory?" --timeout 30000 >> "$LOG" 2>&1 || die "$s seed trust box not shown"
  wait_idle
  shot "$OUT/seed-trust-box.png"
  capture_text "$OUT/seed-trust-box.txt"
  tui key press Enter >> "$LOG" 2>&1
  tui expect text "Ask anything" --timeout 30000 >> "$LOG" 2>&1 || die "$s seed Ask anything not reached"
  wait_idle
  shot "$OUT/seed-first-frame.png"
  capture_text "$OUT/seed-first-frame.txt"
  tui submit "S007_SEED_EVENT_PROMPT" >> "$LOG" 2>&1 || die "$s seed submit failed"
  tui expect text "S007_SEED_REPLY" --timeout 30000 >> "$LOG" 2>&1 || die "$s seed reply not received"
  wait_idle
  shot "$OUT/seed-turn.png"
  capture_text "$OUT/seed-turn.txt"
  local db
  db="$(daemon_db "$PS")"
  q_db "$db" "select id, project_id, workspace_id, directory, title from session order by time_created desc limit 5;" > "$OUT/seed-session.txt"
  SEED_SESSION_ID="$(q_db "$db" "select id from session order by time_created desc limit 1;")"
  [ -n "$SEED_SESSION_ID" ] || die "$s seed session id missing"
  q_db "$db" "select w.id, w.canonical_root, b.project_id, b.source from workspace w join workspace_project_binding b on b.workspace_id = w.id order by w.time_created;" > "$OUT/seed-workspaces.txt"
  TARGET_PROJECT_ID="$(q_db "$db" "select b.project_id from workspace w join workspace_project_binding b on b.workspace_id = w.id where w.canonical_root = '$TARGET';")"
  [ -n "$TARGET_PROJECT_ID" ] || die "$s target project id missing"
  {
    echo "surface=$s"
    echo "seed_session_id=$SEED_SESSION_ID"
    echo "target_project_id=$TARGET_PROJECT_ID"
    echo "target_workspace=$TARGET"
    echo "seed_home=$PS"
    echo "daemon_home=$PD"
  } > "$OUT/seed-identity.txt"
  log "$s seed identity: session=$SEED_SESSION_ID target_project=$TARGET_PROJECT_ID"
  tui close >> "$LOG" 2>&1 || true
  tui daemon stop >> "$LOG" 2>&1 || true
  S=""
  sleep 1
  [ -S "$PD/core.sock" ] || die "$s daemon socket did not persist after seed TUI close"
  env -i HOME="$PS" CODEGG_DAEMON_HOME="$PD" PATH="$APP_PATH" \
    "$CODEGG" daemon status > "$OUT/daemon-after-seed-close.txt" 2>&1 || true
  S="${TUI_PREFIX}2"
  CUR_CHILD_HOME="$PA"
  [ ! -e "$PA/Library/Application Support/codegg/tui/tab_manifest.json" ] || die "$s action home unexpectedly has manifest before launch"
  launch_tui "$ANCHOR" "$PA" "$PD"
  tui expect text "Allow agents to run in this project directory?" --timeout 30000 >> "$LOG" 2>&1 || die "$s action anchor trust box not shown"
  wait_idle
  shot "$OUT/anchor-trust-box.png"
  capture_text "$OUT/anchor-trust-box.txt"
  tui key press Enter >> "$LOG" 2>&1
  tui expect text "Ask anything" --timeout 30000 >> "$LOG" 2>&1 || die "$s action Ask anything not reached"
  wait_idle
  shot "$OUT/anchor-launch.png"
  capture_text "$OUT/anchor-launch.txt"
  q_db "$db" "select w.id, w.canonical_root, b.project_id, b.source from workspace w join workspace_project_binding b on b.workspace_id = w.id order by w.time_created;" > "$OUT/workspaces-at-action.txt"
  ANCHOR_PROJECT_ID="$(q_db "$db" "select b.project_id from workspace w join workspace_project_binding b on b.workspace_id = w.id where w.canonical_root = '$ANCHOR';")"
  TARGET_WORKSPACE_ID="$(q_db "$db" "select id from workspace where canonical_root = '$TARGET';")"
  [ -n "$ANCHOR_PROJECT_ID" ] || die "$s anchor project id missing"
  [ -n "$TARGET_WORKSPACE_ID" ] || die "$s target workspace id missing"
  {
    echo "surface=$s"
    echo "seed_session_id=$SEED_SESSION_ID"
    echo "anchor_project_id=$ANCHOR_PROJECT_ID"
    echo "target_project_id=$TARGET_PROJECT_ID"
    echo "target_workspace_id=$TARGET_WORKSPACE_ID"
    echo "anchor_workspace=$ANCHOR"
    echo "target_workspace=$TARGET"
    echo "action_home=$PA"
    echo "daemon_home=$PD"
    echo "seed_home_holds_daemon_catalog=$PS"
  } > "$OUT/identity.txt"
  # The first action-home launch has an anchor tab in memory but the TUI only
  # schedules manifest writes after a tab mutation. Exit it through the normal
  # two-press Ctrl+C shutdown so prepare_shutdown() flushes the anchor-only
  # snapshot; the relaunch below restores that manifest in a live process.
  local bootstrap_pid
  bootstrap_pid="$(live_tui_pid "$PD" "$PA")"
  [ -n "$bootstrap_pid" ] || die "$s bootstrap live TUI pid not found"
  kill -0 "$bootstrap_pid" 2>/dev/null || die "$s bootstrap TUI pid not alive"
  {
    echo "surface=$s"
    echo "bootstrap_tui_pid=$bootstrap_pid"
    echo "bootstrap_started_from=anchor workspace $ANCHOR with fresh action HOME $PA and daemon $PD"
    echo "bootstrap_state=anchor trust accepted; Ask anything displayed; one anchor tab in memory; no tab_manifest.json written yet"
    echo "setup_transition=two Ctrl+C presses exit the bootstrap TUI through prepare_shutdown(), which flushes the anchor-only manifest; a second action TUI process then restores that manifest from the same action HOME and daemon before the before/action/after captures"
  } > "$OUT/action-setup-note.txt"
  tui key press Ctrl+C >> "$LOG" 2>&1 || die "$s bootstrap Ctrl+C arm failed"
  sleep 0.3
  tui key press Ctrl+C >> "$LOG" 2>&1 || die "$s bootstrap Ctrl+C confirm failed"
  tui wait exit --timeout 15000 >> "$LOG" 2>&1 || die "$s bootstrap TUI did not exit after two Ctrl+C presses"
  tui close >> "$LOG" 2>&1 || true
  S=""
  local bootstrap_src="$PA/Library/Application Support/codegg/tui/tab_manifest.json"
  local bootstrap_manifest="$OUT/manifest-bootstrap.json"
  [ -f "$bootstrap_src" ] || die "$s bootstrap manifest was not flushed on graceful exit"
  cp "$bootstrap_src" "$bootstrap_manifest"
  {
    echo "label=manifest-bootstrap"
    echo "collected_at_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "source_manifest=$bootstrap_src"
    echo "source_stat_at_capture=$(stat -f 'size=%z mtime=%Sm' -t '%Y-%m-%dT%H:%M:%SZ' "$bootstrap_src")"
    echo "copy_sha256=$(shasum -a 256 "$bootstrap_manifest" | awk '{print $1}')"
    echo "bootstrap_tui_pid=$bootstrap_pid"
    echo "bootstrap_tui_exit=two Ctrl+C presses; tui wait exit succeeded"
    echo "collection_method=the bootstrap action TUI displayed Ask anything in the anchor workspace (frame anchor-trust-box and anchor-launch) with its live PID recorded; two Ctrl+C presses exited through the product shutdown path, which flushed the in-memory anchor-only tab snapshot. This manifest was copied after that exit and is the bootstrap input restored by the action launch; the action launch then rewrites the live manifest in its own running process before the before capture."
  } > "$OUT/manifest-bootstrap-collection.txt"
  printf 'manifest %s at %s sha256=%s bootstrap_pid=%s (graceful-exit bootstrap)\n' "$bootstrap_manifest" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(shasum -a 256 "$bootstrap_manifest" | awk '{print $1}')" "$bootstrap_pid" >> "$CAP_LOG"
  manifest_check "$bootstrap_manifest" target_absent "$TARGET_PROJECT_ID" "$ANCHOR_PROJECT_ID" "$OUT/manifest-bootstrap-check.txt"
  CUR_MANIFEST_FLOOR="$OUT/action-launch-started.marker"
  date -u +%Y-%m-%dT%H:%M:%SZ > "$CUR_MANIFEST_FLOOR"
  S="${TUI_PREFIX}3"
  launch_tui "$ANCHOR" "$PA" "$PD"
  tui expect text "Ask anything" --timeout 30000 >> "$LOG" 2>&1 || die "$s action relaunch Ask anything not reached"
  wait_idle
  shot "$OUT/anchor-launch-restored.png"
  capture_text "$OUT/anchor-launch-restored.txt"
  if grep -F "Allow agents to run in this project directory?" "$OUT/anchor-launch-restored.txt" >/dev/null; then
    die "$s trust box reappeared on action relaunch after bootstrap allow"
  fi
  q_db "$db" "select canonical_root, state from project_agent_trust order by canonical_root;" > "$OUT/trust-at-action.txt"
  tui key press Ctrl+O >> "$LOG" 2>&1
  tui expect text "PROJECTS" --timeout 15000 >> "$LOG" 2>&1 || die "$s Workspace panel did not open"
  tui expect text "$(basename "$TARGET")" --timeout 15000 >> "$LOG" 2>&1 || die "$s target project row not listed"
  wait_idle
  shot "$OUT/workspace-anchor-selected.png"
  tui key press j >> "$LOG" 2>&1
  wait_idle
  shot "$OUT/before.png"
  capture_text "$OUT/before.txt"
  grep -F "$(basename "$TARGET")" "$OUT/before.txt" >/dev/null || die "$s target row missing from before text"
  capture_live_manifest "$OUT" before "$PD" "$PA" "$CUR_MANIFEST_FLOOR"
  manifest_check "$OUT/before-tab-manifest.json" target_absent "$TARGET_PROJECT_ID" "$ANCHOR_PROJECT_ID" "$OUT/before-manifest-check.txt"
}

finish_surface() {
  local s="$1"
  local db
  db="$(daemon_db "$PS")"
  q_db "$db" "select id, project_id, workspace_id, directory, title from session order by time_created desc limit 10;" > "$OUT/sessions-after.txt"
  q_db "$db" "select count(*) from schedule;" > "$OUT/schedule-count.txt"
  tui close >> "$LOG" 2>&1 || true
  tui daemon stop >> "$LOG" 2>&1 || true
  S=""
  env -i HOME="$PS" CODEGG_DAEMON_HOME="$PD" PATH="$APP_PATH" \
    "$CODEGG" daemon stop >> "$LOG" 2>&1 || true
  CUR_DAEMON_HOME=""
  CUR_DAEMON_HOME_ROOT=""
  log "$s surface complete"
}

run_prompt() {
  log "=== surface: prompt ==="
  run_seed_and_action_setup prompt
  tui key press Shift+H >> "$LOG" 2>&1
  wait_idle
  capture_text "$OUT/focused.txt"
  tui type "S007_PROMPT_NO_TAB_ACTION" >> "$LOG" 2>&1 || die "prompt type failed"
  tui key press Enter >> "$LOG" 2>&1 || die "prompt enter failed"
  tui expect text "S007_SEED_REPLY" --timeout 30000 >> "$LOG" 2>&1 || die "prompt reply not received"
  wait_idle
  shot "$OUT/after.png"
  capture_text "$OUT/after.txt"
  capture_live_manifest "$OUT" after "$PD" "$PA" "$CUR_MANIFEST_FLOOR"
  manifest_check "$OUT/after-tab-manifest.json" target_present_session "$TARGET_PROJECT_ID" "$ANCHOR_PROJECT_ID" "$OUT/after-manifest-check.txt"
  finish_surface prompt
}

run_observe() {
  log "=== surface: observe ==="
  run_seed_and_action_setup observe
  tui key press Shift+H >> "$LOG" 2>&1
  wait_idle
  tui type "/observe $SEED_SESSION_ID" >> "$LOG" 2>&1 || die "observe type failed"
  tui key press Enter >> "$LOG" 2>&1 || die "observe enter failed"
  tui expect text "OBSERVED SESSION · READ-ONLY" --timeout 30000 >> "$LOG" 2>&1 || die "observe banner not shown"
  wait_idle
  shot "$OUT/after.png"
  capture_text "$OUT/after.txt"
  capture_live_manifest "$OUT" after "$PD" "$PA" "$CUR_MANIFEST_FLOOR"
  manifest_check "$OUT/after-tab-manifest.json" target_present "$TARGET_PROJECT_ID" "$ANCHOR_PROJECT_ID" "$OUT/after-manifest-check.txt"
  finish_surface observe
}

run_task() {
  log "=== surface: task sheet ==="
  run_seed_and_action_setup task
  tui key press Shift+H >> "$LOG" 2>&1
  wait_idle
  tui key press Tab >> "$LOG" 2>&1 || die "task mode toggle failed"
  wait_idle
  shot "$OUT/task-mode.png"
  capture_text "$OUT/task-mode.txt"
  capture_live_manifest "$OUT" task-mode "$PD" "$PA" "$CUR_MANIFEST_FLOOR"
  manifest_check "$OUT/task-mode-tab-manifest.json" target_present "$TARGET_PROJECT_ID" "$ANCHOR_PROJECT_ID" "$OUT/task-mode-manifest-check.txt"
  tui type "S007 task-sheet evidence draft; do not schedule" >> "$LOG" 2>&1 || die "task draft type failed"
  tui key press Enter >> "$LOG" 2>&1 || die "task draft enter failed"
  tui expect text "Schedule Task" --timeout 30000 >> "$LOG" 2>&1 || die "Schedule Task sheet not shown"
  wait_idle
  shot "$OUT/after.png"
  capture_text "$OUT/after.txt"
  capture_live_manifest "$OUT" after "$PD" "$PA" "$CUR_MANIFEST_FLOOR"
  manifest_check "$OUT/after-tab-manifest.json" target_present "$TARGET_PROJECT_ID" "$ANCHOR_PROJECT_ID" "$OUT/after-manifest-check.txt"
  grep -F "S007 task-sheet evidence draft; do not schedule" "$OUT/after.txt" >/dev/null || die "task draft missing from sheet text"
  tui key press Esc >> "$LOG" 2>&1
  wait_idle
  shot "$OUT/after-cancel.png"
  capture_text "$OUT/after-cancel.txt"
  if grep -F "Schedule Task" "$OUT/after-cancel.txt" >/dev/null; then
    die "Schedule Task sheet still visible after Esc"
  fi
  finish_surface task
}

if [ ! -x "$CODEGG" ]; then die "missing binary $CODEGG"; fi
if [ -e "$RT" ] && [ -n "$(ls -A "$RT" 2>/dev/null)" ]; then die "runtime root is not empty: $RT (remove only owned synthetic fixtures before a fresh run)"; fi
if [ -e "$PKG/fresh" ] || [ -e "$PKG/prompt" ] || [ -e "$PKG/observe" ] || [ -e "$PKG/task" ]; then
  die "receipt surface directories already exist; refusing to mix runs"
fi
mkdir -p "$RT"
RUN_STARTED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
write_provenance "$RUN_STARTED"
start_provider
for surface in $SURFACES; do
  case "$surface" in
    fresh) run_fresh ;;
    prompt) run_prompt ;;
    observe) run_observe ;;
    task) run_task ;;
    *) die "unknown surface $surface" ;;
  esac
done
log "all requested surfaces complete: $SURFACES"
