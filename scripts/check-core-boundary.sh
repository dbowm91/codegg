#!/usr/bin/env bash
set -euo pipefail

match_boundary() {
  local pattern="$1"
  shift

  local output status=0
  output=$(grep -rInE "$pattern" "$@") || status=$?
  if [[ "$status" -eq 0 ]]; then
    printf '%s\n' "$output"
    return 0
  fi

  if [[ "$status" -eq 1 ]]; then
    return 1
  fi

  echo "codegg-core boundary matcher failed (grep exit status $status)" >&2
  return "$status"
}

# The checks run against the current directory, so the self-test can point
# them at a synthetic member tree. `quick` and CI invoke the script from the
# repository root, which is the tree they must check.
run_checks() {
  local bad_imports=""
  local status

  # Each module name is followed by an identifier boundary. Without it the rule
  # misfires on a core-local module whose name merely starts with a forbidden
  # prefix: `crate::agent_run_transcript` is a `codegg-core` module, not the root
  # crate's `agent` module. `tool` already carried this treatment; the rest did
  # not, so the same false positive was latent for any `theme_*`/`search_*`/...
  # core module.
  if bad_imports=$(match_boundary "crate::(agent|tool|permission|mcp|plugin|tui|server|client|auth|crypto|search_backend|search|research|theme|tts|upgrade)([^A-Za-z0-9_]|$)" crates/codegg-core/src); then
    :
  else
    status=$?
    if [[ "$status" -ne 1 ]]; then
      return "$status"
    fi
  fi
  if [[ -n "$bad_imports" ]]; then
    echo "codegg-core has forbidden root-domain imports:"
    echo "$bad_imports"
    return 1
  fi

  local bad_deps=""
  if bad_deps=$(match_boundary "ratatui|crossterm|ratatui_textarea|axum|tower_http|tokio_tungstenite|wasmtime|wasmtime_wasi" crates/codegg-core/Cargo.toml); then
    :
  else
    status=$?
    if [[ "$status" -ne 1 ]]; then
      return "$status"
    fi
  fi
  if [[ -n "$bad_deps" ]]; then
    echo "codegg-core appears to reference forbidden UI/server/plugin dependencies:"
    echo "$bad_deps"
    return 1
  fi

  echo "codegg-core boundary check passed"
}

# Inject each defect into a throwaway member tree and assert the checks reject
# it. The clean and boundary cases matter as much as the rejections: a matcher
# that rejected everything would satisfy the defect cases while breaking the
# repository, and the identifier-boundary case is the specific false positive
# the pattern was widened to avoid.
self_test() {
  local failures=0
  local tmp
  tmp=$(mktemp -d "${TMPDIR:-/tmp}/codegg-core-boundary.XXXXXX")
  trap "rm -rf '$tmp'" EXIT
  local core="$tmp/crates/codegg-core"
  mkdir -p "$core/src"

  expect() {
    local want="$1" label="$2"
    local got=0
    ( cd "$tmp" && run_checks ) >/dev/null 2>&1 || got=1
    if [[ "$got" -eq "$want" ]]; then
      echo "  ok: $label"
    else
      echo "  FAIL: $label" >&2
      failures=$((failures + 1))
    fi
  }

  printf '[package]\nname = "codegg-core"\n' > "$core/Cargo.toml"
  printf 'pub fn clean() {}\n' > "$core/src/lib.rs"
  expect 0 "a clean member passes"

  printf 'use crate::tui::App;\npub fn f() {}\n' > "$core/src/lib.rs"
  expect 1 "a root-domain import is rejected"

  printf 'use crate::agent_run_transcript::Transcript;\nuse crate::theme_projection::Theme;\npub fn f() {}\n' > "$core/src/lib.rs"
  expect 0 "a core-local module that merely shares a prefix is accepted"

  printf 'pub fn clean() {}\n' > "$core/src/lib.rs"
  printf '[package]\nname = "codegg-core"\n[dependencies]\nratatui = "0.29"\n' > "$core/Cargo.toml"
  expect 1 "a UI dependency is rejected"

  printf '[package]\nname = "codegg-core"\n' > "$core/Cargo.toml"
  expect 0 "every mutation was restored"

  if [[ "$failures" -ne 0 ]]; then
    echo "codegg-core boundary self-test: $failures failing" >&2
    return 1
  fi
  echo "codegg-core boundary self-test: all checks pass"
  return 0
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
  exit $?
fi

run_checks
