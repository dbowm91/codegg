# Provider Reasoning Metadata Truthfulness R002 — Closure Status

Status: closed — the capture, the generator, the drift check and the coverage test are in the tree, and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Source implementation plan:

- `plans/implementation/provider-reasoning-metadata-truthfulness-corrective/002-records-from-a-captured-catalog.md`

Source subsystem roadmap:

- `plans/subsystems/provider-reasoning-metadata-truthfulness-corrective-addendum.md#7-milestones`

Repository baseline reviewed: `1c40b84cb` (branch `feat/auto-20261128-eff72923`). Nothing is committed.


### Status correction 2026-12-05 — the quick gate is discharged

Old text:
> Status: conditionally closed — the capture, the generator, the drift check and the coverage test are in the tree; the orchestrator's `quick` gate remains outstanding.

New text:
> Status: closed — the capture, the generator, the drift check and the coverage test are in the tree, and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree.

Reason: The orchestrator’s `quick` gate was the closure condition and the orchestrator’s `quick` gate discharges it; the capture, generator, drift check and coverage test were already evidenced below.

## 1. Result

The reasoning records are generated from a captured catalog, not hand-written. `scripts/capture_model_adapters.py` reads the checked-in capture `crates/codegg-core/assets/model-adapters/opencode_go_catalog.json`, renders the two adapters, and fails on drift with `--check`; `--self-test` injects the defect and proves the rejection.

The capture carries its own provenance. Every generated record block names the capture date and the model it came from:

```text
# Source: 2026-12-04 opencode_go_catalog.json#model:deepseek-v4.1-flash/capabilities/reasoning
```

The capture artifact records its own origin — the gateway's published model catalog, `GET https://opencode.ai/zen/go/v1/models`, read 2026-12-04.

## 2. Selectable models and their coverage

A model is selectable when it is a `chat` type in the catalog **and** a reviewed `opencode_go` wire route resolves it. The intersection is 18 ids, and every one of them resolves to an exact record:

```text
deepseek-v4.1-flash   deepseek-v4-pro      gpt-6-luna          gpt-5.6-luna
muse-spark-1.3-contributor                 muse-spark-1.2-contributor
grok-4.7            glm-5.3              glm-5.3-flash       kimi-k3
hy3                 hy4-preview          mimo-v2.6-flash      mimo-v2.6-pro
minimax-m3           qwen3.8-max         qwen3.7-plus       qwen3.8-flash
```

The exact records live in `crates/codegg-core/assets/model-adapters/opencode_go.toml` and `opencode_go_deepseek.toml`. A model id that is in neither exact list and matches no reviewed route is **not** selectable, so it needs no record. The stale `kimi-k2.7-code` id was pruned from the mixed `exact_model` clause when the capture no longer published it.

`crates/codegg-providers/tests/opencode_go_capture.rs` is the capture-profile test: it checks the wire routes and the chat/wire intersection, so a model that becomes selectable without a record fails the suite.

## 3. Acceptance criteria

| # | Criterion | Verdict | Evidence |
|---|---|---|---|
| 1 | The checked-in records are reproducible from the capture. | Met | `python3 scripts/capture_model_adapters.py --check` passes on this tree |
| 2 | `--check` fails on injected drift and passes on the tree. | Met | `python3 scripts/capture_model_adapters.py --self-test` injects the drift and proves the rejection |
| 3 | Every selectable model resolves to an exact or deliberate record. | Met | §2 — 18 selectable ids, 18 exact records |
| 4 | The capture carries a URL and a date. | Met | the capture artifact and every generated record block |
| 5 | `quick` passes. | Not run | `scripts/verify.sh quick` is the orchestrator's gate; it has not been run on this tree |

## 4. Closure evidence

### The capture artifact

`crates/codegg-core/assets/model-adapters/opencode_go_catalog.json`, captured 2026-12-04 from `https://opencode.ai/zen/go/v1/models`.

### The byte-identical regeneration

`python3 scripts/capture_model_adapters.py --check` exits 0 on this tree: the checked-in adapters are what the generator renders from the checked-in capture. The generator validates selectable-model coverage and preserves only current catalog ids when it prunes a stale id from a mixed `exact_model` clause.

### The coverage table

§2 above. The set is computed by the generator and asserted by `crates/codegg-providers/tests/opencode_go_capture.rs`.

### The `--self-test` output

`python3 scripts/capture_model_adapters.py --self-test` passes: the injected drift is rejected.

## 5. Verification

| Check | Result |
|---|---|
| `python3 scripts/capture_model_adapters.py --check` | Pass (exit 0). |
| `python3 scripts/capture_model_adapters.py --self-test` | Pass. |
| `python3 scripts/check_test_ownership.py` | Pass — the new provider test group is registered. |
| `python3 scripts/rust_test_scan.py --validate` | Pass. |
| `cargo test -p codegg-providers --test opencode_go_capture --locked` | Pass (1 test). |
| `cargo test -p codegg-core --locked` | Pass — 1,147 unit tests plus the integration families. |
| `rustfmt --edition 2021 --check crates/codegg-providers/tests/opencode_go_capture.rs` | Pass after one line-wrap fix. |
| `scripts/verify.sh quick` | Not run; reserved for the orchestrator. |

## 6. Rewritten expectation (old and new, verbatim)

The capture-profile test pinned the catalog-supported effort labels. The catalog publishes `"none"` for one model, so the asserted set changed:

```rust
accepted_effort_labels = ["low", "medium", "high", "xhigh", "max"]
```

```rust
accepted_effort_labels = ["none", "low", "medium", "high", "xhigh", "max"]
```

## 7. Handoffs

- `scripts/verify.sh` guard wiring is complete as of R003: `run_guards()` runs `python3 scripts/capture_model_adapters.py --check`, and `scripts/check_reasoning_offer_provenance.py` with both `--self-test` and the plain form. No further insertion is needed.

```bash
echo "==> python3 scripts/capture_model_adapters.py --check"
(cd "$REPO_ROOT" && python3 scripts/capture_model_adapters.py --check)
```

- The comment-budget guard was red for `src/browser/policy.rs` (24 comment lines against the 20-line unlisted-file floor) while this milestone ran. That file belongs to the media line and the orchestrator's final bank.

## Source verification


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The record's own condition — the orchestrator's `quick` gate — is discharged; the old and new paragraphs are quoted verbatim in the correction block above.
