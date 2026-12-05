# Provider Reasoning Metadata Truthfulness R003 — Decision Record

Status: closed — the decision is recorded, the guard is wired into the quick gate, and the protected documentation updates are applied. The orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/provider-reasoning-metadata-truthfulness-corrective/003-the-guard-that-cannot-silently-revert.md`

Source subsystem roadmap:

- `plans/subsystems/provider-reasoning-metadata-truthfulness-corrective-addendum.md#7-milestones`

Repository baseline reviewed: `1c40b84cb`

This record captures the D1 decision and the guard that protects it. The outstanding condition on closure is the orchestrator-owned `scripts/verify.sh quick` gate, which has not been run on this tree.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — the decision is recorded, the guard is wired into the quick gate, and the protected documentation updates are applied; only the orchestrator-owned `scripts/verify.sh quick` gate remains outstanding

New text:
> Status: closed — the decision is recorded, the guard is wired into the quick gate, and the protected documentation updates are applied. The orchestrator-owned `scripts/verify.sh quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The orchestrator-owned `scripts/verify.sh quick` gate was the only outstanding condition and the orchestrator’s `quick` gate discharges it.

## Decision D1

Offer a reasoning-effort label only when the selected model's capability record declares that label. An absent or unestablished effort axis offers no effort labels; `Inherit` still leaves the model's own default in effect. The known-label list is a convenience vocabulary, not a model capability source.

This preserves the provider's published labels instead of guessing a shared ladder. It also preserves ordinary call admission: lack of a capability contract does not prove the model refuses a request. When a selected effort label has no declared effort set, the selection is dropped with a notice instead of being forwarded as an unsupported guess.

## R001 dispositions recorded

| Capability status | Shipped disposition | Reason |
|---|---|---|
| `unknown` | `Allow`, except an effort selection without a declared effort axis is `WarnDrop` | No contract is not evidence of unsupported, so ordinary turns proceed. An effort label without a record-backed accepted set is not offered or forwarded; dropping that selection preserves the call and the model default. |
| `unsupported` | `WarnDrop` | The record declares that dimension unavailable. Drop it with a notice rather than refusing a model call that can proceed without the preference. |
| `mixed` | `WarnDrop` | Preserve the kernel disposition; do not guess which variant accepts the selection, and do not refuse the ordinary call. |

The R003 guard protects two facts without reimplementing D1 in Python: every declared effort-label record in the captured OpenCode Go assets has a dated source reference, and the Rust test for the unestablished-axis offer rule remains present and active.

## R003 linkage (resolved 2026-12-04)

The static guard is wired into `scripts/verify.sh` in `run_guards()`, which runs
`scripts/check_reasoning_offer_provenance.py --self-test` and then
`scripts/check_reasoning_offer_provenance.py`. `scripts/capture_model_adapters.py --check`
runs in the same gate, so the generated OpenCode Go records cannot drift from the
captured catalog.

Measured on 2026-12-04:

| Command | Exit | Output |
|---|---|---|
| `python3 scripts/check_reasoning_offer_provenance.py --self-test` | 0 | `PASS: an undated effort-label record is rejected`, `PASS: removing the offer-rule test is rejected`, `PASS: real tree satisfies both guarded evidence links`, `all checks pass` |
| `python3 scripts/check_reasoning_offer_provenance.py` | 0 | `all checks pass` |
| `python3 scripts/capture_model_adapters.py --check` | 0 | `capture and OpenCode Go reasoning records are current` |

The protected documentation updates from `plans/.doc-patches/R003.md` are applied:
`architecture/provider.md` names the guard in the reasoning-offer rule,
`architecture/model-adapters.md` names both scripts in the generated-record section,
`docs/providers.md` states the offer rule under "Reasoning effort choices", and
`plans/adrs/ADR-0050-per-model-reasoning-capability-authority.md` carries the
supersession pointer under `## Supersession`.

The remaining condition on this record is the orchestrator-owned
`scripts/verify.sh quick` gate, which is reserved for the orchestrator and has not
been run for this wave.

## Source verification

2026-12-04 — re-verified the guard wiring in `scripts/verify.sh` `run_guards()` and
ran the three guard commands it wires: `python3 scripts/check_reasoning_offer_provenance.py --self-test`
(exit 0, three PASS lines and "all checks pass"),
`python3 scripts/check_reasoning_offer_provenance.py` (exit 0, "all checks pass"), and
`python3 scripts/capture_model_adapters.py --check` (exit 0, "capture and OpenCode Go
reasoning records are current"). Re-read the applied prose in `architecture/provider.md`,
`architecture/model-adapters.md`, `docs/providers.md` and
`plans/adrs/ADR-0050-per-model-reasoning-capability-authority.md`.
The guard remains unrun as part of the full `scripts/verify.sh quick` gate, which is
orchestrator-owned.

2026-12-04 — checked D1 in `plans/implementation/provider-reasoning-metadata-truthfulness-corrective/001-the-declaration-is-the-offer.md`; `reasoning_options` and `an_unestablished_effort_axis_offers_no_effort_labels` in `crates/codegg-protocol/src/provider.rs`; `evaluate_reasoning_selection` and `local_admission_policy` in `crates/codegg-core/src/model_profile/capability.rs`; the disposition rationale in `plans/closure/provider-reasoning-admission-corrective/001-status.md`; generated source entries in `crates/codegg-core/assets/model-adapters/opencode_go.toml` and `crates/codegg-core/assets/model-adapters/opencode_go_deepseek.toml`; and `render_record` in `scripts/capture_model_adapters.py`.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above.
