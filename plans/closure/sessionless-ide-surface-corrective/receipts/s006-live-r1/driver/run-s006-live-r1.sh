#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$SCRIPT_DIR/../../../../../.." && pwd)"
PKG="$(cd "$SCRIPT_DIR/.." && pwd)"
RT="$REPO/target/s6r"
TUI_TEST="/Users/davidbowman/.local/bin/tui-test"
CODEGG="$REPO/target/debug/codegg"
HELPER="$REPO/target/debug/codegg-sandbox-helper"
TUI_HOME="$REPO/target/t6"
HOST_RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
SAFE_PATH="/Users/davidbowman/.local/bin:/usr/local/bin:/usr/bin:/bin"
APP_PATH="$REPO/target/debug:/Users/davidbowman/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
SURFACES="$*"
if [ -z "$SURFACES" ]; then SURFACES="reload share shell goal rerun"; fi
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
OUT=""
FH=""
FD=""
FW=""
DB=""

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

expect_text() {
  local needle="$1" timeout="$2" label="$3"
  if ! tui expect text "$needle" --timeout "$timeout" >> "$LOG" 2>&1; then
    if [ -n "$S" ] && [ -n "$OUT" ]; then tui text > "$OUT/failed-expect-$label.txt" 2>/dev/null || true; fi
    die "expected '$needle' not shown for $label"
  fi
}

# Collapse box-drawing chrome and wrapped lines so a narrow panel's paragraph can
# be asserted as prose without pretending its wrap width is part of the contract.
normalize_words() {
  local src="$1" out="$2"
  [ ! -e "$out" ] || die "refusing to overwrite normalized text $out"
  python3 -c 'import sys
text = open(sys.argv[1], encoding="utf-8").read()
for ch in "│┌┐└┘─┤├┬┴┼":
    text = text.replace(ch, " ")
open(sys.argv[2], "w", encoding="utf-8").write(" ".join(text.split()) + "\n")' "$src" "$out"
  printf 'normalized %s at %s sha256=%s\n' "$out" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(shasum -a 256 "$out" | awk '{print $1}')" >> "$CAP_LOG"
}

assert_has() {
  local file="$1" needle="$2"
  grep -F -- "$needle" "$file" >/dev/null || die "expected '$needle' in $file"
}

assert_absent() {
  local file="$1" needle="$2"
  if grep -F -i -- "$needle" "$file" >/dev/null; then die "unexpected '$needle' in $file"; fi
}

daemon_db() { printf '%s/Library/Application Support/codegg/codegg.db' "$1"; }

q_db() {
  local db="$1" sql="$2"
  sqlite3 -cmd ".timeout 2000" "file:$db?mode=ro" "$sql"
}

wait_db() {
  local db="$1" sql="$2" expected="$3" tries="$4" val="" i=0
  while [ "$i" -lt "$tries" ]; do
    val="$(sqlite3 -cmd ".timeout 2000" "file:$db?mode=ro" "$sql" 2>/dev/null | tr -d '[:space:]')" || true
    if [ "$val" = "$expected" ]; then return 0; fi
    sleep 0.1
    i=$((i + 1))
  done
  die "database wait failed: expected '$expected' got '$val' from [$sql]"
}

dump_sessions() {
  local db="$1" out="$2"
  [ ! -e "$out" ] || die "refusing to overwrite $out"
  sqlite3 -header -column -cmd ".timeout 2000" "file:$db?mode=ro" "select id, origin, project_id, workspace_id, title, share_url from session order by time_created;" > "$out" || die "session dump failed: $out"
  printf 'sessions %s at %s sha256=%s\n' "$out" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(shasum -a 256 "$out" | awk '{print $1}')" >> "$CAP_LOG"
}

dump_workspaces() {
  local db="$1" out="$2"
  [ ! -e "$out" ] || die "refusing to overwrite $out"
  sqlite3 -header -column -cmd ".timeout 2000" "file:$db?mode=ro" "select w.id, w.canonical_root, b.project_id, b.source from workspace w join workspace_project_binding b on b.workspace_id = w.id order by w.time_created;" > "$out" || die "workspace dump failed: $out"
}

create_root() {
  local dir="$1"
  mkdir -p "$dir"
  printf 'synthetic S006 receipt fixture owned by this run; safe to delete\n' > "$dir/.s006-live-owned"
}

start_provider() {
  [ -x "$CODEGG" ] || die "missing candidate binary $CODEGG"
  [ -x "$HELPER" ] || die "missing sibling sandbox helper $HELPER (build -p codegg-sandbox-helper; sandboxed launches fail instantly without it)"
  [ -x "$TUI_TEST" ] || die "missing tui-test $TUI_TEST"
  [ -d "$HOST_RUSTUP_HOME" ] || die "missing host rustup home $HOST_RUSTUP_HOME"
  RUSTUP_HOME="$HOST_RUSTUP_HOME" rustup which cargo >/dev/null 2>&1 || die "host rustup cannot resolve cargo under $HOST_RUSTUP_HOME"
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
  "model": "openai/s006-synthetic",
  "provider": {
    "openai": {
      "base_url": "http://127.0.0.1:$port/v1",
      "api_key": "s006-local-dummy-token",
      "models": {
        "s006-synthetic": {
          "name": "S006 synthetic loopback"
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
    echo "provider_model=openai/s006-synthetic"
    echo "provider_credentials=dummy token s006-local-dummy-token; no real credentials"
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
    echo "sandbox_helper_path=$HELPER"
    echo "sandbox_helper_sha256=$(shasum -a 256 "$HELPER" | awk '{print $1}')"
    echo "sandbox_helper_size=$(stat -f '%z' "$HELPER")"
    echo "sandbox_helper_mtime=$(stat -f '%Sm' -t '%Y-%m-%dT%H:%M:%SZ' "$HELPER")"
    echo "sandbox_helper_build_command=cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper"
    echo "sandbox_helper_build_completed_utc=$(stat -f '%Sm' -t '%Y-%m-%dT%H:%M:%SZ' "$HELPER")"
    echo "rustc=$(rustc --version)"
    echo "cargo=$(cargo --version)"
    echo "host_rustup_home=$HOST_RUSTUP_HOME"
    echo "host_cargo_absolute=$(RUSTUP_HOME="$HOST_RUSTUP_HOME" rustup which cargo 2>/dev/null || echo unavailable)"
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

prepare_fresh() {
  local name="$1" session="$2"
  OUT="$PKG/$name"
  FH="$RT/$name/home"
  FD="$RT/$name/daemon"
  FW="$RT/$name/w/$name-project"
  mkdir -p "$OUT" "$FW"
  [ ! -e "$FH" ] || die "fresh home exists: $FH"
  [ ! -e "$FD" ] || die "fresh daemon home exists: $FD"
  [ ! -e "$FW/.codegg" ] || die "workspace already has .codegg: $FW"
  create_root "$FH"
  create_root "$FD"
  create_root "$FW"
  {
    echo "surface=$name"
    echo "home=$FH"
    echo "daemon_home=$FD"
    echo "workspace=$FW"
    echo "before=home empty (marker only); daemon_home empty (marker only); workspace never-seen (marker only; no .codegg)"
  } > "$OUT/runtime-layout.txt"
  CUR_CHILD_HOME="$FH"
  CUR_DAEMON_HOME="$FD"
  CUR_DAEMON_HOME_ROOT="$FD"
  S="$session"
  DB="$(daemon_db "$FH")"
}

launch_tui() {
  local cwd="$1" home="$2" daemon_home="$3"
  tui run "$CODEGG" --cols 150 --rows 45 --cwd "$cwd" --no-wait-ready --timeout-text 30000 \
    --env "HOME=$home" \
    --env "CODEGG_DAEMON_HOME=$daemon_home" \
    --env "CODEGG_TUI_CONFIG=$CFG" \
    --env "PATH=$APP_PATH" \
    --env "RUSTUP_HOME=$HOST_RUSTUP_HOME" \
    --env "SHELL=/bin/bash" \
    --env "LANG=en_US.UTF-8" >> "$LOG" 2>&1 || die "tui-test run failed for session $S"
}

trust_and_prompt() {
  local label="$1"
  launch_tui "$FW" "$FH" "$FD"
  tui expect text "Allow agents to run in this project directory?" --timeout 30000 >> "$LOG" 2>&1 || die "trust box not shown for $label"
  wait_idle
  shot "$OUT/$label-trust-box.svg"
  capture_text "$OUT/$label-trust-box.txt"
  tui key press Enter >> "$LOG" 2>&1
  tui expect text "Ask anything" --timeout 30000 >> "$LOG" 2>&1 || die "Ask anything not reached for $label"
  wait_idle
  shot "$OUT/$label-first-frame.svg"
  capture_text "$OUT/$label-first-frame.txt"
  local real
  real="$(cd "$FW" && pwd -P)"
  wait_db "$DB" "select case when count(*) >= 1 then 'yes' else 'no' end from workspace w join workspace_project_binding b on b.workspace_id = w.id where w.canonical_root = '$real';" yes 150
}

session_count() { q_db "$DB" "select count(*) from session;"; }

record_session_count() {
  local out="$1"
  [ ! -e "$out" ] || die "refusing to overwrite $out"
  printf 'session_count=%s at=%s\n' "$(session_count)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$out"
}

finish_surface() {
  local name="$1"
  dump_workspaces "$DB" "$OUT/workspace-bindings.txt"
  { echo "receipt_related_codegg_processes (command contains runtime_root $RT; unrelated pre-existing codegg processes excluded):"; ps eww -ax -o pid=,command= | grep -F "$CODEGG" | grep -F "$RT" | grep -v grep || true; } > "$OUT/processes.txt"
  tui close >> "$LOG" 2>&1 || true
  tui daemon stop >> "$LOG" 2>&1 || true
  S=""
  env -i HOME="$FH" CODEGG_DAEMON_HOME="$FD" PATH="$APP_PATH" "$CODEGG" daemon stop >> "$LOG" 2>&1 || true
  CUR_DAEMON_HOME=""
  CUR_DAEMON_HOME_ROOT=""
  log "$name surface complete"
}

run_reload() {
  log "=== surface: reload (WP-A) ==="
  prepare_fresh reload a1
  trust_and_prompt reload
  record_session_count "$OUT/sessions-before.txt"
  dump_sessions "$DB" "$OUT/sessions-before-dump.txt"
  [ "$(session_count)" = "0" ] || die "reload fresh launch unexpectedly has a session"
  tui type "/reload skills" >> "$LOG" 2>&1 || die "reload type failed"
  tui key press Enter >> "$LOG" 2>&1 || die "reload enter failed"
  expect_text "Runtime assets" 30000 reload-toast
  wait_idle
  shot "$OUT/after.svg"
  capture_text "$OUT/after.txt"
  assert_has "$OUT/after.txt" "Runtime assets"
  assert_absent "$OUT/after.txt" "Cannot refresh assets"
  assert_absent "$OUT/after.txt" "without an attached session"
  [ "$(session_count)" = "0" ] || die "reload created a session unexpectedly"
  record_session_count "$OUT/sessions-after.txt"
  finish_surface reload
}

run_share() {
  log "=== surface: share (WP-D) ==="
  prepare_fresh share b1
  trust_and_prompt share
  record_session_count "$OUT/sessions-before.txt"
  [ "$(session_count)" = "0" ] || die "share fresh launch unexpectedly has a session"
  tui type "/share" >> "$LOG" 2>&1 || die "share type failed"
  tui key press Enter >> "$LOG" 2>&1 || die "share enter failed"
  tui expect text "Sessions" --timeout 15000 >> "$LOG" 2>&1 || die "session chooser did not open"
  tui expect text "sort:" --timeout 15000 >> "$LOG" 2>&1 || die "session chooser body not rendered"
  wait_idle
  shot "$OUT/chooser.svg"
  capture_text "$OUT/chooser.txt"
  assert_has "$OUT/chooser.txt" "Sessions"
  assert_has "$OUT/chooser.txt" "sort:"
  assert_has "$OUT/chooser.txt" "scope:"
  assert_absent "$OUT/chooser.txt" "Choose an existing session"
  assert_absent "$OUT/chooser.txt" "in /sessions"
  [ "$(session_count)" = "0" ] || die "share chooser unexpectedly created a session"
  record_session_count "$OUT/sessions-after.txt"
  finish_surface share
}

run_shell() {
  log "=== surface: shell promotion (WP-C) ==="
  prepare_fresh shell c1
  trust_and_prompt shell
  record_session_count "$OUT/sessions-before.txt"
  [ "$(session_count)" = "0" ] || die "shell fresh launch unexpectedly has a session"
  tui submit "!!echo S006_SHELL_PROMOTE_OK" >> "$LOG" 2>&1 || die "shell bang submit failed"
  sleep 1
  capture_text "$OUT/after-enter.txt"
  expect_text "S006_SHELL_PROMOTE_OK" 30000 shell-output
  wait_db "$DB" "select case when count(*) = 1 then 'yes' else 'no' end from session;" yes 200
  sleep 1
  wait_idle
  shot "$OUT/after.svg"
  capture_text "$OUT/after.txt"
  assert_has "$OUT/after.txt" "S006_SHELL_PROMOTE_OK"
  if ! grep -F "auto-promoted" "$OUT/after.txt" >/dev/null && ! grep -F "Redacted shell output staged" "$OUT/after.txt" >/dev/null; then die "no auto-promotion evidence in shell after.txt"; fi
  assert_absent "$OUT/after.txt" "Choose an existing conversation"
  assert_absent "$OUT/after.txt" "before promoting shell output"
  assert_absent "$OUT/after.txt" "Cannot submit shell question without a session connection"
  record_session_count "$OUT/sessions-after.txt"
  dump_sessions "$DB" "$OUT/sessions-after-dump.txt"
  finish_surface shell
}

run_goal() {
  log "=== surface: goal panel (WP-F) ==="
  prepare_fresh goal d1
  trust_and_prompt goal
  tui key press Esc >> "$LOG" 2>&1 || true
  sleep 0.3
  tui key press Shift+S >> "$LOG" 2>&1 || die "panel manager key failed"
  tui expect text "Panels" --timeout 15000 >> "$LOG" 2>&1 || die "panel manager did not open"
  wait_idle
  shot "$OUT/panel-manager.svg"
  capture_text "$OUT/panel-manager.txt"
  # "goal" also matches the Session row's hint ("goal · todos · files"), which is
  # listed first; "budget" matches only Goal's hint ("active goal · budget").
  tui key press i >> "$LOG" 2>&1 || die "panel filter key failed"
  tui type "budget" >> "$LOG" 2>&1 || die "panel filter type failed"
  sleep 0.3
  shot "$OUT/panel-manager-filtered.svg"
  capture_text "$OUT/panel-manager-filtered.txt"
  tui key press Enter >> "$LOG" 2>&1 || die "panel select failed"
  tui expect text "Nothing to show." --timeout 30000 >> "$LOG" 2>&1 || die "goal panel empty body not shown"
  wait_idle
  sleep 0.5
  shot "$OUT/empty.svg"
  capture_text "$OUT/empty.txt"
  normalize_words "$OUT/empty.txt" "$OUT/empty-normalized.txt"
  assert_has "$OUT/empty.txt" "Goal"
  assert_has "$OUT/empty.txt" "Nothing to show."
  assert_has "$OUT/empty-normalized.txt" "the current project has no goal"
  assert_absent "$OUT/empty.txt" "Loading Goal"
  assert_absent "$OUT/empty.txt" "It opens here when it arrives"
  assert_absent "$OUT/empty.txt" "No active goal"
  record_session_count "$OUT/sessions-after.txt"
  dump_sessions "$DB" "$OUT/sessions-after-dump.txt"
  finish_surface goal
}

write_cargo_fixture() {
  local dir="$1"
  mkdir -p "$dir/src"
  cat > "$dir/Cargo.toml" <<'TOML'
[package]
name = "s006-fixture"
version = "0.1.0"
edition = "2021"

[workspace]
TOML
  cat > "$dir/src/lib.rs" <<'RS'
#[cfg(test)]
mod tests {
    #[test]
    fn s006_smoke() {
        assert_eq!(2 + 2, 4);
    }
}
RS
}

runs_root() { printf '%s/.codegg/runs' "$1"; }

index_path() { printf '%s/index.jsonl' "$(runs_root "$1")"; }

run_status_in_index() {
  local idx="$1" run_id="$2"
  python3 -c 'import json,sys
statuses=[]
for line in open(sys.argv[1], encoding="utf-8"):
    if not line.strip(): continue
    r=json.loads(line)
    if r.get("run_id")==sys.argv[2]: statuses.append(str(r.get("status")))
print(statuses[-1] if statuses else "")' "$idx" "$run_id" 2>/dev/null || true
}

wait_run_status() {
  local idx="$1" run_id="$2" tries="$3" status="" i=0
  while [ "$i" -lt "$tries" ]; do
    status="$(run_status_in_index "$idx" "$run_id")"
    if [ "$status" = "complete" ] || [ "$status" = "failed" ] || [ "$status" = "timed_out" ]; then return 0; fi
    sleep 0.2
    i=$((i + 1))
  done
  die "run $run_id did not finish in index $idx (last status '$status')"
}

test_run_ids() {
  local idx="$1"
  python3 -c 'import json,sys
for line in open(sys.argv[1], encoding="utf-8"):
    if not line.strip(): continue
    r=json.loads(line)
    if str(r.get("kind"))=="test": print(str(r.get("run_id"))+" "+str(r.get("status")))' "$idx" 2>/dev/null || true
}

manifest_copy() {
  local runs="$1" run_id="$2" out="$3"
  local src
  src="$(ls "$runs"/*/"$run_id"/manifest.json 2>/dev/null | head -1)"
  [ -n "$src" ] || die "manifest for $run_id not found under $runs"
  [ ! -e "$out" ] || die "refusing to overwrite $out"
  cp "$src" "$out"
  printf 'manifest %s from %s at %s sha256=%s\n' "$out" "$src" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$(shasum -a 256 "$out" | awk '{print $1}')" >> "$CAP_LOG"
}

run_rerun() {
  log "=== surface: test history and rerun (WP-B) ==="
  prepare_fresh rerun e1
  write_cargo_fixture "$FW"
  trust_and_prompt rerun
  local seed_fw="$FW" seed_home="$FH" seed_daemon="$FD" seed_db="$DB"
  local runs idx
  runs="$(runs_root "$seed_fw")"
  idx="$(index_path "$seed_fw")"
  record_session_count "$OUT/rerun-seed-sessions-before.txt"
  [ "$(session_count)" = "0" ] || die "rerun seed launch unexpectedly has a session"
  tui type "/test" >> "$LOG" 2>&1 || die "test type failed"
  tui key press Enter >> "$LOG" 2>&1 || die "test enter failed"
  local parent_run_id="" parent_status="" i=0 ids=""
  while [ "$i" -lt 900 ]; do
    if [ -f "$idx" ]; then
      ids="$(test_run_ids "$idx")"
      if [ -n "$ids" ]; then
        parent_run_id="$(printf '%s\n' "$ids" | tail -1 | awk '{print $1}')"
        parent_status="$(printf '%s\n' "$ids" | tail -1 | awk '{print $2}')"
        if [ "$parent_status" = "complete" ] || [ "$parent_status" = "failed" ] || [ "$parent_status" = "timed_out" ]; then break; fi
      fi
    fi
    sleep 0.2
    i=$((i + 1))
  done
  [ -n "$parent_run_id" ] || die "seed /test produced no historical test run"
  [ "$parent_status" = "complete" ] || die "seed /test run status was '$parent_status'"
  log "seed test run: $parent_run_id status=$parent_status"
  printf 'parent_run_id=%s\nparent_status=%s\nindex=%s\n' "$parent_run_id" "$parent_status" "$idx" > "$OUT/parent-run.txt"
  wait_idle
  sleep 1
  shot "$OUT/seed-test-complete.svg"
  capture_text "$OUT/seed-test-complete.txt"
  cp "$idx" "$OUT/seed-run-index.jsonl"
  manifest_copy "$runs" "$parent_run_id" "$OUT/parent-manifest.json"
  record_session_count "$OUT/rerun-seed-sessions-after.txt"
  dump_sessions "$seed_db" "$OUT/rerun-seed-sessions-dump.txt"
  tui key press Esc >> "$LOG" 2>&1 || true
  sleep 0.3
  tui close >> "$LOG" 2>&1 || true
  tui daemon stop >> "$LOG" 2>&1 || true
  S=""
  sleep 1
  [ -S "$seed_daemon/core.sock" ] || die "seed daemon socket did not persist after seed TUI close"
  env -i HOME="$seed_home" CODEGG_DAEMON_HOME="$seed_daemon" PATH="$APP_PATH" "$CODEGG" daemon status > "$OUT/daemon-after-seed-close.txt" 2>&1 || true
  local action_home="$RT/rerun/action-home"
  mkdir -p "$action_home"
  create_root "$action_home"
  [ ! -e "$action_home/Library" ] || die "action home not fresh: $action_home"
  printf '%s\n%s\n%s\n' "action_home=$action_home" "seed_home=$seed_home" "seed_daemon=$seed_daemon" "seed_workspace=$seed_fw" > "$OUT/action-layout.txt"
  CUR_CHILD_HOME="$action_home"
  CUR_DAEMON_HOME="$seed_daemon"
  CUR_DAEMON_HOME_ROOT="$seed_daemon"
  S="e2"
  launch_tui "$seed_fw" "$action_home" "$seed_daemon"
  tui expect text "Ask anything" --timeout 30000 >> "$LOG" 2>&1 || die "action launch Ask anything not reached"
  wait_idle
  shot "$OUT/action-first-frame.svg"
  capture_text "$OUT/action-first-frame.txt"
  assert_absent "$OUT/action-first-frame.txt" "Allow agents to run in this project directory?"
  [ "$(q_db "$seed_db" 'select count(*) from session;')" = "0" ] || die "action launch has a daemon session before history"
  q_db "$seed_db" "select count(*) from session;" > "$OUT/sessions-before-rerun-count.txt"
  tui type "/test history" >> "$LOG" 2>&1 || die "test history type failed"
  tui key press Enter >> "$LOG" 2>&1 || die "test history enter failed"
  expect_text "Test Run History" 15000 history-dialog
  expect_text "$parent_run_id" 15000 history-parent-run
  wait_idle
  shot "$OUT/history.svg"
  capture_text "$OUT/history.txt"
  assert_has "$OUT/history.txt" "Test Run History"
  assert_has "$OUT/history.txt" "$parent_run_id"
  assert_has "$OUT/history.txt" "cargo test"
  assert_absent "$OUT/history.txt" "A bound session is required"
  assert_absent "$OUT/history.txt" "bound session"
  tui key press r >> "$LOG" 2>&1 || die "rerun key failed"
  tui expect text "Rerun accepted for" --timeout 30000 >> "$LOG" 2>&1 || die "rerun accepted toast not shown"
  wait_idle
  shot "$OUT/accepted.svg"
  capture_text "$OUT/accepted.txt"
  assert_has "$OUT/accepted.txt" "Rerun accepted for"
  assert_has "$OUT/accepted.txt" "$parent_run_id"
  assert_has "$OUT/accepted.txt" "queued"
  assert_absent "$OUT/accepted.txt" "Rerun refused"
  assert_absent "$OUT/accepted.txt" "bound session is required"
  local child_run_id="" j=0 child_status=""
  while [ "$j" -lt 900 ]; do
    ids="$(test_run_ids "$idx")"
    child_run_id="$(printf '%s\n' "$ids" | awk -v p="$parent_run_id" '$1 != p {print $1}' | tail -1)"
    if [ -n "$child_run_id" ]; then
      child_status="$(run_status_in_index "$idx" "$child_run_id")"
      if [ "$child_status" = "complete" ] || [ "$child_status" = "failed" ] || [ "$child_status" = "timed_out" ]; then break; fi
    fi
    sleep 0.2
    j=$((j + 1))
  done
  [ -n "$child_run_id" ] || die "rerun child run was not recorded"
  [ "$child_status" = "complete" ] || die "rerun child run status was '$child_status'"
  log "rerun child test run: $child_run_id status=$child_status"
  printf 'child_run_id=%s\nchild_status=%s\n' "$child_run_id" "$child_status" > "$OUT/child-run.txt"
  cp "$idx" "$OUT/final-run-index.jsonl"
  manifest_copy "$runs" "$child_run_id" "$OUT/child-manifest.json"
  dump_sessions "$seed_db" "$OUT/sessions-after-dump.txt"
  [ "$(q_db "$seed_db" 'select count(*) from session;')" = "1" ] || die "rerun expected exactly one retained action locator session"
  [ "$(q_db "$seed_db" 'select origin from session limit 1;')" = "action" ] || die "rerun locator session is not Action origin"
  wait_idle
  sleep 0.5
  shot "$OUT/after-child.svg"
  capture_text "$OUT/after-child.txt"
  assert_absent "$OUT/after-child.txt" "Rerun refused"
  dump_workspaces "$seed_db" "$OUT/workspace-bindings.txt"
  { echo "receipt_related_codegg_processes (command contains runtime_root $RT; unrelated pre-existing codegg processes excluded):"; ps eww -ax -o pid=,command= | grep -F "$CODEGG" | grep -F "$RT" | grep -v grep || true; } > "$OUT/processes.txt"
  tui close >> "$LOG" 2>&1 || true
  tui daemon stop >> "$LOG" 2>&1 || true
  S=""
  env -i HOME="$seed_home" CODEGG_DAEMON_HOME="$seed_daemon" PATH="$APP_PATH" "$CODEGG" daemon stop >> "$LOG" 2>&1 || true
  CUR_DAEMON_HOME=""
  CUR_DAEMON_HOME_ROOT=""
  log "rerun surface complete"
}

if [ ! -x "$CODEGG" ]; then die "missing binary $CODEGG"; fi
if [ -e "$RT" ] && [ -n "$(ls -A "$RT" 2>/dev/null)" ]; then die "runtime root is not empty: $RT (remove only owned synthetic fixtures before a fresh run)"; fi
for surface in reload share shell goal rerun; do
  if [ -e "$PKG/$surface" ]; then die "receipt surface directory already exists: $PKG/$surface"; fi
done
mkdir -p "$RT"
RUN_STARTED="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
write_provenance "$RUN_STARTED"
start_provider
for surface in $SURFACES; do
  case "$surface" in
    reload) run_reload ;;
    share) run_share ;;
    shell) run_shell ;;
    goal) run_goal ;;
    rerun) run_rerun ;;
    *) die "unknown surface $surface" ;;
  esac
done
log "all requested surfaces complete: $SURFACES"
