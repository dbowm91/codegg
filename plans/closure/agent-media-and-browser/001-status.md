# Agent media milestone P001 — Closure Status

Status: closed — the §14 selected-model discovery gap is closed and the focused turn-path tests pass, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/agent-media-and-browser/001-model-media-capability.md`

Source subsystem roadmap:

- `plans/subsystems/agent-media-and-browser-roadmap.md` §7 P001

Source decision:

- `plans/adrs/ADR-0082-media-is-a-capability-gated-tool-outcome.md`

Repository baseline reviewed: `1c40b84cb1bfc1a881fc38324830e05c6ec455b9`

Implementation commits or pull requests:

- none — the changes are left uncommitted in the working tree, as instructed.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — the §14 selected-model discovery gap is closed and the focused turn-path tests pass; the orchestrator-owned `scripts/verify.sh quick` gate has not been run.

New text:
> Status: closed — the §14 selected-model discovery gap is closed and the focused turn-path tests pass, and the orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The orchestrator-owned `scripts/verify.sh quick` gate was the closure condition and the orchestrator’s `quick` gate discharges it.

## 1. Requirement-to-evidence matrix

| # | Requirement (plan §13) | Evidence | Result | Notes |
|---|---|---|---|---|
| 1 | No catalog entry, override, or discovery fact resolves to all-`Unknown`; every media kind withholds | `crates/codegg-providers/src/media_capability.rs` — `defaults_are_unknown_and_unknown_withholds`; `src/agent/turn_runtime.rs` — `media_capability_turn_tests::absent_selection_does_not_fabricate_image_support`, `inaccessible_selected_model_fact_withholds_image`; `cargo test --lib agent::turn_runtime` (21 passed) | met | The no-source resolver and absent/inaccessible selected-record cases withhold unless a higher-precedence override or catalog fact establishes support. |
| 2 | An image override of `true` is supported and other axes retain their prior source | `crates/codegg-providers/src/media_capability.rs` — `config_override_wins_per_axis_and_leaves_unspecified_axes_at_catalog_value`; provider library suite passed | met | The test also proves that the override can supersede a catalog fact per axis. |
| 3 | The provider's longest matching model prefix beats a shorter prefix | `crates/codegg-providers/src/media_capability.rs` — `longest_matching_model_prefix_wins_within_provider_scope`; provider library suite passed | met | Exact-provider preference is separately covered by `exact_provider_catalog_entry_beats_any_provider_entry`. |
| 4 | Discovery `true` supports image only; discovery `false` remains `Unknown` | `crates/codegg-providers/src/media_capability.rs` — `discovery_contributes_only_a_positive_image_fact` and `model_info_discovery_exposes_true_but_not_false_as_a_fact`; `src/agent/turn_runtime.rs` — `media_capability_turn_tests::positive_selected_model_fact_reaches_turn_resolver`; `src/core/daemon_turns.rs` — `the_persisted_selection_reaches_a_direct_turn_submit` | met | The selected DTO's positive fact reaches `TurnRunInput`; the turn resolver accepts only its positive image discovery fact. No provider catalog query was added. |
| 5 | The resolved record is on the request sent by the agent, reachable at `wire_policy` | `src/agent/turn_runtime.rs` — `media_capability_turn_tests::resolved_media_capability_is_carried_on_the_request_wire_policy`; `cargo test --lib agent::turn_runtime` (21 passed) | met | The test now builds a `ChatRequest` and reads each axis from `request.context.wire_policy.media`, not only from a standalone context. The production `ChatRequest` uses the same context field. |
| 6 | Every built-in provider family has a catalog record, and adding a family without an entry fails coverage | `crates/codegg-providers/src/media_capability.rs` — `every_registered_provider_has_a_catalog_record_and_unreviewed_axes_stay_unknown`; provider suite passed | met | The deliberate defect probe and its exact rejection are recorded in §3. The registry list was restored and the normal suite passed afterward. |
| 7 | `codegg validate` accepts the annotated example | `cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc` — exited 0 | met | The additive key is also covered by the config parse test. |

## 2. Production implementation evidence

- `crates/codegg-providers/src/media_capability.rs` — `MediaKind`, `MediaSupport`, `MediaCapabilities`, `CATALOG` and the single `resolve` precedence function.
- `crates/codegg-providers/src/provider_core.rs` — `ProviderWirePolicy.media` and `ModelInfo::image_discovery`.
- `crates/codegg-config/src/schema.rs` — `ModelCapabilitiesConfig` and `ModelConfig.capabilities`.
- `src/agent/turn_runtime.rs` — `TurnRunInput.selected_model_info` carries the selection record; `DefaultTurnRuntime::run_turn` passes it to `assign_turn_media_capabilities`, which assigns the resolved record to the turn `ProviderWirePolicy`.
- `src/core/daemon_turns.rs` — `turn_input` maps the already-returned `SessionSelectionDto::Selected.model` into `ModelInfo`; it does not call `Provider::models()`.

Resolution order is explicit model override → most-specific matching provider/model catalog fact → positive image-discovery fact → `Unknown`. Each axis is resolved independently. An absent fact is `Unknown`; `Unknown` and `Unsupported` both withhold. A discovered `false` contributes no fact.

## 3. Catalog coverage measured against the current built-in registry

`builtin_registration_order()` in `crates/codegg-providers/src/provider_core.rs` is the measured built-in set. Each listed family has at least one provider-scoped entry in `CATALOG`. A fallback entry means only that the family is represented; it is not a support claim.

| Built-in provider family | Catalog entry | Reviewed model-specific facts |
|---|---|---|
| `anthropic` | present | Claude 3/4 prefixes: image `Supported`; audio, video, document `Unknown` |
| `openai` | present | `gpt-4o` prefix: image `Supported`; `text-davinci-` and `text-embedding-`: all axes `Unsupported`; other axes/models retain their recorded fallback |
| `google` | present | Gemini 1.5, 2, and 3 prefixes: image `Supported`; audio, video, document `Unknown` |
| `openrouter` | present | all axes `Unknown` |
| `opencode_zen` | present | all axes `Unknown` |
| `mistral` | present | all axes `Unknown` |
| `groq` | present | all axes `Unknown` |
| `deepinfra` | present | all axes `Unknown` |
| `cerebras` | present | all axes `Unknown` |
| `cohere` | present | all axes `Unknown` |
| `together` | present | all axes `Unknown` |
| `perplexity` | present | all axes `Unknown` |
| `xai` | present | all axes `Unknown` |
| `venice` | present | all axes `Unknown` |
| `minimax` | present | all axes `Unknown` |
| `opencode_go` | present | all axes `Unknown` |
| `generalcompute` | present | all axes `Unknown` |

The catalog also has entries outside the current built-in registration order: `bedrock` (Claude 3/4 image prefixes supported; other axes unknown), and `azure`, `eggpool` and `custom` (all axes unknown). No catalog entry claims audio or video support. Document remains unknown except for explicit configuration.

Coverage defect probe: temporarily appended `"media_coverage_probe"` to the returned `builtin_registration_order()` slice, without adding a catalog entry. Ran:

`cargo test -p codegg-providers --lib media_capability::tests::every_registered_provider_has_a_catalog_record_and_unreviewed_axes_stay_unknown -- --exact`

The injected test exited 101 as expected. Rejection output, verbatim:

> missing media catalog record for built-in provider media_coverage_probe

The injected registry entry was reverted; the normal coverage test passed in the subsequent provider suite.

## 4. §14 stop condition — selected-model discovery gap (closed)

Historical finding recorded before this change (2026-12-04; retained verbatim):

> The plan's stop condition applies: “the selected model's discovery fact is not reachable on the turn path — do not call `models()`; record the gap and the field that would be needed”. `TurnRunInput` in `src/agent/turn_runtime.rs` carries a provider/model string but no selected `ModelInfo`. The runtime therefore passes no discovery overlay to `assign_turn_media_capabilities`. The field needed to make the fact available is `TurnRunInput.selected_model_info: Option<crate::provider::ModelInfo>` (or an equivalent selection-record field with that type). No `Provider::models()` call was added.
>
> This gap leaves the discovery halves of criteria 1 and 4 partially met. Criterion 1's pure resolver case with an explicit absent fact is met by `defaults_are_unknown_and_unknown_withholds`, but the turn path cannot establish whether the selection record is absent or whether its fact is merely inaccessible. Criterion 4's mapping and precedence are tested directly through `ModelInfo::image_discovery` and `resolve`, but a positive selected-model fact cannot be supplied by the live turn path. Criteria 2, 3, 5, 6 and 7 are met as evidenced above.

Updated evidence (2026-12-04):

> `TurnRunInput.selected_model_info: Option<crate::provider::ModelInfo>` is populated in `src/core/daemon_turns.rs` from the already-returned `SessionSelectionDto::Selected.model`; the selected DTO's `supports_vision` fact is mapped into `ModelInfo`. A missing or unavailable selected DTO leaves the field `None`. `DefaultTurnRuntime::run_turn` passes the optional record to `assign_turn_media_capabilities`, which uses `ModelInfo::image_discovery` and the existing `resolve` function. No `Provider::models()` call or catalog round-trip was added.
>
> The turn resolver tests prove that a positive selected-model fact resolves image as `Supported`, `None` does not fabricate support, and a present record with `supports_vision == false` resolves to `Unknown` when no higher-precedence source establishes support. `src/core/daemon_turns.rs` — `the_persisted_selection_reaches_a_direct_turn_submit` verifies the positive selection DTO reaches `TurnRunInput`. Criteria 1 and 4 are now met; criteria 2, 3, 5, 6 and 7 remain met as evidenced above.

## 5. Compatibility and migration

No migration or protocol DTO change was added. The older-build question in §9 is answered **yes**: an older model schema ignores the additive `capabilities` key. Evidence: `crates/codegg-config/src/schema.rs` — `older_model_schema_ignores_the_additive_capabilities_field`, run directly with `cargo test -p codegg-config older_model_schema_ignores_the_additive_capabilities_field`; 1 passed. The legacy test schema contains the prior `name` and `variants` fields and accepts the example's additional key.

## 6. Focused verification

| Command | Result |
|---|---|
| `cargo test -p codegg-providers --lib media_capability` | pass — 8 passed |
| `cargo test -p codegg-providers` | pass — 346 passed; doc-tests pass (0 tests) |
| `cargo test -p codegg-config` | pass — 148 passed; doc-tests pass (0 tests) |
| `cargo test -p codegg-config older_model_schema_ignores_the_additive_capabilities_field` | pass — 1 passed |
| `cargo test --lib agent::turn_runtime` | pass — 21 passed, including positive, absent, and inaccessible selected-model fact cases |
| `cargo test --lib core::daemon_turns::tests::the_persisted_selection_reaches_a_direct_turn_submit` | pass — 1 passed; the selected DTO's positive vision fact reaches the turn input |
| `cargo run --quiet --bin codegg -- validate --config codegg.example.jsonc` | pass — exit 0 |
| `python3 scripts/rust_test_scan.py --validate` | pass — all checks pass |
| `rustfmt --edition 2021 --config skip_children=true --check src/agent/turn_runtime.rs src/core/daemon_turns.rs` | pass |
| `python3 scripts/check_comment_budget.py` | exit 1 on unrelated R4 findings in `src/server/scope.rs` and `crates/codegg-tui/tests/tui_render/session_panel_sections.inc`; no finding for `src/agent/turn_runtime.rs` |
| `scripts/verify.sh quick` | not run — orchestrator-owned |
| `scripts/verify.sh scoped` | not run — orchestrator-owned |

## 7. Documentation and roadmap disposition

- `architecture/provider.md` — records the typed media capability contract, precedence, and withheld behavior.
- `docs/providers.md` — documents the model-level `capabilities` override and three-state semantics.
- `codegg.example.jsonc` — contains an annotated override.
- `docs/tools.md` — unchanged; this milestone adds no tool.

The P001 selected-model discovery stop condition is closed. P002/P003 behavior, protocol DTOs, and provider encoders remain untouched.

## 8. Source verification

Verified the implementation plan §§9, 13–15, the current `builtin_registration_order()` and `CATALOG`, selected-model DTO-to-turn wiring, the named resolver and daemon tests, and the focused command results on 2026-12-04.


## Source verification


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above. 
