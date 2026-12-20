#!/usr/bin/env bash
#
# verify.sh — Canonical local verification entry point for CodeGG.
#
# Usage:
#   scripts/verify.sh quick    — cheap repository sanity for ordinary iteration
#   scripts/verify.sh full     — broad maintainer/developer verification before handoff or release
#   scripts/verify.sh scoped [base-ref]
#                              — developer-local verification of only the tests a
#                                change can affect (default base: origin/main)
#   scripts/verify.sh help     — print usage
#
# Resource policy:
#   Broad Cargo commands use CARGO_BUILD_JOBS=2 by default (local
#   developer machines). Hosted CI sets CARGO_BUILD_JOBS=4 (== runner
#   vCPUs, M001 disposition in architecture/testing.md). Test execution
#   stays serial within each binary; cross-binary parallelism comes
#   from nextest profile `ci`.
#   Callers may override any env var before invoking this script.
#
# The script stops at the first failing command and returns its status.

set -euo pipefail

# ── Resolve repository root from script location ────────────────────────────
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"

# ── Broad-test resource contract (matches CI) ───────────────────────────────
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"

# ── Usage ───────────────────────────────────────────────────────────────────
usage() {
    cat <<'EOF'
Usage: scripts/verify.sh <mode>

Modes:
  quick   The iteration gate (< 3 min): the read-only guard tier and a
          workspace type-check of the library and binary targets.
          Developers run focused tests for changed code separately.
  full    The pre-push gate: every guard including its self-tests, clippy,
          the sandbox helper, and the whole workspace suite.
  scoped [base-ref]
          Developer-local verification of only the tests a change can
          affect, on quick's guard tier (default base: origin/main).
          The hosted CI job's scope is unchanged.
  guards [plain|self-test|all] [--ci]
          Run only the guard suite. --ci restricts it to the subset the
          hosted workflow runs.
  run-survival
          Opt-in C006 proof: launches two isolated TUI sessions and
          records the run-survival receipt. Runtime is unmeasured; it is
          not part of quick, full, scoped or CI.
  help    Print this message.

Guard tiers:
  plain       read-only, mutually independent, run concurrently
              (GUARD_JOBS, default min(8, cores))
  self-test   injects a defect into a mirror of the tree and proves the
              guard rejects it; serial; part of full and the hosted job

Resource policy:
  Broad Cargo commands set CARGO_BUILD_JOBS=2 by default.
  Test execution uses nextest profile `ci` (serial within each binary,
  parallel across binaries); plain `cargo test` broad runs keep
  --test-threads=1.
  Callers may override via environment variables.
  cargo-nextest is required for full and scoped mode.
EOF
}

# ── Guard tier ──────────────────────────────────────────────────────────────
# Every guard is recorded once, below, as `<tier> <command>`. `plain` is
# read-only and mutually independent, so the driver runs it concurrently: that
# is the tier an iteration loop pays for. `self-test` injects a defect into a
# mirror of the tree and proves the guard rejects it — guard-of-the-guard
# evidence, and serial because the injection is the point. A trailing
# `# local-only` marks a guard the hosted workflow keeps in its own step list.
run_guards() {
    local tier="all"
    local hosted=""
    local argument
    local jobs_args=()
    if [ -n "${GUARD_JOBS:-}" ]; then
        jobs_args=(--jobs "$GUARD_JOBS")
    fi
    for argument in "$@"; do
        case "$argument" in
            --ci) hosted="--ci" ;;
            plain|self-test|all) tier="$argument" ;;
            *) echo "Error: unknown guard tier '$argument'" >&2; exit 2 ;;
        esac
    done
    echo "==> guards (tier: $tier, jobs: ${GUARD_JOBS:-auto})"
    python3 "$REPO_ROOT/scripts/run_guards.py" --tier "$tier" ${jobs_args[@]+"${jobs_args[@]}"} $hosted <<'GUARDS'
plain cargo fmt --check --all  # local-only
plain python3 scripts/generate_builtin_agents.py --check
plain python3 scripts/generate_subagent_names.py --check
plain python3 scripts/generate_decision_runtime_fixtures.py --check
plain python3 scripts/generate_tool_advisor_corpus.py --check
plain python3 scripts/generate_causal_m005_holdout.py --check
self-test ./scripts/check-core-boundary.sh --self-test
plain ./scripts/check-core-boundary.sh
self-test python3 scripts/check_tui_dependency_direction.py --self-test
plain python3 scripts/check_tui_dependency_direction.py
plain ./scripts/check-client-boundary.sh  # local-only
plain ./scripts/check-desktop-boundary.sh  # local-only
self-test python3 scripts/check_command_catalog_ownership.py --self-test
plain python3 scripts/check_command_catalog_ownership.py
self-test python3 scripts/check_lsp_service_identity.py --self-test  # local-only
plain python3 scripts/check_lsp_service_identity.py  # local-only
self-test python3 scripts/check_frontend_action_set.py --self-test
plain python3 scripts/check_frontend_action_set.py
self-test python3 scripts/check_toast_disposition.py --self-test
plain python3 scripts/check_toast_disposition.py
self-test python3 scripts/check_no_session_named_refusals.py --self-test
plain python3 scripts/check_no_session_named_refusals.py
self-test python3 scripts/check_desktop_gate_wiring.py --self-test
plain python3 scripts/check_desktop_gate_wiring.py
self-test python3 scripts/check_desktop_panel_authority.py --self-test
plain python3 scripts/check_desktop_panel_authority.py
self-test python3 scripts/check_desktop_editor_authority.py --self-test
plain python3 scripts/check_desktop_editor_authority.py
self-test python3 scripts/check_sandbox_helper_package_cut.py --self-test
plain python3 scripts/check_sandbox_helper_package_cut.py
self-test python3 scripts/check_sandbox_contract.py --self-test
plain python3 scripts/check_sandbox_contract.py
self-test python3 scripts/check_sandbox_policy_wiring.py --self-test
plain python3 scripts/check_sandbox_policy_wiring.py
plain python3 scripts/check_adr_integrity.py
plain python3 scripts/check_execution_ownership.py
self-test python3 scripts/check_tool_broker_boundary.py --self-test
plain python3 scripts/check_tool_broker_boundary.py
self-test python3 scripts/check_remote_tool_classification.py --self-test
plain python3 scripts/check_remote_tool_classification.py
self-test python3 scripts/check_advisor_consultation.py --self-test
plain python3 scripts/check_advisor_consultation.py
self-test python3 scripts/check_agent_roster_consistency.py --self-test
plain python3 scripts/check_agent_roster_consistency.py
self-test python3 scripts/check_agent_identity_literals.py --self-test
plain python3 scripts/check_agent_identity_literals.py
self-test python3 scripts/check_daemon_cwd_usage.py --self-test
plain python3 scripts/check_daemon_cwd_usage.py
self-test python3 scripts/check_progress_recovery_observation.py --self-test
plain python3 scripts/check_progress_recovery_observation.py
self-test python3 scripts/check_headless_workspace_registry_binding.py --self-test
plain python3 scripts/check_headless_workspace_registry_binding.py
self-test python3 scripts/check_scratch_reclaim_invariants.py --self-test
plain python3 scripts/check_scratch_reclaim_invariants.py
self-test python3 scripts/check_git_forbidden_patterns.py --self-test
plain python3 scripts/check_git_forbidden_patterns.py
self-test python3 scripts/check_git_consistency_consumers.py --self-test
plain python3 scripts/check_git_consistency_consumers.py
self-test python3 scripts/check_contained_worktree_grant.py --self-test
plain python3 scripts/check_contained_worktree_grant.py
self-test python3 scripts/check_subagent_notification_wiring.py --self-test
plain python3 scripts/check_subagent_notification_wiring.py
self-test python3 scripts/check_delegated_transcript_store.py --self-test
plain python3 scripts/check_delegated_transcript_store.py
self-test python3 scripts/check_delegated_continuation_authority.py --self-test
plain python3 scripts/check_delegated_continuation_authority.py
self-test bash scripts/check_projection_disclosure.sh --self-test
plain bash scripts/check_projection_disclosure.sh
self-test bash scripts/check_projection_publication_seam.sh --self-test
plain bash scripts/check_projection_publication_seam.sh
self-test python3 scripts/check_websocket_bounds.py --self-test
plain python3 scripts/check_websocket_bounds.py
self-test python3 scripts/check_contained_worktree_hooks_path.py --self-test
plain python3 scripts/check_contained_worktree_hooks_path.py
self-test python3 scripts/check_writer_fence_completeness.py --self-test
plain python3 scripts/check_writer_fence_completeness.py
self-test python3 scripts/check_checkout_mediation_authority.py --self-test
plain python3 scripts/check_checkout_mediation_authority.py
plain python3 scripts/check_network_intent_owner_wiring.py  # local-only
self-test python3 scripts/check_tui_project_authority.py --self-test
plain python3 scripts/check_tui_project_authority.py
self-test python3 scripts/check_project_vocabulary.py --self-test
plain python3 scripts/check_project_vocabulary.py
self-test python3 scripts/check_tui_editor_text_authority.py --self-test
plain python3 scripts/check_tui_editor_text_authority.py
self-test python3 scripts/check_tui_editor_key_authority.py --self-test
plain python3 scripts/check_tui_editor_key_authority.py
self-test python3 scripts/check_tui_editor_leaf_authority.py --self-test
plain python3 scripts/check_tui_editor_leaf_authority.py
plain python3 scripts/check_tui_editor_completion_authority.py
self-test python3 scripts/check_tui_editor_apply_path.py --self-test
plain python3 scripts/check_tui_editor_apply_path.py
self-test python3 scripts/check_tui_editor_prefix_state.py --self-test
plain python3 scripts/check_tui_editor_prefix_state.py
self-test python3 scripts/check_tui_editor_doc_drift.py --self-test
plain python3 scripts/check_tui_editor_doc_drift.py
self-test python3 scripts/check_tui_files_keymap_drift.py --self-test
plain python3 scripts/check_tui_files_keymap_drift.py
self-test python3 scripts/check_tui_files_no_local_fs.py --self-test
plain python3 scripts/check_tui_files_no_local_fs.py
self-test python3 scripts/check_dialog_frame_conformance.py --self-test
plain python3 scripts/check_dialog_frame_conformance.py
self-test python3 scripts/check_tui_dialog_input_reachability.py --self-test
plain python3 scripts/check_tui_dialog_input_reachability.py
self-test python3 scripts/check_tui_transcript_row_ownership.py --self-test
plain python3 scripts/check_tui_transcript_row_ownership.py
self-test python3 scripts/check_tui_width_and_theme_ownership.py --self-test
plain python3 scripts/check_tui_width_and_theme_ownership.py
self-test python3 scripts/check_tui_unused_import_allowance.py --self-test
plain python3 scripts/check_tui_unused_import_allowance.py
self-test python3 scripts/check_tui_effect_registration.py --self-test
plain python3 scripts/check_tui_effect_registration.py
self-test python3 scripts/check_comment_budget.py --self-test
plain python3 scripts/check_comment_budget.py
self-test python3 scripts/audit_legibility.py --self-test
plain python3 scripts/audit_legibility.py --check
self-test python3 scripts/check_doc_budget.py --self-test
plain python3 scripts/check_doc_budget.py
self-test python3 scripts/check_tui_transport_authority.py --self-test
plain python3 scripts/check_tui_transport_authority.py
self-test python3 scripts/check_tui_subagent_name_pool_isolation.py --self-test
plain python3 scripts/check_tui_subagent_name_pool_isolation.py
self-test python3 scripts/check_tui_composer_key_authority.py --self-test
plain python3 scripts/check_tui_composer_key_authority.py
self-test python3 scripts/check_tui_composer_keymap_drift.py --self-test
plain python3 scripts/check_tui_composer_keymap_drift.py
self-test python3 scripts/check_no_nested_runtime_block_on.py --self-test
plain python3 scripts/check_no_nested_runtime_block_on.py
self-test python3 scripts/check_command_argument_contract.py --self-test
plain python3 scripts/check_command_argument_contract.py
self-test python3 scripts/check_tui_render_cost.py --self-test
plain python3 scripts/check_tui_render_cost.py
plain python3 scripts/check_daemon_listing_authority.py  # local-only
self-test python3 scripts/check_http_route_disposition.py --self-test
plain python3 scripts/check_http_route_disposition.py
self-test python3 scripts/check_writer_disposition.py --self-test
plain python3 scripts/check_writer_disposition.py
self-test python3 scripts/check_remote_trust_policy.py --self-test  # local-only
plain python3 scripts/check_remote_trust_policy.py  # local-only
self-test python3 scripts/check_process_denial.py --self-test
plain python3 scripts/check_process_denial.py
self-test python3 scripts/check_shared_checkout.py --self-test
plain python3 scripts/check_shared_checkout.py
self-test python3 scripts/check_blackboard_contract_matrix.py --self-test
plain python3 scripts/check_blackboard_contract_matrix.py
plain python3 scripts/check_audit_coverage.py
plain python3 scripts/check_queue_delivery_callsites.py
self-test python3 scripts/check_memory_test_isolation.py --self-test
plain python3 scripts/check_memory_test_isolation.py
plain python3 scripts/check_queue_write_transaction_shape.py
plain python3 scripts/check_scheduler_bypass.py
self-test python3 scripts/check_existing_worktree_read_only.py --self-test
plain python3 scripts/check_existing_worktree_read_only.py
plain python3 scripts/check_config_merge_coverage.py
self-test python3 scripts/check_config_merge_coverage.py --self-test
self-test python3 scripts/check_config_provenance.py --self-test
plain python3 scripts/check_config_provenance.py
self-test python3 scripts/check_config_write_authority.py --self-test
plain python3 scripts/check_config_write_authority.py
plain python3 scripts/check_provider_wire_boundary.py  # local-only
plain python3 scripts/check_provider_wire_cutover.py  # local-only
self-test python3 scripts/check_reasoning_intent_fidelity.py --self-test
plain python3 scripts/check_reasoning_intent_fidelity.py
self-test python3 scripts/check_reasoning_offer_provenance.py --self-test  # local-only
plain python3 scripts/check_reasoning_offer_provenance.py  # local-only
self-test python3 scripts/check_reasoning_vocabulary_open.py --self-test
plain python3 scripts/check_reasoning_vocabulary_open.py
self-test python3 scripts/check_model_profile_capability_mirror.py --self-test
plain python3 scripts/check_model_profile_capability_mirror.py
plain python3 scripts/capture_model_adapters.py --check  # local-only
self-test python3 scripts/check_tui_reasoning_surface.py --self-test
plain python3 scripts/check_tui_reasoning_surface.py
plain python3 scripts/check_provider_qualification.py  # local-only
plain python3 scripts/check_provider_multi_surface_dispatch.py  # local-only
plain python3 scripts/check_openai_endpoint_composition.py  # local-only
plain python3 scripts/check_provider_catalog_consistency.py  # local-only
self-test python3 scripts/check_no_hardcoded_models.py --self-test
plain python3 scripts/check_no_hardcoded_models.py
plain python3 scripts/check_no_hardcoded_selection_colours.py  # local-only
plain python3 scripts/check_provider_resilience_ownership.py  # local-only
plain python3 scripts/check_eggwork_target_routing.py  # local-only
self-test python3 scripts/check_eggwork_target_routing.py --self-test  # local-only
plain python3 scripts/check_first_party_skills.py  # local-only
plain python3 scripts/check_shell_policy_test_safety.py
plain python3 scripts/check_destructive_risk_signal_coverage.py
self-test python3 scripts/check_destructive_risk_signal_coverage.py --self-test
plain python3 scripts/test_shell_policy_test_safety.py
plain python3 scripts/check_cargo_profile_alignment.py
self-test python3 scripts/check_cargo_profile_alignment.py --self-test
plain python3 scripts/check_test_ownership.py
self-test python3 scripts/check_test_ownership.py --self-test
self-test python3 scripts/scoped_selection.py --self-test
plain python3 scripts/check_test_target_references.py
self-test python3 scripts/check_test_target_references.py --self-test
plain python3 scripts/check_test_assertion_quality.py
self-test python3 scripts/check_test_assertion_quality.py --self-test
plain python3 scripts/check_test_duplication.py
self-test python3 scripts/check_test_duplication.py --self-test
plain python3 scripts/check_test_portfolio.py
self-test python3 scripts/check_test_portfolio.py --self-test
plain python3 scripts/check_test_consolidation.py
self-test python3 scripts/check_test_consolidation.py --self-test
plain python3 scripts/check_feature_pass_coverage.py
self-test python3 scripts/check_feature_pass_coverage.py --self-test
plain python3 scripts/check_tool_program_parse_only.py
self-test python3 scripts/check_tool_program_parse_only.py --self-test
plain python3 scripts/check_job_state_terminality_agreement.py
self-test python3 scripts/check_job_state_terminality_agreement.py --self-test
self-test python3 scripts/check_test_filter_execution.py --self-test
plain python3 scripts/check_test_filter_execution.py
self-test python3 scripts/check_test_self_reexec_paths.py --self-test
plain python3 scripts/check_test_self_reexec_paths.py
self-test python3 scripts/check_test_common_binding.py --self-test
plain python3 scripts/check_test_common_binding.py
self-test python3 scripts/check_tui_render_invariant_baseline.py --self-test
plain python3 scripts/check_tui_render_invariant_baseline.py
self-test python3 scripts/check_session_replay_fixtures.py --self-test
plain python3 scripts/check_session_replay_fixtures.py
self-test python3 scripts/check_request_ledger_writers.py --self-test
plain python3 scripts/check_request_ledger_writers.py
self-test python3 scripts/check_storage_catalog.py --self-test
plain python3 scripts/check_storage_catalog.py
self-test python3 scripts/check_tool_catalog.py --self-test
plain python3 scripts/check_tool_catalog.py
plain python3 scripts/check_project_catalog_invariants.py
self-test python3 scripts/check_plan_corpus_read_authority.py --self-test
plain python3 scripts/check_plan_corpus_read_authority.py
self-test python3 scripts/check_planning_corpus_authority.py --self-test
plain python3 scripts/check_planning_corpus_authority.py
self-test python3 scripts/check_postmortems.py --self-test
plain python3 scripts/check_postmortems.py
self-test python3 scripts/check_approval_reviewer.py --self-test
plain python3 scripts/check_approval_reviewer.py
self-test python3 scripts/check_approval_router.py --self-test
plain python3 scripts/check_approval_router.py
self-test python3 scripts/check_audit_invariants.py --self-test
plain python3 scripts/check_audit_invariants.py
self-test python3 scripts/check_authorization_matrix.py --self-test
plain python3 scripts/check_authorization_matrix.py
self-test python3 scripts/check_discovery_invariants.py --self-test
plain python3 scripts/check_discovery_invariants.py
self-test python3 scripts/check_execution_subject_ownership.py --self-test
plain python3 scripts/check_execution_subject_ownership.py
self-test python3 scripts/check_identity_path_usage.py --self-test
plain python3 scripts/check_identity_path_usage.py
self-test python3 scripts/check_idle_continuation_callsites.py --self-test
plain python3 scripts/check_idle_continuation_callsites.py
self-test python3 scripts/check_master_key_resolver.py --self-test
plain python3 scripts/check_master_key_resolver.py
self-test python3 scripts/check_model_select_convergence.py --self-test
plain python3 scripts/check_model_select_convergence.py
self-test python3 scripts/check_policy_surface.py --self-test
plain python3 scripts/check_policy_surface.py
self-test python3 scripts/check_project_agent_pwd_inference.py --self-test
plain python3 scripts/check_project_agent_pwd_inference.py
self-test python3 scripts/check_projection_transport_isolation.py --self-test
plain python3 scripts/check_projection_transport_isolation.py
self-test python3 scripts/check_projection_transport_lifecycle.py --self-test
plain python3 scripts/check_projection_transport_lifecycle.py
self-test python3 scripts/check_provider_connection_definition_authority.py --self-test
plain python3 scripts/check_provider_connection_definition_authority.py
self-test ./scripts/check_provider_connections_m4_coverage.sh --self-test
plain ./scripts/check_provider_connections_m4_coverage.sh
self-test ./scripts/check_provider_connections_tombstone_compat.sh --self-test
plain ./scripts/check_provider_connections_tombstone_compat.sh
self-test ./scripts/check_sdm_compatibility.sh --self-test
self-test python3 scripts/check_task_trigger_boundaries.py --self-test
plain python3 scripts/check_task_trigger_boundaries.py
self-test python3 scripts/check_windows_test_support_release.py --self-test
plain python3 scripts/check_windows_test_support_release.py
self-test python3 scripts/check_work_order_coordinator.py --self-test
plain python3 scripts/check_work_order_coordinator.py
self-test python3 scripts/check_work_plan_repository_binding.py --self-test
plain python3 scripts/check_work_plan_repository_binding.py
GUARDS
}

run_quick() {
    echo "==> Quick verification"

    # The iteration tier: read-only guards only, and a type-check of the
    # library and binary targets. Test-target type errors and the guard
    # self-tests are the pre-push gate's job (`full`), not this one's — a
    # developer who has to wait for them stops running this at all.
    run_guards plain

    # Harness Lab remains a local development suite. Run it explicitly; it is
    # not part of this gate or of release builds.

    echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo check --workspace --locked"
    (cd "$REPO_ROOT" && cargo check --workspace --locked)

    echo "==> Quick verification passed."
}

# ── Full tier ───────────────────────────────────────────────────────────────
run_full() {
    echo "==> Full verification"
    echo "==> Broad-test environment: CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS nextest profile ci"

    if ! command -v cargo-nextest >/dev/null 2>&1; then
        echo "Error: full mode requires cargo-nextest (cargo install cargo-nextest --locked)" >&2
        exit 1
    fi

    # The scratch allocator refuses a per-user cache root another user could
    # write to, and it creates the root it depends on privately. The sweep must
    # not inherit the operator's cache root: its result has to be a property of
    # the product rather than of the machine the sweep ran on. A private
    # directory outside the workspace keeps the scratch root outside every
    # granted workspace root, exactly as the real per-user cache root is.
    sweep_cache_home="$(mktemp -d "${TMPDIR:-/tmp}/codegg-sweep-cache.XXXXXX")"
    export XDG_CACHE_HOME="$sweep_cache_home"
    trap 'rm -rf "$sweep_cache_home"' EXIT
    echo "==> Sweep cache root: $XDG_CACHE_HOME"

    # Guards first, including the self-test tier: this mode is the pre-push
    # gate. The workspace type-check `quick` performs is not repeated here —
    # clippy below runs the same targets and is a superset of it.
    run_guards all

    echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo clippy --workspace --all-targets --locked -- -D warnings"
    (cd "$REPO_ROOT" && cargo clippy --workspace --all-targets --locked -- -D warnings)

    # The sandboxed integration tests load the trusted helper from the
    # Cargo profile directory. `cargo nextest` builds test targets, not
    # bins, so the helper is absent and every sandboxed launch fails
    # instantly — the sweep then reports a product defect that is only a
    # missing build artifact. CI builds it explicitly; a local sweep that
    # does not build it is not the same sweep.
    echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper"
    (cd "$REPO_ROOT" && cargo build --locked -p codegg-sandbox-helper --bin codegg-sandbox-helper)
    # A restored or pruned cache can leave the binary without the `deps`
    # directory the integration tests load it from.
    # CARGO_TARGET_DIR moves the profile directory, and a hardcoded `target`
    # would fail here — at the end of the longest mode, on a missing file.
    target_dir="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
    mkdir -p "$target_dir/debug/deps"
    cp "$target_dir/debug/codegg-sandbox-helper" "$target_dir/debug/deps/codegg-sandbox-helper"

    echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo nextest run --workspace --locked --profile ci"
    (cd "$REPO_ROOT" && cargo nextest run --workspace --locked --profile ci)

    # M002: the feature-enabled pass is BOUNDED. It builds and runs only the
    # test targets the extra feature set actually unlocks, instead of
    # re-linking every root integration target under the new feature set.
    #
    # `--lib` is the root package's library test target, and it is NOT optional:
    # feature-gated inline tests live there. The source-derived map comes from
    # `scripts/test_feature_gates.py`, its exact selector from
    # `scripts/test_feature_pass_filter.py`, and the coverage/wiring contract is
    # checked by `scripts/check_feature_pass_coverage.py`.
    #
    # The two feature-gated integration families remain whole and unfiltered:
    # `lsp_test_support` (the four `lsp-test-support` targets) and
    # `server_feature` (the five `server` targets). The
    # `windows-sandbox-test-support` and `linux-git-test-support` families
    # are gated on features this pass does not enable; they are qualified by
    # the platform-specific workflows, not here.
    #
    # The `subset` profile mirrors the `ci` profile's slot bound and keeps the
    # one per-test reservation the `ci` profile carries — that test is an
    # inline library test, so it IS in this bounded set. The `ci` profile's
    # whole-binary exclusions are not carried over: none of those binaries is
    # in the bounded set.
    #
    # A gated target whose feature is not enabled is a configuration error,
    # and cargo fails loudly on an unknown `--test` name. That is the
    # intended behaviour: a silently dropped target is the failure mode this
    # milestone exists to remove.
    feature_pass_selector="$(python3 "$REPO_ROOT/scripts/test_feature_pass_filter.py" --format nextest-expr)"
    echo "==> Feature-pass library selector: $feature_pass_selector"
    echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo nextest run -p codegg --locked --features server,plugins,lsp-test-support --profile subset --lib --filterset \"$feature_pass_selector\""
    (cd "$REPO_ROOT" && cargo nextest run -p codegg --locked --features server,plugins,lsp-test-support --profile subset --lib --filterset "$feature_pass_selector")

    echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo nextest run -p codegg --locked --features server,plugins,lsp-test-support --profile subset --test lsp_test_support --test server_feature"
    (cd "$REPO_ROOT" && cargo nextest run -p codegg --locked --features server,plugins,lsp-test-support --profile subset --test lsp_test_support --test server_feature)

    echo "==> Full verification passed."
}

# ── Scoped tier ─────────────────────────────────────────────────────────────
#
# Developer-local only. The hosted CI job's scope is unchanged and stays
# unchanged: `quick`, `full`, and the hosted job all run the whole suite.
#
# The scope is computed from `docs/test-ownership.toml` by
# `scripts/scoped_selection.py`. It is a *selector*: it never decides that a
# test does not need to run. A changed file with no mapping widens the
# affected member to its full surface, and a changed file outside every
# member widens the scope to the whole workspace. It never silently skips.
run_scoped() {
    local base="${1:-origin/main}"

    echo "==> Scoped verification (base: $base)"

    if ! command -v cargo-nextest >/dev/null 2>&1; then
        echo "Error: scoped mode requires cargo-nextest (cargo install cargo-nextest --locked)" >&2
        exit 1
    fi

    # The guards still run exactly as they do in `quick` (plan invariant I9).
    # Scoping composes with the change-trigger routing; it does not replace
    # or reorder it, and it does not escalate to the self-test tier: a
    # one-file change should not pay for guard-of-the-guard evidence.
    run_guards plain

    local selection
    if ! selection="$(python3 "$REPO_ROOT/scripts/scoped_selection.py" --base "$base" --format json)"; then
        echo "Error: the scoped selection could not be determined. Refusing to run." >&2
        exit 1
    fi

    echo "==> Scope"
    # Here-string, not a pipe: the formatter stops reading once it has parsed
    # the selection, and with `pipefail` a large selection made `printf` take
    # SIGPIPE (141) before the widened pass could start.
    python3 "$REPO_ROOT/scripts/scoped_selection.py" --base "$base" --format text <<< "$selection"

    # The workspace-wide widening case: run the ordinary workspace test pass.
    if grep -q '"widen_workspace": true' <<< "$selection"; then
        echo "==> Scope widened to the whole workspace; running the workspace-wide pass"
        echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo nextest run --workspace --locked --profile ci"
        (cd "$REPO_ROOT" && cargo nextest run --workspace --locked --profile ci)
        echo "==> Scoped verification passed."
        return 0
    fi

    # Otherwise: one Nextest invocation per affected member, so that a
    # `--test` name is only ever resolved against the package that owns it.
    # A member's library test target is included when it has one. A bin-only
    # member gets no --lib selector, so Nextest uses its default test targets.
    #
    # A target gated behind `required-features` cannot be built without its
    # features, so the features the selected targets are gated on are
    # enabled for that member's invocation. Naming a gated target without
    # enabling its feature is a cargo error, not a silent skip.
    local member_line name targets features has_lib
    while IFS=$'\t' read -r name targets features has_lib; do
        [ -n "$name" ] || continue
        local -a args=()
        if [ "$has_lib" = "true" ]; then
            args+=(--lib)
        fi
        local -a feature_args=()
        local target
        for target in $targets; do
            args+=(--test "$target")
        done
        if [ -n "$features" ]; then
            feature_args=(--features "$features")
        fi

        # `${arr[@]+"${arr[@]}"}"` is the portable-safe expansion of a possibly
        # empty array. Under `set -u`, plain `"${arr[@]}"` on an empty array is
        # an "unbound variable" error in bash 3.2 — which is the shell macOS
        # ships, and which this script runs under. `feature_args` is empty
        # whenever the selected targets need no cargo feature, which is the
        # common case, so the plain expansion would break the scoped mode on
        # every unfeatured selection.
        echo "==> CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS cargo nextest run -p $name --locked --profile ci ${feature_args[*]+"${feature_args[*]}"} ${args[*]+\"${args[*]}\"}"
        (cd "$REPO_ROOT" && cargo nextest run -p "$name" --locked --profile ci "${feature_args[@]+"${feature_args[@]}"}" "${args[@]+\"${args[@]}\"}")
    done < <(python3 "$REPO_ROOT/scripts/scoped_selection.py" --base "$base" --format members)

    echo "==> Scoped verification passed."
}

# ── Opt-in run-survival proof ───────────────────────────────────────────────
# C006's two-TUI driver. It is not part of quick, full, scoped or CI: it
# launches isolated sessions and its wall-clock runtime is unmeasured.
run_survival() {
    echo "==> Run-survival proof (opt-in; two isolated TUI sessions)"
    (cd "$REPO_ROOT" && python3 "$REPO_ROOT/scripts/codegg_run_survives_tui.py")
}

# ── Main ────────────────────────────────────────────────────────────────────
case "${1:-}" in
    quick)
        run_quick
        ;;
    full)
        run_full
        ;;
    scoped)
        shift
        run_scoped "${1:-origin/main}"
        ;;
    guards)
        # Run only the guard suite: `guards plain`, `guards --ci all`, and
        # so on. Tiers and the `--ci` subset are described in `usage`.
        shift
        run_guards "$@"
        ;;
    run-survival)
        run_survival
        ;;
    help|--help|-h)
        usage
        ;;
    *)
        echo "Error: unknown mode '${1:-}'" >&2
        echo "" >&2
        usage >&2
        exit 1
        ;;
esac
