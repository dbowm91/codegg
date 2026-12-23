#!/usr/bin/env bash
set -euo pipefail

# The lifecycle surface under <root>. Prints the first missing piece and
# returns 1, so the gate names what moved instead of only failing.
check_tree() {
    local root="$1"
    local sym variant

    for sym in rotate refresh disable enable delete restore; do
        rg -q "pub (async )?fn ${sym}" "${root}/src/core/provider_connections.rs" \
            || { echo "missing ConnectionManager::${sym}"; return 1; }
    done

    rg -q 'Tombstoned' "${root}/crates/codegg-core/src/provider_connections.rs" \
        || { echo "missing ProviderConnectionState::Tombstoned"; return 1; }
    rg -q 'Error' "${root}/crates/codegg-core/src/provider_connections.rs" \
        || { echo "missing ProviderConnectionState::Error"; return 1; }

    # The Connection lifecycle is a CoreDaemon concern, not a WS-inline one:
    # src/server/ws.rs only maps a handful of JSON-RPC methods onto CoreRequest
    # and forwards them. Assert the request is actually *implemented* where it is
    # dispatched (src/core/daemon_providers.rs) and routed to the Providers
    # family (src/core/daemon_family.rs), rather than in the WS layer.
    for variant in ConnectionRotateBegin ConnectionRotateCancel ConnectionRotateStatus \
        ConnectionRefreshBegin ConnectionRefreshCancel ConnectionRefreshStatus \
        ConnectionEnable ConnectionDisable ConnectionDelete ConnectionRestore ConnectionPurge \
        ProviderConnectionImport; do
        rg -q "CoreRequest::${variant} \{" "${root}/src/core/daemon_providers.rs" \
            || { echo "missing daemon handler for CoreRequest::${variant}"; return 1; }
        rg -q "CoreRequest::${variant} \\{ [.][.] \\} => Self::Providers" "${root}/src/core/daemon_family.rs" \
            || { echo "missing Providers routing for CoreRequest::${variant}"; return 1; }
    done

    for variant in ConnectionRotateBegin ConnectionRotateCancel ConnectionRotateStatus \
        ConnectionRefreshBegin ConnectionRefreshCancel ConnectionRefreshStatus \
        ConnectionEnable ConnectionDelete ConnectionRestore ConnectionPurge \
        ProviderConnectionImport SessionLifecycleGet; do
        rg -q "${variant}" "${root}/crates/codegg-protocol/src/core.rs" \
            || { echo "missing CoreRequest::${variant}"; return 1; }
    done
}

# Builds a tree that satisfies every rule. Each argument names one piece to
# leave out, which is how the cases below inject their defect.
write_fixture() {
    local dir="$1"
    local skip_symbol="${2:-}"
    local skip_handler="${3:-}"
    local skip_route="${4:-}"
    local skip_protocol="${5:-}"
    local skip_state="${6:-}"
    local sym variant

    mkdir -p "${dir}/src/core" "${dir}/crates/codegg-core/src" "${dir}/crates/codegg-protocol/src"

    : > "${dir}/src/core/provider_connections.rs"
    for sym in rotate refresh disable enable delete restore; do
        if [ "${sym}" != "${skip_symbol}" ]; then
            printf 'pub async fn %s(&self) {}\n' "${sym}" >> "${dir}/src/core/provider_connections.rs"
        fi
    done

    : > "${dir}/crates/codegg-core/src/provider_connections.rs"
    if [ "${skip_state}" != "Tombstoned" ]; then
        printf 'Tombstoned\n' >> "${dir}/crates/codegg-core/src/provider_connections.rs"
    fi
    if [ "${skip_state}" != "Error" ]; then
        printf 'Error\n' >> "${dir}/crates/codegg-core/src/provider_connections.rs"
    fi

    : > "${dir}/src/core/daemon_providers.rs"
    : > "${dir}/src/core/daemon_family.rs"
    : > "${dir}/crates/codegg-protocol/src/core.rs"
    for variant in ConnectionRotateBegin ConnectionRotateCancel ConnectionRotateStatus \
        ConnectionRefreshBegin ConnectionRefreshCancel ConnectionRefreshStatus \
        ConnectionEnable ConnectionDisable ConnectionDelete ConnectionRestore ConnectionPurge \
        ProviderConnectionImport; do
        if [ "${variant}" != "${skip_handler}" ]; then
            printf 'CoreRequest::%s { .. } => {}\n' "${variant}" \
                >> "${dir}/src/core/daemon_providers.rs"
        fi
        if [ "${variant}" != "${skip_route}" ]; then
            printf 'CoreRequest::%s { .. } => Self::Providers,\n' "${variant}" \
                >> "${dir}/src/core/daemon_family.rs"
        fi
        if [ "${variant}" != "${skip_protocol}" ]; then
            printf '%s\n' "${variant}" >> "${dir}/crates/codegg-protocol/src/core.rs"
        fi
    done
    if [ "${skip_protocol}" != "SessionLifecycleGet" ]; then
        printf 'SessionLifecycleGet\n' >> "${dir}/crates/codegg-protocol/src/core.rs"
    fi
}

self_test() {
    local failures=0

    # name | expected exit | expected output | defect
    run_case() {
        local name="$1"
        local expect_code="$2"
        local needle="$3"
        shift 3
        local dir
        dir="$(mktemp -d)"
        write_fixture "${dir}" "$@"
        local output code
        if output="$(check_tree "${dir}" 2>&1)"; then
            code=0
        else
            code=$?
        fi
        rm -rf "${dir}"
        if [ "${code}" -ne "${expect_code}" ]; then
            echo "  FAIL ${name}: expected exit ${expect_code}, got ${code} (${output})"
            failures=$((failures + 1))
            return
        fi
        if [ -n "${needle}" ] && ! printf '%s' "${output}" | grep -q -- "${needle}"; then
            echo "  FAIL ${name}: expected output to name '${needle}', got '${output}'"
            failures=$((failures + 1))
            return
        fi
        echo "  ok   ${name}"
    }

    run_case "a complete lifecycle surface" 0 "" ""
    run_case "a removed ConnectionManager method" 1 "missing ConnectionManager::delete" "delete"
    run_case "a removed tombstone transition" 1 "missing ProviderConnectionState::Tombstoned" "" "" "" "" "Tombstoned"
    run_case "a removed daemon handler" 1 \
        "missing daemon handler for CoreRequest::ConnectionPurge" "" "ConnectionPurge"
    run_case "a removed Providers route" 1 \
        "missing Providers routing for CoreRequest::ConnectionRotateBegin" "" "" "ConnectionRotateBegin"
    run_case "a removed protocol variant" 1 "missing CoreRequest::SessionLifecycleGet" \
        "" "" "" "SessionLifecycleGet"
    run_case "a removed import handler" 1 \
        "missing daemon handler for CoreRequest::ProviderConnectionImport" \
        "" "ProviderConnectionImport"

    # Anti-vacuity: every rule is "rg found it". An empty tree is what a renamed
    # path looks like, and it must be reported missing rather than accepted.
    local empty
    empty="$(mktemp -d)"
    local empty_code
    if check_tree "${empty}" > /dev/null 2>&1; then
        empty_code=0
    else
        empty_code=$?
    fi
    rm -rf "${empty}"
    if [ "${empty_code}" -eq 0 ]; then
        echo "  FAIL an empty tree: the guard accepted a tree with nothing in it"
        failures=$((failures + 1))
    else
        echo "  ok   an empty tree is refused"
    fi

    if [ "${failures}" -ne 0 ]; then
        echo "provider-connections lifecycle coverage self-test failed: ${failures} case(s)"
        return 1
    fi
    echo "provider-connections lifecycle coverage self-test ok (8 cases)"
    return 0
}

if [ "${1:-}" = "--self-test" ]; then
    self_test
    exit $?
fi

check_tree "."
echo "provider-connections lifecycle coverage: ok"
