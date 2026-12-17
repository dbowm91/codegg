# Harness Usability and Provider Resilience Milestone 027 — Text inspection noise and config preflight YAML result

Status: closed

Closure record: `plans/closure/harness-usability-and-provider-resilience/027-status.md`
Repository baseline: `fb9b29a60`
Source roadmap: `plans/subsystems/harness-usability-and-provider-resilience-roadmap.md#7-milestones`
Long-term requirements: `plans/000-long-term-specification.md#26-reliability-and-recovery`
Applicable ADRs: `plans/adrs/ADR-0095-provider-inference-idle-bounds-and-preoutput-retries.md`, `plans/adrs/ADR-0096-subagent-autonomy-opt-in-wall-clock-and-orchestrator-control.md`
Original plan: `plans/implementation/harness-usability-and-provider-resilience/009-live-acceptance-and-agentfindings.md`
Primary class: capability

## 1. Objective

Treat single-character ASCII confusables as informational noise on plain ASCII input for `text_inspect` too, and return `config_preflight` YAML refusals as a normal structured result instead of a tool-level error.

## 2. Why this corrective is ready

WP C iteration 4 recorded `text_inspect` reporting five `CONFUSABLE_CHAR` findings for ASCII `0`/`1` in literal `\u200B`/`\u0301` text and `text_security_inspect` duplicating kinds; `config_preflight` on YAML returned `Error: tool execution failed:` even though `verdict: unsupported_format` existed.

## 3. Current implementation evidence

- `src/tool/deterministic.rs::apply_text_security_noise_filter` applies only to `text_security_inspect` and `identifier_inspect`, not `text_inspect`.
- `config_yaml_unsupported_result` sets `success: false`; `to_structured_result` turns that into a terminal Error value the surface renders as `tool execution failed`.
- `looks_like_yaml_config_input` and the `unsupported_format` verdict are already in place.

## 4. Invariants that must not regress

- Actionable secret, instruction-phrase, mixed-script and invisible-character findings keep their verdicts.
- YAML is still `valid: false`, `verdict: unsupported_format`, `machine_code: CONFIG_UNSUPPORTED_YAML`.

## 5. Scope

In: noise filter application to `text_inspect`; suppression of single-char ASCII confusables on ASCII-only input; `success: true` plus `ok: true` output for the YAML refusal.
Out: changing eggsact validator logic, declarative non-ASCII confusable detection.

## 6. Required production changes

- `src/tool/deterministic.rs`: pass the input text to the noise filter; apply it for `text_inspect`; drop/dedupe single-char ASCII confusable findings when the input is ASCII-only; change `config_yaml_unsupported_result` `success` to `true` and its output `ok: true`.
- Update the affected unit tests.

## 7. Ordered work packages

1. Extend the filter input and apply it to `text_inspect`.
2. Suppress ASCII-only single-char confusable noise and dedupe cross-slot findings; keep the allow verdict.
3. Make the YAML refusal a successful structured call with `valid: false` and update tests.

## 8. Failure, cancellation, restart, contention semantics

No state or process semantics; deterministic pure transforms only.

## 9. Compatibility and migration

Earlier `ok: false` text on YAML becomes `ok: true` with `valid: false`; callers reading `valid`/`verdict` see the same classification.

## 10. Required tests

`text_inspect` ASCII prose/literal escape case; security duplication case; YAML structured result test.

## 11. Required verification commands

```bash
cargo test -p codegg --lib tool::deterministic
```

## 12. Documentation updates

`architecture/tool.md` and `architecture/tool_programs.md` dated verification entries; tool descriptions if needed.

## 13. Acceptance criteria

`text_inspect` on plain ASCII prose reports no confusable findings and verdict allow; a genuine mixed-script/invisible-character input still reports actionably; `config_preflight` on YAML returns structured `valid:false/verdict:unsupported_format` without a tool execution error.

## 14. Stop conditions

Report if suppressing ASCII confusables hides a real mixed-script finding or if `success: true` breaks contract output validation.

## 15. Closure evidence required

Focused deterministic tests and the clean iteration-5 receipt.

## 16. Handoff notes

Keep the filter in `deterministic.rs`; do not weaken eggsact validators.
