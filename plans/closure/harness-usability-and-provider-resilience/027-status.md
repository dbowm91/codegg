# Harness Usability and Provider Resilience Milestone 027 — Closure Status

Status: closed 2026-12-17

Source implementation plan:

- `plans/implementation/harness-usability-and-provider-resilience/027-text-inspection-noise-and-config-preflight-yaml-result.md`

Source subsystem roadmap:

- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`

Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`. Repository baseline reviewed: `fb9b29a60`. Implementation commit: `2641db10c` (M024–M032). Live acceptance: WP C iteration 5 receipt `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/iteration-5/` at clean `2641db10c`; iteration 5 ended on a terminal provider `stream_interrupted` error after 260 ledger rows and wrote no `agentfindings.md`, so focused tests and observed run artifacts are the evidence source.

## 1. Executive finding

Milestone 027 is closed. `text_inspect` now applies the deterministic noise filter, drops single-character ASCII confusable findings on ASCII-only input, and emits an allow envelope when no actionable structured finding remains; genuine mixed-script or invisible-character findings are preserved. `config_yaml_unsupported_result` now returns `success: true` with `ok: true`, `valid: false`, `verdict: unsupported_format` and `machine_code: CONFIG_UNSUPPORTED_YAML`, so the YAML refusal is a normal structured result instead of a tool-level error. Focused `tool::deterministic` tests passed (23); the iteration-5 run did not re-run the YAML preflight probe, so this rests on focused tests.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| `text_inspect` applies noise filtering | `apply_deterministic_noise_filter` called from both execute paths; `text_inspect_ascii_only_drops_single_char_confusable_noise` | pass | Focused tests |
| ASCII-only single-char confusables are suppressed | `drop_confusable_findings` gated on ASCII-only input; allow verdict when no actionable finding | pass | Focused tests |
| Genuine findings keep verdicts | `text_inspect_ascii_only_keeps_actionable_findings` and existing security/identifier tests | pass | Focused tests |
| YAML preflight is structured | `config_yaml_unsupported_result` returns `success: true`, output `ok: true`, `valid: false`, `verdict: unsupported_format`; `yaml_config_is_unsupported_not_json` | pass | Focused tests |

## 3. Production implementation evidence

- `src/tool/deterministic.rs`: added `apply_deterministic_noise_filter(result, codegg_name, input)` used by `execute` and `execute_structured`; `text_inspect` applies it, drops ASCII-only single-character confusables and decides allow from structured findings via `has_actionable_structured_finding`; `config_yaml_unsupported_result` returns `success: true` with `ok: true`.
- Unit tests added/updated: `text_inspect_ascii_only_drops_single_char_confusable_noise`, `text_inspect_ascii_only_keeps_actionable_findings`, `yaml_config_is_unsupported_not_json`.

## 4. Verification executed

```bash
cargo test -p codegg --lib tool::deterministic   # 23 passed
scripts/verify.sh quick                          # passed
```

Iteration-5 artifacts did not record a YAML `config_preflight` result; the change is covered by focused tests.

## 5. Invariant review

- Actionable secret, instruction-phrase, mixed-script and invisible-character findings keep their verdicts.
- YAML still reports `valid: false`, `verdict: unsupported_format`, `machine_code: CONFIG_UNSUPPORTED_YAML`.
- eggsact validator logic and declarative non-ASCII confusable detection are unchanged.

## 6. Failure and recovery review

Deterministic pure transforms only; no state or process semantics changed. A non-ASCII input never drops confusable findings, and an input with structured actionable findings never flips to allow.

## 7. Migration and compatibility review

Earlier `ok: false` text on YAML becomes `ok: true` with `valid: false`; callers reading `valid`/`verdict` see the same classification.

## 8. Security review

The ASCII-only gate is deliberately narrow so real mixed-script and invisible-character findings remain reportable; no validator is weakened.

## 9. Documentation and operations

- `architecture/tool.md` and `architecture/tool_programs.md` carry dated 2026-12-17 verification notes naming the noise filter, ASCII-only confusable drop and structured YAML refusal.

## 10. Unresolved findings

| Finding | Severity | Disposition |
|---|---|---|
| YAML preflight not re-probed in iteration 5 before the provider failure | low | Focused tests cover; no iteration remains under the five-run cap |
| Cross-milestone deferred iteration-4 P2/P3 findings | low–medium | Listed in `009-status.md` §10 |

## 11. Roadmap disposition

Milestone 027 is closed and the roadmap row is marked closed. Plan 009 closes with a documented 5-iteration stop in `plans/closure/harness-usability-and-provider-resilience/009-status.md`; deferred iteration-4 P2/P3 items are listed there in §10.

## 12. Registry updates

- `plans/registry.md`: milestone row 027 marked closed with this closure record; subsystem row and changelog updated 2026-12-17.
- `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md`: row 027 marked closed and a dated verification entry appended.

## Source verification

Verified 2026-12-17 against `2641db10c` (implementation and focused tests) and the WP C iteration-5/iteration-4 receipts under `/Users/davidbowman/projects/screenshots/workorder2/receipts/009-live-acceptance/wp-c-agentfindings/`.
