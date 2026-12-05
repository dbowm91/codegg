# E002 Captured Selector Receipt

Date: 2026-12-05

## Result

A captured-catalog selector trajectory now exercises OpenCode Go discovery and reasoning-option resolution through the durable provider factory, using the existing test-only capture-origin seam and an ephemeral loopback server. No real provider credential was used and no request left loopback. The durable fixture retains the shared-profile origin and path; the test-only seam substitutes only the origin for loopback. This records the selector evidence; it does not by itself close E002. The TUI unit test could not compile because of unrelated concurrent TUI errors, and the orchestrator-owned status, roadmap, and registry updates remain pending.

## Selector evidence

The checked-in capture is `crates/codegg-core/assets/model-adapters/opencode_go_catalog.json`, sourced from `https://opencode.ai/zen/go/v1/models` and dated 2026-12-04. `tests/agent_loop/opencode_go_connection_trajectory.inc::captured_catalog_discovery_resolves_only_declared_effort_choices` loads that capture and serves its catalog over loopback. It resolves the durable connection with `ProviderConnectionFactory::with_test_capture_base`; the captured request is exactly `GET /zen/go/v1/models HTTP/1.1`, demonstrating that the test redirects only the origin and preserves the shared-profile path.

The trajectory asserts that every discovered selectable model ID is present in the captured response, `deepseek-v4.1-flash` remains selectable, and captured-but-unwired `hy4` is omitted by provider qualification. It resolves the exact `deepseek-v4.1-flash` capability record and checks the offered effort labels equal the declared order `[low, high, max]`. It separately resolves the `deepseek-v4-flash` family adapter and verifies that the family has no capability record and offers no effort option. The family ID is a resolver case, not asserted as an ID in the captured response data.

The provider-local loopback regression `crates/codegg-providers/src/opencode_go.rs::capture_base_reaches_model_discovery_once_at_the_profile_path` also passes and checks model discovery at the profile-owned path.

## Validation

All Cargo tests below used `CARGO_BUILD_JOBS=2`.

| Check | Result |
|---|---|
| `cargo test -p codegg-providers --lib capture_base_reaches_model_discovery_once_at_the_profile_path` | Passed: 1 test |
| `cargo test -p codegg-protocol --lib every_offered_effort_label_is_declared_for_all_axis_combinations` | Passed: 1 test |
| `cargo test -p codegg-core --lib an_opencode_go_model_resolves_the_ladder_the_gateway_publishes` | Passed: 1 test |
| `cargo test -p codegg --test agent_loop -- opencode_go_connection_trajectory::captured_catalog_discovery_resolves_only_declared_effort_choices` | Passed: 1 test |
| `cargo test -p codegg-tui --lib the_level_hint_requires_an_offered_effort_choice` | Blocked before test execution by unrelated compilation errors: `commands/appearance.rs` lacks the `Component` trait import for `handle_key`; `commands/sessions.rs` compares `Vec<CoreRequest>` although `CoreRequest` lacks `PartialEq`; `components/dialogs/mcp.rs` uses `Option<bool>` as `bool`. No out-of-scope files were changed. |
| `python3 scripts/check_test_assertion_quality.py` | Passed |
| `python3 scripts/check_test_duplication.py` | Passed |
| `python3 scripts/check_reasoning_offer_provenance.py` | Passed |
| `python3 scripts/check_reasoning_offer_provenance.py --self-test` | Passed, including rejection of an injected known-label ladder |
| `rustfmt --edition 2021` on the five changed Rust sources | Completed successfully |

`scripts/verify.sh` was not run, per the scoped validation instruction.

## Plan-owner follow-up

The existing `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md` still says the selector receipt cannot be produced and that the factory capture seam has no caller outside `codegg-providers`; this receipt and the cross-crate trajectory supersede those claims. The plan owner should update that status while keeping it conditionally closed until work packages A–D pass, narrow the roadmap D1 wording to the effort axis or preserve explicit disable/budget dispositions, and update the R001 row in `plans/registry.md` to describe the captured discovery seam and evidence. These plan-owned files were not edited in this session.

## Source verification

Verified 2026-12-05 against the checked-in OpenCode Go capture, the provider/protocol/core/TUI test sources, the agent-loop trajectory, the provenance and test-quality guards, and the command outputs listed above. No live provider request was made.