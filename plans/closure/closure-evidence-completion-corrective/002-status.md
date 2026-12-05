# Closure Evidence Completion E002 — Provider Selector Receipt and Guard Closure Status

Status: closed — R001's live-selector condition is discharged by a loopback trajectory over the checked-in captured catalog, the guard rejects a reinstated known-label ladder, and the picker's effort hint now follows an offered effort choice rather than the presence of any option.

Source implementation plan: `plans/implementation/closure-evidence-completion-corrective/002-provider-selector-receipt-and-guard.md`
Source subsystem roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`). The work is uncommitted worktree state.

## 1. Result

R001's outstanding evidence was a selector receipt that could not be produced without a provider credential. It is now produced without one, because the test-only capture seam reaches model discovery:

`crates/codegg-providers/src/opencode_go.rs::OpenCodeGoProvider::with_capture_base` rebuilds the discovery provider from the shared profile after applying the capture base, so the base reaches `models()` instead of only the chat surface. The trajectory then exercises the real chain: discovery over loopback, the checked-in capture as the response, record resolution, and `crates/codegg-protocol/src/provider.rs::reasoning_options`. It asserts the declared effort order `[low, high, max]` for `deepseek-v4.1-flash`, no effort choice for a declares-nothing family match, and omission of a captured-but-unwired model id.

The offer path is now guarded twice: `scripts/check_reasoning_offer_provenance.py` rejects the known-label constant inside the offer arm, and the property test proves every offered effort label is declared for every axis combination.

## 2. Acceptance criteria

| Criterion | Result | Evidence |
|---|---|---|
| 1. A loopback test exercises `models` → record resolution → `reasoning_options` and asserts declared labels in order, no effort choice for a declares-nothing model, and omission of an unwired model | Met | `tests/agent_loop/opencode_go_connection_trajectory.inc::captured_catalog_discovery_resolves_only_declared_effort_choices` |
| 2. The capture base reaches discovery and the production origin is never contacted in the test | Met | The captured request is `GET /zen/go/v1/models` on the loopback origin; `capture_base_reaches_model_discovery_once_at_the_profile_path` asserts one request at the profile-owned path |
| 3. The guard rejects an injected `KNOWN_REASONING_EFFORT_LABELS` offer and its `--self-test` passes | Met | `scripts/check_reasoning_offer_provenance.py` exit 0; `--self-test` rejects an undated record, a removed test and an injected known-label ladder |
| 4. The property test proves every offered effort label is declared | Met | `crates/codegg-protocol/src/provider.rs::every_offered_effort_label_is_declared_for_all_axis_combinations` |
| 5. `has_effort_choice` is false when no effort option exists, and the dialog's hint follows it | Met | `crates/codegg-tui/src/components/dialogs/model.rs::ModelDialog::has_effort_choice` is true only for a `ReasoningMode::Effort(_)` option; both hint arms call it; `the_level_hint_requires_an_offered_effort_choice` covers the absent, declared and supported-without-labels cases |
| 6. R001's record no longer claims the seam has no outer-crate caller or that the evidence is impossible here | Met | `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md` carries a dated correction block and a `closed` status; §5 quotes both paragraphs |
| 7. The focused suites and the two guards exit 0 | Met | §3 |

## 3. Commands and results

All Cargo commands used `CARGO_BUILD_JOBS=2` and `--locked`, and were run by the orchestrator on this tree.

| Command | Result |
|---|---|
| `cargo test -p codegg --test agent_loop -- captured_catalog_discovery_resolves_only_declared_effort_choices` | exit 0; the named test passed |
| `cargo test -p codegg-providers --lib capture_base_reaches_model_discovery_once_at_the_profile_path` | exit 0; the named test passed |
| `cargo test -p codegg-protocol --lib every_offered_effort_label_is_declared_for_all_axis_combinations` | exit 0; the named test passed |
| `cargo test -p codegg-tui --lib the_level_hint_requires_an_offered_effort_choice` | exit 0; the named test passed |
| `python3 scripts/check_reasoning_offer_provenance.py` | exit 0, `all checks pass` |
| `python3 scripts/check_reasoning_offer_provenance.py --self-test` | exit 0; all three injected defects rejected |

The receipt this milestone produced is `plans/closure/provider-reasoning-metadata-truthfulness-corrective/receipts/20261205-e002-selector-receipt.md`. Its table records the same commands; the TUI row it marks blocked was a concurrent, unrelated compile failure in three other files, and the test passes on the final tree.

No live provider request was made and no credential was used. The captured catalog is `crates/codegg-core/assets/model-adapters/opencode_go_catalog.json`, sourced from `https://opencode.ai/zen/go/v1/models` and dated 2026-12-04.

## 4. The guard's rejection

`scripts/check_reasoning_offer_provenance.py` now parses the `reasoning_options` arms, rejects `KNOWN_REASONING_EFFORT_LABELS` in the offer arm, requires the offer to map `accepted_effort_labels` directly, and requires the property test to exist. Its `--self-test` injects three defects — an undated record, a removed test, and a known-label ladder in the offer arm — and each is rejected. Before this milestone the guard accepted a reinstated ladder as long as the named regression test was present.

## 5. R001 status reconciliation

Old text, quoted from `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md`:

> Status: conditionally closed — the offer, the encode refusal and the policy change are in the tree with their rewritten tests, and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The live selector receipt remains outstanding and cannot be produced in this environment: `crates/codegg-providers/src/opencode_go.rs::models` calls the live `discovery.models().await` endpoint, and the only loopback seam, `crates/codegg-providers/src/connection.rs::ProviderConnectionFactory::with_test_capture_base`, has no caller outside the `codegg-providers` crate.

New text, quoted from the record's first `Status:` line:

> Status: closed — the captured-catalog selector trajectory `tests/agent_loop/opencode_go_connection_trajectory.inc::captured_catalog_discovery_resolves_only_declared_effort_choices` over `ProviderConnectionFactory::with_test_capture_base` discharges the outstanding live-selector condition, and no live provider request was made.

Its dated correction block quotes the old and the new paragraph verbatim. The claim that the seam has no outer-crate caller was false: `tests/agent_loop/opencode_go_connection_trajectory.inc` calls it through `ProviderConnectionFactory::with_test_capture_base`.

`plans/registry.md`'s R001 row carries the same correction: `closed`, with the captured-catalog trajectory named and the D1 sentence narrowed to the effort axis.

## 6. Residuals this record does not claim

- **No live endpoint was contacted.** The receipt proves the real discovery → record → offer chain over a captured response, not a live provider's current catalog. A live selector run remains possible where a credential exists and is not required by R001 any more.
- **`ReasoningMode::cycle` has no production caller.** `crates/codegg-protocol/src/core.rs::ReasoningMode::cycle` advances through the known labels and is now reachable only from its own tests. It is public protocol surface, so removing it is a contract change this milestone did not make; the offer is guarded regardless, because the guard rejects the constant in the offer arm.
- **The effort-only D1 wording.** An unestablished effort dimension offers nothing; an unestablished budget dimension is still allowed and forwarded, and `Inherit` and `Off` remain available in both cases. The addendum's D1 paragraph states this narrowing.

## Source verification

Verified 2026-12-05 against `crates/codegg-providers/src/opencode_go.rs::with_capture_base`, `crates/codegg-protocol/src/provider.rs::reasoning_options` and its property test, `crates/codegg-tui/src/components/dialogs/model.rs::has_effort_choice` and its hint arms, `tests/agent_loop/opencode_go_connection_trajectory.inc`, `scripts/check_reasoning_offer_provenance.py` and its `--self-test`, and the receipt named in §3. The command results in §3 are the orchestrator's own runs on this tree, not quoted from a worker.
