# Harness Token Efficiency and Latency Corrective EFF004 — Closure Status

Status: blocked

Source implementation plan:

- `plans/implementation/harness-token-efficiency-and-latency-corrective/004-provider-independent-progressive-tool-disclosure.md`

Source subsystem roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` (§7 EFF004, §12)

Repository baseline reviewed: `923d39792a225466b3bba12f9009cfff4363a374`

Implementation commits: none; offline work is a working-tree change on top of the baseline, with no commit made.

## 1. Executive finding

The offline implementation is complete: a merged, query-time discovery view covers policy-allowed native and MCP tools; only a successful exact `name` + `detail=schema` lookup activates a deferred tool; activation is session-local in memory, re-resolved against current authority on every request and dropped on revocation; providers with native deferral keep their existing flags; providers without native deferral receive only immediate plus activated tools without `defer_loading`; ordering, alias and cache identity are deterministic; and `tool_deferral.defer_loading = false` restores all-authorized-immediate behavior.

EFF004 is **blocked**, not closed. Its required fresh-authorized EFF002 paired measurement was not run because EFF002 has no closed pre-registration/baseline and no fresh explicit authorization or admitted budget exists; no live token or correctness verdict is claimed.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| §13.1 `tool_search` returns policy-allowed native and MCP tools through one bounded, query-time-filtered view; hidden/denied/blocked are indistinguishable from unknown | `ToolSearchSession`/`ToolSearchTool`, `replace_surface`, `policy_allows`, `discovery_metadata_for_surface`, `bounded_schema`; tests `merged_discovery_covers_mcp_and_hides_denied_like_unknown`, `hidden_and_denied_tools_cannot_be_described`, `empty_query_lists_only_allowed_tools_in_bounded_pages`, `discovery_metadata_bounds_mcp_description_and_uses_resolved_deferral`, `mcp_definitions_obey_palette_projection_and_disabled_filter` | Pass offline | MCP tools are projected into the discovery view, not registered in `ToolCatalog` |
| §13.2 Only successful exact `name` + `detail=schema` lookup activates; broad/summary/browse/task-group/advisor paths never activate | `ToolSearchSession::activate_exact`, exact branch in `ToolSearchTool::execute`; tests `only_exact_deferred_schema_lookup_queues_activation`, `unknown_schema_lookup_in_promote_mode_is_safe_and_does_not_activate`, `broad_search_is_compact_and_schema_expansion_is_exact`, `exact_schema_lookup_reports_provider_limit_without_queueing` | Pass offline | Activation is advertisement only; calls still enter through `ToolBroker` |
| §13.3 Activation is session-local in memory, applies to the next request, persists while allowed, re-resolves authority every request, drops on revocation, requires a fresh lookup after re-allow, restart starts empty | Session-owned `SessionRuntime.tool_search_session` cloned into `TurnRunInput` → `build_session_tool_registry_with_run_store_root_and_search_session` → registry/`ToolSearchTool`; per-iteration refresh via `refresh_tool_definitions_for_request`; tests `activation_is_ordered_pruned_and_session_local`, `concurrent_exact_lookups_deduplicate_within_one_session`, `plan_mode_revokes_activation_and_requires_a_fresh_lookup`, `non_native_provider_applies_exact_lookup_on_the_next_request`, plus second-loop isolation coverage in `agent::request_preparation` | Pass offline | No durable activation or cross-session sharing |
| §13.4 Native deferral keeps existing behavior (MCP obeys palette/exposure); non-native receives only immediate plus activated tools, never `defer_loading`; required/immediate/`always_loaded`/role/advisor/`max_initial_tools`/provider limits respected | `build_tool_definitions`, `immediate_mandates`, `apply_initial_tool_limit`, `append_active_definitions`, native/non-native branches and `strip_unsupported_defer_flags` in `src/agent/request_preparation.rs`; tests `native_provider_preserves_deferral_flags_and_rollback_restores_immediate_surface`, `unsupported_endpoint_receives_no_defer_loading_fields`, `initial_limit_keeps_required_and_moves_other_tools_to_discovery`, `max_initial_tools_keeps_required_tools_and_appends_activations`, `immediate_mandates_include_required_always_loaded_role_and_promoted_tools`, `request_preparation_uses_decision_rank_and_preserves_authority`, `active_deferred_definitions_append_in_canonical_order_using_surface_aliases`, `contextual_tools_are_host_state_driven_and_bounded`, `late_position_deferred_tool_reaches_the_advisor`, `immediate_tools_do_not_consume_neural_candidate_slots` | Pass offline | Native deferral semantics and provider limits preserved |
| §13.5 `tool_deferral.defer_loading = false` restores all-authorized-immediate behavior | `deferral_enabled` branch in `build_tool_definitions`; test `native_provider_preserves_deferral_flags_and_rollback_restores_immediate_surface` | Pass offline | Config schema/key unchanged |
| §13.6 Deterministic ordering (existing immediate/active order, new batch sorted canonical), aliases from `ResolvedToolSurface`, collisions fail closed, activation/revocation invalidates tool-definition cache identity | `pending_activations_apply_sorted_after_existing_active_order`, `active_deferred_definitions_append_in_canonical_order_using_surface_aliases`, `duplicate_wire_definitions_fail_closed`, `ToolSearchSession::cache_identity`, `tool_definition_surface_token` and refresh token in `src/agent/request_preparation.rs` | Pass offline | Alias maps remain authoritative; duplicate wire names fail closed |
| §13.7 MCP metadata bounded and secret-free; no server command/env/credentials or hidden-server existence leaks | `bounded_schema`, `discovery_metadata_for_surface`, `discovery_metadata_bounds_mcp_description_and_uses_resolved_deferral`, `merged_discovery_covers_mcp_and_hides_denied_like_unknown`; no MCP transport/config/credential changes | Pass offline | Discovery metadata carries names/descriptions/bounded schemas only |
| §13.8 Fresh-authorized EFF002 paired measurement shows predeclared token criterion improved with correctness/protected controls holding; measured numbers recorded; duration advisory | No EFF002 baseline, no fresh explicit authorization/admitted budget, no candidate run | **Blocked / not run** | Criterion explicitly unmet; no token claim |
| §13.9 §11 commands pass or failures accurately reported; docs/skills source verification current | Verification table below; docs/skills dated 2026-12-24 | Pass offline with baseline failures and plan-target discrepancy reported | No live qualification command run |

## 3. Production implementation evidence

Changed paths:

- Discovery/session: `src/tool/tool_search.rs`, `src/tool/mod.rs`, `src/tool/factory.rs`.
- Request assembly/authority: `src/agent/request_preparation.rs`, `src/agent/tool_surface.rs`, `src/agent/loop.rs`, `src/agent/coordinator.rs`, `src/agent/turn_runtime.rs`.
- Session ownership: `src/core/session_runtime.rs`, `src/core/daemon_turns.rs`.
- Docs/skills: `architecture/agent-tool-surface.md`, `architecture/tool.md`, `docs/tools.md`, `.opencode/skills/agent/SKILL.md`, `.opencode/skills/mcp-plugin/SKILL.md`.
- Shared workstream maintenance: `architecture/overview.md`, `docs/test-portfolio.toml`, `docs/skill-budget.toml` re-banked/measured through sanctioned scripts.

Confirmations:

- `ResolvedToolSurface` remains the sole provider-facing authority; discovery is a query-time view and activation never grants callability.
- `ToolBroker`, permission enforcement, plan-mode filtering and MCP exposure policy are unchanged; `src/tool/broker.rs`, `src/mcp/mod.rs` and config schema files have no diff.
- Native `defer_loading` semantics and the `tool_deferral` config key/semantics are unchanged; non-native providers never receive `defer_loading`.
- Activation is memory-only and session-owned; MCP tools are not registered into `ToolCatalog`, and no durable state, protocol or config authority was added.

## 4. Verification executed

| Command | Result |
|---|---|
| `cargo test -p codegg --lib tool::tool_search` | 18 passed, 0 failed |
| `cargo test -p codegg --lib tool::catalog` | 24 passed, 0 failed |
| `cargo test -p codegg --lib agent::request_preparation` | 33 passed, 0 failed |
| `cargo test -p codegg --lib agent::tool_surface` | 6 passed, 0 failed |
| `cargo test -p codegg --lib mcp::` | 37 passed, 0 failed |
| `cargo test -p codegg --test tool_catalog` | 9 passed, 1 failed: pre-existing stale generated-catalog comparison (committed `glob` vs rendered `git_query`); `architecture/tool-catalog.md` unchanged |
| `cargo test -p codegg --test tool_surface_minimization -- --test-threads=1` | exit 101: `error: no test target named tool_surface_minimization in codegg package`; the module lives in `tests/agent_loop/tool_surface_minimization` (`tests/agent_loop/mod.rs`) |
| Equivalent actual target: `cargo test -p codegg --test agent_loop -- tool_surface_minimization --test-threads=1` | 13 passed, 0 failed |
| `cargo fmt --all -- --check` | exit 0 |
| `python3 scripts/check_tool_broker_boundary.py` | exit 0 |
| `python3 scripts/check_first_party_skills.py` | exit 0 |
| `scripts/verify.sh scoped` | exit 100: 151 guards passed; nextest aborted at 427/19,799 with 425 passed, 2 failed (`agent::registry` built-in count, pre-existing), 12 skipped |
| `scripts/verify.sh quick` | exit 0 |
| `git diff --check` | exit 0 |

No live qualification command was run.

## 5. Invariant review

- One tool authority: `ResolvedToolSurface` resolves definitions and aliases; discovery projects metadata from that resolved surface; activation filters only the advertisement of already-authorized deferred tools; `ToolBroker` and permissions are untouched.
- Deterministic surface: immediate/active order is preserved and newly activated tools are appended in canonical order via wire aliases; duplicate wire names fail closed; cache identity and the surface refresh token change on activation/revocation.
- Session isolation: the search session is owned by `SessionRuntime` and cloned into the turn; separate loops/sessions start with isolated activation state; no durable or cross-session map exists.
- Rollback: `tool_deferral.defer_loading = false` strips deferral and sends all authorized tools immediately.
- Bounded/untrusted MCP metadata: descriptions are bounded and schemas use the existing bounded projection; server config, commands, env and credentials never enter discovery metadata.

## 6. Failure and recovery review

Unknown/hidden/denied names return the same non-result; broad or summary lookups never queue activation. A provider limit overflow either logs and returns an empty surface when mandatory immediate tools exceed the limit or caps activations and refuses to queue beyond capacity. Plan-mode change drops activation and requires a fresh lookup. No persistence, restart, cancellation or contention path changed; in-memory session state starts empty after restart by construction.

## 7. Migration and compatibility review

No migration, protocol or configuration change. Existing registry/factory callers keep fresh-session behavior through compatibility wrappers; production session turns share the session-owned handle. Native deferral behavior is preserved, and the rollback config path is unchanged.

## 8. Security review

Discovery only returns policy-allowed metadata from the resolved surface; hidden, denied and disabled tools are filtered before projection and indistinguishable from unknown tools. Activation does not bypass permission, plan-mode or broker checks; the new MCP execution test confirms an activated MCP tool still executes through the existing permission boundary. MCP metadata is bounded by the existing schema/description limits and secret-free. No credential or server configuration is read or logged.

## 9. Documentation and operations

- `architecture/agent-tool-surface.md`: merged discovery/activation pipeline, MCP metadata projection and serialization, limits, ordering and cache identity; 2026-12-24 source verification.
- `architecture/tool.md`: merged discovery/local activation and authority distinction; 2026-12-24 source verification.
- `docs/tools.md`: `tool_search` MCP coverage and exact-lookup activation behavior; 2026-12-24 source verification.
- `.opencode/skills/agent/SKILL.md` and `.opencode/skills/mcp-plugin/SKILL.md`: concise MCP discovery/activation guidance with 2026-12-24 source verification.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| High (evidence blocker) | EFF002 has no closed pre-registration/baseline; no fresh explicit authorization or admitted budget exists; live token/correctness candidate measurement was not run | §13.8 cannot be satisfied; EFF004 remains blocked and claims no token or correctness improvement | Close EFF002's authorized baseline, obtain fresh authorization/budget and run the frozen paired candidate command |
| Low | The plan §11 command `cargo test -p codegg --test tool_surface_minimization` names no Cargo test target; the module is `tests/agent_loop/tool_surface_minimization` | The literal plan command fails with exit 101 | Recorded here; equivalent filtered `agent_loop` command ran 13 tests and passed |
| Low | `cargo test -p codegg --test tool_catalog` fails a pre-existing stale generated-catalog comparison and `scripts/verify.sh scoped` aborts on two pre-existing `agent::registry` tests | Repository-level baseline checks are not green | Baseline hygiene items outside EFF004; generated catalog was not hand-edited |

## 11. Roadmap disposition

**EFF004 is blocked.** Offline discovery/activation implementation and tests are complete, but live paired qualification is absent because EFF002 is not closed and fresh authorization/budget is not available. No live token/correctness claim is made.

## 12. Registry updates

`plans/registry.md` (workstream row and EFF004 row), roadmap §12, and the EFF004 plan header are updated to blocked with this record cited.

## Source verification

**2026-12-24** — checked the working tree at repository baseline `923d39792a225466b3bba12f9009cfff4363a374` against `src/tool/tool_search.rs` (`ToolSearchSession`, `ToolSearchTool`, `activate_exact`, `replace_surface`, `cache_identity`), `src/agent/request_preparation.rs` (`build_tool_definitions`, `refresh_tool_definitions_for_request`, `tool_definition_surface_token`, `discovery_metadata_for_surface`, `immediate_mandates`, `append_active_definitions`), `src/agent/tool_surface.rs` (`ResolvedToolSurface`), `src/agent/loop.rs`, `src/core/session_runtime.rs`, `src/core/daemon_turns.rs`, and the named docs/skills; ran the §11 commands, guards and `scripts/verify.sh scoped` with the results above, including the missing plan test target and the equivalent passing `agent_loop` filter. No live qualification or provider call was run.

## Post-closure review correction (2026-12-24)

A read-only post-implementation review found offline defects preserved by the existing
tests: `build_tool_definitions` logs and returns `Vec::new()` on provider-limit overflow or
invalid surface resolution, so a request can proceed with `tools: []` instead of a typed
surfaced refusal; plugin-hook output (fresh and cached paths) bypasses the provider limit;
`tool_definition_surface_token` omits `contextual_revision` and other mutable inputs
(including tool-advisor mode) used by building/filtering; `set_activation_capacity`
silently truncates active/pending entries and late-registered native tools lack freshness
coverage; several required original §10 test classes are absent; the plan §11
`--test tool_surface_minimization` command names no Cargo target (correct:
`cargo test -p codegg --test agent_loop -- tool_surface_minimization --test-threads=1`);
and `architecture/agent-tool-surface.md` contains the typo "the provider's provider's tools
array" and an inaccurate over-limit refusal claim. The original closure claims above are
preserved as history; this addendum corrects the "offline complete" wording for those gaps.

Proposed corrective plan:
`plans/implementation/harness-token-efficiency-and-latency-corrective/007-tool-disclosure-limits-and-cache-identity-corrective.md`
(Status: proposed, registered as EFF007 in roadmap §12 and `plans/registry.md`).
`ResolvedToolSurface` remains sole authority; ToolBroker, permissions, MCP exposure, plan
mode, ceilings and config schema are unchanged; EFF004 remains blocked on an EFF002 closed
baseline and fresh live authorization/budget. No live qualification or provider call was
run by this review.

### Readiness review (2026-12-24)

EFF007 was reviewed read-only against the current working tree and corrected before
handoff: the plan now specifies an internal content-free `ToolSurfaceRefusal` returned by
`build_tool_definitions`/`rebuild_tool_definitions`/`refresh_tool_definitions_for_request`,
propagated through `loop.rs::run_inner` to existing
`AppError::Agent(AgentError::Invalid(code))` with zero provider calls (no empty, reduced or
over-limit array; commit-on-success/clear token on error; all callers updated); a shared
hook/advisor finalizer on fresh and cache-hit paths validating untrusted hook output
(shape, empty array, duplicates, authorized names, no silent `filter_map` drops) and
re-checking limits after the advisor append; a typed `ToolDefinitionCacheEntry` keyed by
one shared async `tool_surface_identity(model_profile)` closed input list (model, agent
id/deny digest, plan mode, LSP flag, provider caps, MCP catalog + exposure digest,
permission version, search-session identity, deferral config, contextual revision, advisor
mode/availability/tuning, causal frontier mode, profile/execution filters, search-backend
flags, `ToolRegistry::revision()`, `has_functional_spawner`), with `AdvisorMode::Promote`
and `CausalFrontierMode::Active` always rebuilding; deterministic `ToolSearchSession`
capacity retention with `last_dropped_active`/`last_dropped_pending` diagnostics; a
`ToolRegistry::revision()` bumped by native registry mutations and included in identity;
the missing §10 tests/MCP reconnect coverage, corrected `agent_loop`/`config_provider`
commands, baseline-failure notes and exact closure path
`plans/closure/harness-token-efficiency-and-latency-corrective/007-status.md`. The plan
header is now `Status: ready for handoff`; roadmap §12 and the registry EFF007 row read
`ready`. `ResolvedToolSurface` remains sole authority; ToolBroker, permissions, MCP
exposure, plan mode, ceilings, config schema, protocol and storage are unchanged; EFF004
remains blocked; no code, live qualification or provider call was run by this review.
