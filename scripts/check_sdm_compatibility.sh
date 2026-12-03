#!/usr/bin/env bash
#
# Verify a pinned external SDM (decision-model) checkout still satisfies the
# CodeGG compatibility contract.
#
# This is an *operator* command: it needs an SDM checkout on disk and a pinned
# 40-character commit SHA, then builds that checkout's `sdm-check-compat`
# binary over the frozen fixtures. It therefore cannot run unattended, which
# is why the two-argument form is not in `verify.sh quick`.
#
# What *is* automatic is this script's own gate: `--self-test` proves the
# usage contract, the SHA-shape check and the revision comparison all reject
# what they must, using a throwaway repository. A guard that runs only when
# somebody remembers it protects nothing, so the part that needs no external
# checkout runs in `quick` and in CI.
#
# Usage:
#   scripts/check_sdm_compatibility.sh <sdm-checkout> <expected-full-commit-sha>
#   scripts/check_sdm_compatibility.sh --self-test
#
set -euo pipefail

usage() {
    echo "usage: $0 <sdm-checkout> <expected-full-commit-sha>" >&2
    echo "       $0 --self-test" >&2
}

# The revision gate, split out so the self-test exercises exactly the code the
# operator path runs. Exits 2 on a malformed SHA, 1 on a mismatch, and returns
# 0 when the checkout is at the pinned revision.
verify_revision() {
    local sdm_repo=$1
    local expected_revision=$2
    if [[ ! "$expected_revision" =~ ^[0-9a-f]{40}$ ]]; then
        echo "expected revision must be a full 40-character commit SHA" >&2
        exit 2
    fi
    local actual_revision
    actual_revision=$(git -C "$sdm_repo" rev-parse HEAD)
    if [[ "$actual_revision" != "$expected_revision" ]]; then
        echo "SDM checkout revision mismatch: expected $expected_revision, got $actual_revision" >&2
        exit 1
    fi
}

self_test() {
    local failures=0
    local tmp
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/codegg-sdm-selftest.XXXXXX")
    # shellcheck disable=SC2064  # expand now: the trap runs after the block
    trap "rm -rf '$tmp'" EXIT

    local repo="$tmp/sdm"
    mkdir -p "$repo"
    git -C "$repo" init --quiet
    git -C "$repo" config user.email "selftest@example.com"
    git -C "$repo" config user.name "Self Test"
    printf 'x\n' > "$repo/fixture.txt"
    git -C "$repo" add fixture.txt
    git -C "$repo" commit --quiet -m "pinned revision"
    local head
    head=$(git -C "$repo" rev-parse HEAD)
    # A syntactically valid SHA that is definitely not this checkout's HEAD.
    local other
    if [[ "${head:0:1}" == "0" ]]; then other="1${head:1}"; else other="0${head:1}"; fi

    local status output

    status=0
    output=$("$0" 2>&1) || status=$?
    if [[ $status -ne 2 ]]; then
        echo "  FAIL: no arguments must exit 2, got $status" >&2
        failures=$((failures + 1))
    else
        echo "  ok: no arguments exits 2"
    fi

    status=0
    output=$("$0" "$repo" 2>&1) || status=$?
    if [[ $status -ne 2 ]]; then
        echo "  FAIL: one argument must exit 2, got $status" >&2
        failures=$((failures + 1))
    else
        echo "  ok: one argument exits 2"
    fi

    status=0
    output=$("$0" "$repo" "not-a-sha" 2>&1) || status=$?
    if [[ $status -ne 2 || "$output" != *"full 40-character commit SHA"* ]]; then
        echo "  FAIL: a malformed SHA must exit 2 with the shape message, got $status: $output" >&2
        failures=$((failures + 1))
    else
        echo "  ok: a malformed SHA is rejected"
    fi

    status=0
    output=$("$0" "$repo" "$other" 2>&1) || status=$?
    if [[ $status -ne 1 || "$output" != *"revision mismatch"* ]]; then
        echo "  FAIL: a mismatched revision must exit 1 naming the mismatch, got $status: $output" >&2
        failures=$((failures + 1))
    else
        echo "  ok: a mismatched revision is rejected, naming both revisions"
    fi

    # The matching case must get PAST the revision gate. The fixture deliberately
    # has no `sdm-training` package, so cargo fails; what the self-test asserts is
    # that the failure is cargo's and not the revision gate's. Without this case
    # the three rejections above would also pass on a script that rejects
    # everything -- the vacuous direction.
    printf '[workspace]\nmembers = []\n' > "$repo/Cargo.toml"
    status=0
    output=$("$0" "$repo" "$head" 2>&1) || status=$?
    if [[ "$output" == *"revision mismatch"* ]]; then
        echo "  FAIL: a matching revision must pass the revision gate" >&2
        failures=$((failures + 1))
    elif [[ $status -eq 0 ]]; then
        echo "  FAIL: the fixture has no sdm-training package, so the compatibility run must fail after the gate" >&2
        failures=$((failures + 1))
    else
        echo "  ok: a matching revision passes the gate and reaches the compatibility run"
    fi

    if [[ $failures -ne 0 ]]; then
        echo "sdm-compatibility guard self-test: $failures failing" >&2
        return 1
    fi
    echo "sdm-compatibility guard self-test: all checks pass"
    return 0
}

if [[ "${1:-}" == "--self-test" ]]; then
    self_test
    exit $?
fi

if [[ $# -ne 2 ]]; then
    usage
    exit 2
fi

sdm_repo=$1
expected_revision=$2
verify_revision "$sdm_repo" "$expected_revision"

cargo run --locked --manifest-path "$sdm_repo/Cargo.toml" \
    -p sdm-training --bin sdm-check-compat -- \
    "$sdm_repo/fixtures/codegg-compatibility-v1.jsonl" \
    "$sdm_repo/artifacts/compatibility-rank-v1.json"
