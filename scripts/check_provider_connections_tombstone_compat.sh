#!/usr/bin/env bash
set -euo pipefail

# The additive provider-lifecycle surface under <root>. Prints the first
# missing piece and returns 1, so the gate names what moved.
check_tree() {
    local root="$1"
    local table

    rg -q 'migrate_v31' "${root}/crates/codegg-core/src/session/schema.rs" \
        || { echo "missing additive provider lifecycle migration"; return 1; }
    for table in provider_connection_lifecycle provider_connection_references \
        provider_connection_tombstones provider_connection_audit_events; do
        rg -q "${table}" "${root}/crates/codegg-core/src/session/schema.rs" \
            || { echo "missing ${table}"; return 1; }
    done

    rg -q 'pub async fn purge_eligibility' "${root}/crates/codegg-core/src/provider_connections.rs" \
        || { echo "missing purge eligibility API"; return 1; }
    rg -q 'pub async fn restore' "${root}/crates/codegg-core/src/provider_connections.rs" \
        || { echo "missing restore API"; return 1; }
    rg -q 'ProviderConnectionState::Tombstoned' "${root}/crates/codegg-core/src/provider_connections.rs" \
        || { echo "missing tombstone transition"; return 1; }

    # The deletion journal is the audit trail, and it is enough: the
    # reconcile pass reconstructs the pending-removal set from two actions.
    # A rotation writes `replace:superseded`; an explicit removal writes
    # `transition:tombstoned`, which the transition composes from the state
    # key, so the state above and the actions here are one contract.
    for action in replace:superseded transition:tombstoned; do
        rg -q -- "${action}" "${root}/src/core/eggpool.rs" \
            || { echo "missing the ${action} journal action"; return 1; }
    done
}

# Builds a tree that satisfies every rule. The optional argument names one
# piece to leave out, which is how the cases below inject their defect.
write_fixture() {
    local dir="$1"
    local skip="${2:-}"
    local table

    mkdir -p "${dir}/crates/codegg-core/src/session" "${dir}/src/core"
    : > "${dir}/src/core/eggpool.rs"
    if [ "${skip}" != "journal:rotation" ]; then
        printf 'replace:superseded\n' >> "${dir}/src/core/eggpool.rs"
    fi
    if [ "${skip}" != "journal:removal" ]; then
        printf 'transition:tombstoned\n' >> "${dir}/src/core/eggpool.rs"
    fi
    : > "${dir}/crates/codegg-core/src/session/schema.rs"
    if [ "${skip}" != "migration" ]; then
        printf 'async fn migrate_v31(conn: &Connection) {}\n' \
            >> "${dir}/crates/codegg-core/src/session/schema.rs"
    fi
    for table in provider_connection_lifecycle provider_connection_references \
        provider_connection_tombstones provider_connection_audit_events; do
        if [ "${skip}" != "table:${table}" ]; then
            printf 'CREATE TABLE IF NOT EXISTS %s (...);\n' "${table}" \
                >> "${dir}/crates/codegg-core/src/session/schema.rs"
        fi
    done

    : > "${dir}/crates/codegg-core/src/provider_connections.rs"
    if [ "${skip}" != "purge" ]; then
        printf 'pub async fn purge_eligibility(&self) {}\n' \
            >> "${dir}/crates/codegg-core/src/provider_connections.rs"
    fi
    if [ "${skip}" != "restore" ]; then
        printf 'pub async fn restore(&self) {}\n' \
            >> "${dir}/crates/codegg-core/src/provider_connections.rs"
    fi
    if [ "${skip}" != "tombstone" ]; then
        printf 'ProviderConnectionState::Tombstoned\n' \
            >> "${dir}/crates/codegg-core/src/provider_connections.rs"
    fi
}

self_test() {
    local failures=0

    run_case() {
        local name="$1"
        local expect_code="$2"
        local needle="$3"
        local defect="${4:-}"
        local dir
        dir="$(mktemp -d)"
        write_fixture "${dir}" "${defect}"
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

    run_case "a complete lifecycle surface" 0 ""
    run_case "a withdrawn migration" 1 "missing additive provider lifecycle migration" "migration"
    run_case "a dropped reference table" 1 \
        "missing provider_connection_tombstones" "table:provider_connection_tombstones"
    run_case "a dropped purge API" 1 "missing purge eligibility API" "purge"
    run_case "a dropped restore API" 1 "missing restore API" "restore"
    run_case "a dropped tombstone transition" 1 "missing tombstone transition" "tombstone"
    run_case "a dropped rotation journal action" 1 \
        "missing the replace:superseded journal action" "journal:rotation"
    run_case "a dropped removal journal action" 1 \
        "missing the transition:tombstoned journal action" "journal:removal"

    # Anti-vacuity: every rule is "rg found it", and an empty tree is exactly
    # what a renamed path looks like. It must be refused, not accepted.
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
        echo "provider-connections tombstone compatibility self-test failed: ${failures} case(s)"
        return 1
    fi
    echo "provider-connections tombstone compatibility self-test ok (9 cases)"
    return 0
}

if [ "${1:-}" = "--self-test" ]; then
    self_test
    exit $?
fi

check_tree "."
echo "provider-connections tombstone compatibility: ok"
