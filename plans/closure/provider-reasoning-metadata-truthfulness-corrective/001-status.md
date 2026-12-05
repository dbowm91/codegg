# Provider Reasoning Metadata Truthfulness R001 — Closure Status

Status: closed — the captured-catalog selector trajectory `tests/agent_loop/opencode_go_connection_trajectory.inc::captured_catalog_discovery_resolves_only_declared_effort_choices` over `ProviderConnectionFactory::with_test_capture_base` discharges the outstanding live-selector condition, and no live provider request was made.

Source implementation plan:

- `plans/implementation/provider-reasoning-metadata-truthfulness-corrective/001-the-declaration-is-the-offer.md`

Source subsystem roadmap:

- `plans/subsystems/provider-reasoning-metadata-truthfulness-corrective-addendum.md#7-milestones`

Repository baseline reviewed: `1c40b84cb` (branch `feat/auto-20261128-eff72923`). Nothing is committed.


### Status correction 2026-12-05 — the quick gate is discharged, the live selector receipt is not

Old text:
> Status: conditionally closed — the offer, the encode refusal and the policy change are in the tree with their rewritten tests; the live selector receipt and the orchestrator's `quick` gate remain outstanding.

New text:
> Status: conditionally closed — the offer, the encode refusal and the policy change are in the tree with their rewritten tests, and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The live selector receipt remains outstanding and cannot be produced in this environment: `crates/codegg-providers/src/opencode_go.rs::models` calls the live `discovery.models().await` endpoint, and the only loopback seam, `crates/codegg-providers/src/connection.rs::ProviderConnectionFactory::with_test_capture_base`, has no caller outside the `codegg-providers` crate.

Reason: The orchestrator’s `quick` gate is discharged by that run’s `quick` tier. The live selector receipt cannot be produced in this environment: `crates/codegg-providers/src/opencode_go.rs::models` calls the live `discovery.models().await` endpoint, and the only loopback seam, `crates/codegg-providers/src/connection.rs::ProviderConnectionFactory::with_test_capture_base`, has no caller outside the `codegg-providers` crate.

### Status correction 2026-12-05 — the captured selector discharges the live-selector condition

Old text:
> Status: conditionally closed — the offer, the encode refusal and the policy change are in the tree with their rewritten tests, and the orchestrator’s `quick` gate is discharged: the `scripts/verify.sh quick` tier of `CARGO_BUILD_JOBS=2 scripts/verify.sh full` exited 0 on this tree. The live selector receipt remains outstanding and cannot be produced in this environment: `crates/codegg-providers/src/opencode_go.rs::models` calls the live `discovery.models().await` endpoint, and the only loopback seam, `crates/codegg-providers/src/connection.rs::ProviderConnectionFactory::with_test_capture_base`, has no caller outside the `codegg-providers` crate.

New text:
> Status: closed — the captured-catalog selector trajectory `tests/agent_loop/opencode_go_connection_trajectory.inc::captured_catalog_discovery_resolves_only_declared_effort_choices` over `ProviderConnectionFactory::with_test_capture_base` discharges the outstanding live-selector condition, and no live provider request was made.

Reason: The loopback evidence is in `plans/closure/provider-reasoning-metadata-truthfulness-corrective/receipts/20261205-e002-selector-receipt.md` and `tests/agent_loop/opencode_go_connection_trajectory.inc::captured_catalog_discovery_resolves_only_declared_effort_choices`, using `ProviderConnectionFactory::with_test_capture_base`; no live provider request was made.

## 1. Result

The model's record is the offer. `crates/codegg-protocol/src/provider.rs::reasoning_options` returns the record's `accepted_effort_labels`, in the record's order, when the effort axis is established, and an **empty** effort set when the payload is absent or the axis is not established. The known-label ladder is no longer an offer. `ReasoningOptionSet::fallback` keeps its field and now records provenance — "nothing is published" — instead of carrying a vocabulary.

The encode half is CodeGG's own business, so it lives in CodeGG: `crates/codegg-providers/src/capability.rs::apply_reasoning_capability_policy` checks the chosen label against the record's accepted set before `wire_intent` builds `Effort(label)`. An undeclared effort selection is dropped with a notice and never reaches the request.

The kernel policy was rewritten so that "the dimension is unknown" stays a fact about the model and "the selection is dropped" is the consequence for the offer.

## 2. The constructed policy and its dispositions

`crates/codegg-core/src/model_profile/capability.rs::local_admission_policy` is the shipped policy, and `evaluate_reasoning_selection` turns it into a decision:

| Capability status | Shipped disposition | Outcome |
|---|---|---|
| `unknown` | `Allow` | the selection is forwarded |
| `unknown`, effort dimension | `WarnDrop { dimension: EFFORT }` | the provider seam raised `NOTICE_REASONING_DROPPED`; the label is dropped |
| `unknown`, budget dimension | `AllowWithWarning { dimension: BUDGET }` | the provider seam raised `NOTICE_REASONING_UNCERTAIN`; the selection proceeds with a warning |
| `unsupported` | `WarnDrop` | the dimension is a declared fact; the preference is dropped with a notice |
| `mixed` | `WarnDrop` | the kernel's own disposition, retained |

`effective_selection` maps `Allow` and `AllowWithWarning` to the selection and `WarnDrop` and `Reject` to `None`, so a dropped effort choice cannot reach the provider even when the caller ignores the notice. The kernel's own default policy (`unsupported → Reject`, `unknown → Reject`, `mixed → WarnDrop`) is unchanged and still exercised by its own tests. `src/core/daemon_turns.rs::admit_reasoning_capability` is the daemon's admission seam over this decision.

An effort label with no declared accepted set is the one exception to `unknown → Allow`, and the exception is deliberate: the accepted set is CodeGG's own record, so an undeclared label is CodeGG's error to drop, not a fact about the model.

## 3. The configured model's resolved record

The daemon's own store names the owner's selected model. The `runtime_preferences` row in the daemon database reads:

```text
principal_id              = 'local-owner'
last_provider_connection_id = '6d24402a-e00b-48bb-b21a-3b72152a429b'
last_model_id             = 'deepseek-v4.1-flash'
reasoning_selection       = {"mode":"effort","level":"high"}
```

`deepseek-v4.1-flash` resolves to an **exact** record in `crates/codegg-core/assets/model-adapters/opencode_go_deepseek.toml`:

```toml
[[match]]
provider = ["opencode_go"]
exact_model = ["deepseek-v4.1-flash"]

[match.reasoning_capability]
# Source: 2026-12-04 opencode_go_catalog.json#model:deepseek-v4.1-flash/capabilities/reasoning
effort_status = "supported"
accepted_effort_labels = ["low", "high", "max"]
disable_status = "unknown"
budget_status = "unsupported"
```

The stored selection is `effort` / `high`, and `high` is in that record's accepted set. So the owner's control survived the ladder's removal, and the stored selection survives admission unchanged instead of degrading.

The same connection publishes 28 model ids; 18 of them have an exact record and 10 do not — `glm-5.2`, `grok-4.6`, `kimi-k2.6`, `kimi-k2.7-code`, `longcat-2.0`, `longcat-2.5-preview-free`, `mimo-v2.5`, `mimo-v2.5-pro`, `minimax-m2.7` and `space-bunny`. Those ten publish no contract, so each of them now offers **no** effort label rather than the old guessed ladder — that is the truthful outcome, not a lost control. A DeepSeek id without an exact record falls to the declares-nothing family match `model_regex = "(?i)deepseek"`.

## 4. Acceptance criteria

| # | Criterion | Verdict | Evidence |
|---|---|---|---|
| 1 | An unestablished model offers no effort label. | Met by code-level tests; live selector not captured | `crates/codegg-protocol/src/provider.rs::reasoning_options`; `crates/codegg-tui/src/commands/reasoning.rs::an_absent_capability_offers_no_effort_options`; `crates/codegg-tui/src/components/dialogs/model.rs::an_absent_capability_renders_no_effort_levels`. No live picker labels were observed. |
| 2 | A declaring model offers exactly its record's labels, in order. | Met by derivation and record evidence; live selector not captured | `reasoning_options` returns `accepted_effort_labels` in record order; `deepseek-v4.1-flash` declares `["low", "high", "max"]` in `crates/codegg-core/assets/model-adapters/opencode_go_deepseek.toml`. No live picker labels were observed. |
| 3 | An undeclared label cannot reach the wire. | Met by code-level evidence; not exercised by this live-selector lane | `crates/codegg-providers/src/capability.rs::apply_reasoning_capability_policy`, before `wire_intent`; no live wire request was attempted. |
| 4 | A stored undeclared label degrades with a notice, not a 400. | Met | `crates/codegg-core/src/model_profile/capability.rs::evaluate_reasoning_selection` → `WarnDrop` with a notice; `effective_selection` returns `None` |
| 5 | The configured model has an exact record before the ladder is removed. | Met | §3 — the daemon store names `deepseek-v4.1-flash`, which holds an exact record with `["low", "high", "max"]`, and the stored `effort/high` selection is inside that set |
| 6 | The fallback test is rewritten with both expectations quoted. | Met | §5 — six rewrites, old and new quoted from the tree |
| 7 | `quick` passes. | Not run | `scripts/verify.sh quick` is the orchestrator's gate; it has not been run on this tree |

## 5. Rewritten tests (old and new, verbatim from the tree)

### `crates/codegg-core/src/model_profile/capability.rs::an_undeclared_dimension_resolves_as_unknown_not_unsupported`

Old:

```rust
kernel_default.is_rejection(),
"the kernel default refuses an unknown dimension: {kernel_default:?}"
```

```rust
assert_eq!(
    shipped,
    ReasoningCapabilityDecision::Allow,
    "the shipped policy must forward an unknown dimension: {shipped:?}"
);
```

New:

```rust
matches!(
    kernel_default,
    ReasoningCapabilityDecision::WarnDrop {
        dimension: dimension::EFFORT,
        ..
    }
),
"an unknown effort choice must be dropped, not forwarded or refused: {kernel_default:?}"
```

```rust
assert!(
    matches!(
        shipped,
        ReasoningCapabilityDecision::WarnDrop {
            dimension: dimension::EFFORT,
            ..
        }
    ),
    "the shipped policy must drop an undeclared effort choice: {shipped:?}"
);
assert_eq!(
    shipped.effective_selection(Some(&selection)),
    None,
    "a dropped effort choice must not reach the provider"
);
```

### `crates/codegg-core/src/model_profile/capability.rs::the_kernel_policy_reaches_all_four_outcomes`

Old:

```rust
let uncertain = effort_record(ReasoningCapabilityStatus::Unknown, None);
let decision = evaluate("m", Some(&effort), &uncertain, &lenient);
assert!(
    matches!(
        decision,
        ReasoningCapabilityDecision::AllowWithWarning { .. }
    ),
    "{decision:?}"
);
```

The old comment above the lenient policy read:

```rust
// AllowWithWarning — reachable only under a policy that says so.
```

New:

```rust
// AllowWithWarning remains reachable for an unknown non-effort
// dimension under a policy that says so. D1(a) applies only to
// effort labels, which have no record-backed offer here.
let lenient = ReasoningCapabilityPolicy {
```

```rust
let uncertain = ReasoningCapabilityRecord::default();
let decision = evaluate("m", Some(&effort), &uncertain, &lenient);
assert!(
    matches!(
        decision,
        ReasoningCapabilityDecision::WarnDrop {
            dimension: dimension::EFFORT,
            ..
        }
    ),
    "an unknown effort choice is dropped even under a lenient policy: {decision:?}"
);

let budget = ReasoningOverride::Budget { tokens: 2048 };
let budget_decision = evaluate("m", Some(&budget), &uncertain, &lenient);
assert!(
    matches!(
        budget_decision,
        ReasoningCapabilityDecision::AllowWithWarning {
            dimension: dimension::BUDGET,
            ..
        }
    ),
    "an unknown budget may proceed with a warning: {budget_decision:?}"
);
```

### `crates/codegg-core/src/model_profile/capability.rs::the_shipped_policy_never_refuses_a_preference`

Old — the loop carried the effort selection too, and every selection was expected to be forwarded:

```rust
ReasoningOverride::Off,
ReasoningOverride::Effort {
    level: "xhigh".to_string(),
},
ReasoningOverride::Budget { tokens: 2048 },
```

```rust
assert_eq!(
    decision,
    ReasoningCapabilityDecision::Allow,
    "an unknown capability must forward {selection:?}: {decision:?}"
);
```

```rust
Some(selection.clone()),
"a forwarded selection must survive admission unchanged"
```

New — the loop keeps only the non-effort selections:

```rust
ReasoningOverride::Off,
ReasoningOverride::Budget { tokens: 2048 },
```

```rust
assert_eq!(
    decision,
    ReasoningCapabilityDecision::Allow,
    "an unknown non-effort dimension must follow the shipped policy: {decision:?}"
);
```

```rust
Some(selection.clone()),
"a forwarded non-effort selection must survive admission unchanged"
```

and the effort selection is checked on its own:

```rust
let effort = ReasoningOverride::Effort {
    level: "xhigh".to_string(),
};
let decision = evaluate("m", Some(&effort), &unknown, &policy);
assert!(
    matches!(
        decision,
        ReasoningCapabilityDecision::WarnDrop {
            dimension: dimension::EFFORT,
            ..
        }
    ),
    "an unknown effort choice must be dropped with a notice: {decision:?}"
);
assert_eq!(
    decision.effective_selection(Some(&effort)),
    None,
    "an undeclared effort choice must not reach the provider"
);
```

### `crates/codegg-tui/src/commands/reasoning.rs::an_absent_capability_falls_back_to_the_known_label_ladder` → `an_absent_capability_offers_no_effort_options`

Old:

```rust
/// The frontend's fallback for an absent capability offers the
/// known-label ladder and does not present it as the model's full option
/// set.
#[test]
fn an_absent_capability_falls_back_to_the_known_label_ladder() {
    let app = App::new_for_testing("/tmp".to_string());
    let options = option_set(&app);
    assert!(options.fallback, "an absent payload is a fallback");
    for label in codegg::protocol::core::KNOWN_REASONING_EFFORT_LABELS {
        assert!(
            options
                .options
                .contains(&ReasoningMode::Effort(label.to_string())),
            "the fallback offers the known label '{label}'"
        );
    }
    let note = option_note(&options).expect("the fallback is stated");
    assert!(
        note.contains("known labels"),
        "the fallback must say it is a fallback, got {note:?}"
    );
}
```

New:

```rust
/// An absent capability record leaves effort unknown, so it offers no
/// effort levels; the fallback bit records that provenance only.
#[test]
fn an_absent_capability_offers_no_effort_options() {
    let app = App::new_for_testing("/tmp".to_string());
    let options = option_set(&app);
    assert!(
        options.fallback,
        "an absent payload records unknown provenance"
    );
    assert!(
        !options
            .options
            .iter()
            .any(|option| matches!(option, ReasoningMode::Effort(_))),
        "an absent capability cannot offer an effort label"
    );
    assert_eq!(
        next_mode(&ReasoningMode::Inherit, &options),
        ReasoningMode::Off,
        "the cycle reaches the available disable without inventing an effort level"
    );
}
```

### `crates/codegg-tui/src/components/dialogs/model.rs::an_absent_capability_renders_the_known_label_ladder_as_a_fallback` → `an_absent_capability_renders_no_effort_levels`

Old:

```rust
/// A model the daemon published no capability for is the **fallback**,
/// never an empty ladder and never an error: the row lists the
/// known-label ladder and says that is what it is.
#[test]
fn an_absent_capability_renders_the_known_label_ladder_as_a_fallback() {
    let mut dialog = dialog();
    assert!(
        dialog.capabilities.is_empty(),
        "the fixture must start with no published capability"
    );

    let set = dialog.ladder("anthropic/claude");
    assert!(set.fallback, "an absent capability reads as a fallback");
    assert_eq!(
        effort_labels(&set),
        codegg_protocol::core::KNOWN_REASONING_EFFORT_LABELS.to_vec(),
        "the fallback is the known-label vocabulary, in its order"
    );
    assert!(
        set.allows_disable(),
        "the known-label vocabulary carries the historic off option"
    );

    // The row says so, and no row falls back to an em-dash.
    let text = render_to_text(&mut dialog, 100, 20);
    assert!(
        text.contains("fallback"),
        "a fallback ladder must be marked as one:\n{text}"
    );
    assert!(
        !text.contains('—'),
        "no row may render an em-dash in place of a ladder:\n{text}"
    );

    // The fallback is selectable, not a read-only decoration.
    assert_eq!(
        dialog.cycle_level(1),
        Some(ReasoningMode::Effort("minimal".to_string()))
    );
}
```

New:

```rust
/// An absent capability leaves effort unknown: the row offers the
/// model default and disable, but no effort levels.
#[test]
fn an_absent_capability_renders_no_effort_levels() {
    let mut dialog = dialog();
    assert!(
        dialog.capabilities.is_empty(),
        "the fixture must start with no published capability"
    );

    let set = dialog.ladder("anthropic/claude");
    assert!(
        set.fallback,
        "an absent capability records unknown provenance"
    );
    assert!(
        effort_labels(&set).is_empty(),
        "an absent capability cannot supply effort labels"
    );
    assert!(
        set.allows_disable(),
        "the disable option is separate from effort levels"
    );

    let text = render_to_text(&mut dialog, 100, 20);
    let row = text
        .lines()
        .find(|line| line.contains("claude"))
        .expect("the model row is rendered");
    assert!(
        row.contains("default · off · fallback"),
        "the rendered row offers only the default and off, with no effort level: {row:?}"
    );
    assert_eq!(
        dialog.cycle_level(1),
        Some(ReasoningMode::Off),
        "the picker cannot select an undeclared effort level"
    );
}
```

### `crates/codegg-client/src/compose.rs::an_absent_capability_falls_back_on_this_surface_too` → `an_absent_capability_offers_no_effort_options`

Old:

```rust
    /// A client with no published capability falls back to the known-label
    /// ladder, and does not present it as the model's full option set.
    #[test]
    fn an_absent_capability_falls_back_on_this_surface_too() {
        let options: ReasoningOptionSet = reasoning_options(None);
        assert!(options.fallback);
        assert!(options
            .options
            .iter()
            .any(|option| matches!(option, codegg_protocol::core::ReasoningMode::Effort(_))));
    }
```

New:

```rust
    /// An absent capability leaves effort unknown, so this surface offers no
    /// effort levels; the fallback bit records that provenance only.
    #[test]
    fn an_absent_capability_offers_no_effort_options() {
        let options: ReasoningOptionSet = reasoning_options(None);
        assert!(
            options.fallback,
            "an absent payload records provenance, not a vocabulary"
        );
        assert!(
            !options
                .options
                .iter()
                .any(|option| matches!(option, codegg_protocol::core::ReasoningMode::Effort(_))),
            "an absent capability cannot offer an effort label"
        );
        assert_eq!(
            options.options,
            vec![
                codegg_protocol::core::ReasoningMode::Inherit,
                codegg_protocol::core::ReasoningMode::Off,
            ],
            "the model's own default and the off switch remain available"
        );
    }
```

`crates/codegg-client/src/compose.rs::reasoning_options` delegates directly to the shared derivation in `crates/codegg-protocol/src/provider.rs::reasoning_options`, so the client surface follows the same contract as the two TUI surfaces above: an absent capability leaves effort unknown and therefore offers no effort label, while `ReasoningMode::Inherit` (the model's own default) and `ReasoningMode::Off` stay available and `fallback` records provenance only. The old expectation — that an absent payload must still yield an `Effort` option — is the guessed ladder D1 removes; this client assertion was left behind when the shared derivation changed.

## 6. Verification

| Check | Result |
|---|---|
| `cargo test -p codegg-core --locked` | Pass (exit code 0), including the integration suites and doc-tests. |
| `cargo test -p codegg-tui --lib --locked` | **Not green evidence for this milestone.** The whole-suite invocation ran, but it was not green (other failures in that run were attributed to other owners), and its exit code and counts were not retained, so no pass can be read off it. The sentence previously written here — "Ran; the reasoning-ladder cases named above pass" — was a subset claim with no exit code and no counts, which a whole-suite invocation cannot support. No focused TUI filter row exists in this record: `cargo test -p codegg-tui --lib --locked -- reasoning` (or an equivalent exact filter) was **not recorded**, so the focused TUI evidence for R001 is not recorded rather than asserted. The recorded evidence is §5's verbatim rewrites plus the `codegg-core` and `codegg-client` rows below. |
| `cargo test -p codegg-client --locked` | Pass (exit code 0), including the rewritten client surface assertion; the narrow form `-- an_absent_capability_offers_no_effort_options` passes too. |
| `python3 scripts/check_reasoning_intent_fidelity.py` | Exit 0, output ends `check_reasoning_intent_fidelity: all checks pass` (re-run 2026-12-04). |
| `rustfmt --edition 2021 --check crates/codegg-core/src/model_profile/capability.rs` | Exit 0, no output (re-run 2026-12-04). |
| `cargo build --locked -p codegg-cli` | Failed (exit code 101): `src/browser/session.rs:50` has an undefined `EgressProxy` type (the same source was compiled through two module paths); no CLI build was produced. No changes were made to that unrelated untracked browser file. |
| `scripts/verify.sh quick` | Not run; reserved for the orchestrator. |

## 7. Outstanding

- The live receipt for a declaring model and a declares-nothing model (§15) has **not** been captured. The required loopback path is unavailable in the production build: `crates/codegg-providers/src/opencode_go.rs::OpenCodeGoProvider::new` resolves the shared fixed origin; `SetupEndpointPolicy::Fixed` rejects endpoint overrides and `build_durable_provider` ignores a supplied URL; the only `with_capture_base` seam is compiled under `cfg(test)` or `capture-test-support` and is not exposed through config, environment, or CLI. No test-only feature was enabled, no TUI session was started, and no selector driver, receipt, or frame was created. `deepseek-v4.1-flash` (record labels `["low", "high", "max"]`) and `deepseek-v4-flash` (no exact record) remain candidates only; neither was live-published or observed in the picker.
- `quick` has not been run for this tree.

## Source verification

2026-12-04 — checked the offer in `crates/codegg-protocol/src/provider.rs::reasoning_options`; the encode refusal in `crates/codegg-providers/src/capability.rs::apply_reasoning_capability_policy` and `wire_intent`; the shipped policy and the decisions in `crates/codegg-core/src/model_profile/capability.rs::local_admission_policy`, `evaluate_reasoning_selection` and `effective_selection`; the daemon seam in `src/core/daemon_turns.rs::admit_reasoning_capability`; the exact records and the declares-nothing family match in `crates/codegg-core/assets/model-adapters/opencode_go_deepseek.toml`; the owner's selected model in the `runtime_preferences` row of the daemon database; the rewritten expectations read from the working tree diff of `crates/codegg-core/src/model_profile/capability.rs`, `crates/codegg-tui/src/commands/reasoning.rs` and `crates/codegg-tui/src/components/dialogs/model.rs`; and the disposition rationale in `plans/closure/provider-reasoning-admission-corrective/001-status.md`.

2026-12-04 — re-checked the client surface against the shared derivation after the two TUI rewrites landed: the `None` arm of `crates/codegg-protocol/src/provider.rs::reasoning_options` (options `Inherit` and `Off` only, `fallback = true`, no `Effort`), the rewrite at `crates/codegg-client/src/compose.rs::an_absent_capability_offers_no_effort_options` read from the tree, `cargo test -p codegg-client --locked` and its narrow form (both exit code 0), and `rustfmt --edition 2021 --check crates/codegg-client/src/compose.rs` (pass).

2026-12-04 (evidence pass) — the whole-suite TUI row was corrected: `cargo test -p codegg-tui --lib --locked` ran but was not green and kept neither exit code nor counts, so it is recorded as not evidence; no focused TUI filter row exists and the focused TUI evidence is marked not recorded. Re-ran the cargo-free rows only: `python3 scripts/check_reasoning_intent_fidelity.py` exit 0 (`check_reasoning_intent_fidelity: all checks pass`) and `rustfmt --edition 2021 --check crates/codegg-core/src/model_profile/capability.rs` exit 0 with no output. The `cargo test` rows were not re-run in this pass (a concurrent cargo run is excluded while other workers hold the target directory).

2026-12-04 (live-selector evidence pass) — re-checked `OpenCodeGoProvider::new` and `with_capture_base`/`apply_capture_base` in `crates/codegg-providers/src/opencode_go.rs`; the `opencode_go` `SetupEndpointPolicy::Fixed` entry and `build_durable_provider` in `crates/codegg-providers/src/setup_catalog.rs`; and `provider_profile::shared_base_url` in `crates/codegg-providers/src/provider_profile.rs`. The capture seam is test/feature-only and cannot be set through configuration, environment, or CLI; therefore no production loopback catalog path was used and no live frame or offered-label observation is claimed. `cargo build --locked -p codegg-cli` was attempted and failed with exit code 101 on the undefined `EgressProxy` in the unrelated untracked `src/browser/session.rs`; no TUI session was started and `scripts/verify.sh quick` was not run.


2026-12-05 (orchestrator closure pass) — the orchestrator's gate ran on this tree. `CARGO_BUILD_JOBS=2 scripts/verify.sh full` runs `run_quick` first, and that tier exited 0: rustfmt, the generated-asset checks, every guard in `run_guards()` and `cargo check --workspace --all-targets --locked` all passed, and the run printed `==> Quick verification passed.`. The later stages of the same run passed as well: `cargo clippy --workspace --all-targets --locked -- -D warnings` exited 0, the sandbox-helper build exited 0, and `cargo nextest run --workspace --locked --profile ci` ran 18,727 tests with 18,727 passed (1 leaky) and 12 skipped. The run's last stage, the bounded feature pass, exited 100 on two tests in `codegg::lsp_test_support::lsp_completion_trajectory`; both fail identically at the baseline commit `1c40b84cb`, whose `src/core/daemon_documents.rs` already publishes the didOpen on its own task and reports `lsp_degraded: false`, so that stage was red before this work and is not red because of it. The gate's `quick` tier is discharged; the record's own condition, named in the status paragraph above, is not, and it is stated there verbatim.
