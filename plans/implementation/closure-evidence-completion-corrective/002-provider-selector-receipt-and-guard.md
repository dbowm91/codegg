# Closure Evidence Completion E002 — Provider Selector Receipt and Guard

Status: implemented — closed; closure record `plans/closure/closure-evidence-completion-corrective/002-status.md`.
Repository baseline: `612a575c1` (branch `feat/auto-20261128-eff72923`, clean tree)

Source roadmap: `plans/subsystems/closure-evidence-completion-corrective-addendum.md#7-milestones`
Source closure: `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md`
Long-term requirements: `plans/000-long-term-specification.md`
Applicable ADRs: ADR-0049 (reasoning vocabulary), ADR-0050 (per-model reasoning capability authority). Neither is reopened.
Primary class: invariant plus capability evidence

## 1. Objective

Close R001's live-selector condition without a provider credential, and make R003's guard fail when the known-label ladder returns to the offer path.

The outcome is one local loopback test that exercises the real discovery → record resolution → `reasoning_options` chain over the checked-in captured catalog, and one guard that rejects a reinstated ladder even when the named regression test still exists.

## 2. Why this milestone is ready

- The offer rule has already landed: `crates/codegg-protocol/src/provider.rs::reasoning_options` offers effort only from `accepted_effort_labels`.
- The capture seam already exists at two levels: `OpenCodeGoProvider::with_capture_base` and `ProviderConnectionFactory::with_test_capture_base`. The second has root-package callers in `tests/agent_loop/opencode_go_connection_trajectory.inc`, so the “no caller outside the crate” claim is false and no new production surface is needed.
- The captured catalog is checked in and dated: `crates/codegg-core/assets/model-adapters/opencode_go_catalog.json` (the guard already checks its provenance) and the generated records carry per-model `# Source` lines.
- The gap is narrow: `OpenCodeGoProvider::models` uses the fixed `self.discovery` provider, so the capture base never reaches discovery.
- No ADR is required: the seam is test-only and the production constructor keeps the shared profile origin.

## 3. Current implementation evidence

- `crates/codegg-providers/src/opencode_go.rs::OpenCodeGoProvider::new` builds `discovery` from `provider_profile::shared_base_url(id)`.
- `with_capture_base` sets `capture_base`, and `apply_capture_base` rewrites a chat route's origin only. It is not called by `models`.
- `models` calls `self.discovery.models().await` and then `qualify_models`.
- `scripts/check_reasoning_offer_provenance.py` checks dated `# Source` comments on records that declare effort labels and the presence of the test `an_unestablished_effort_axis_offers_no_effort_labels`. It does not read `reasoning_options`.
- `crates/codegg-tui/src/components/dialogs/model.rs::ModelDialog::has_ladder` is `!self.ladder(&model).options.is_empty()`. `reasoning_options` always includes `Inherit`, so the predicate is always true.
- `crates/codegg-protocol/src/core.rs` still describes `KNOWN_REASONING_EFFORT_LABELS` as the `/reasoning` fallback order.
- The registry's R001 row repeats the false “no caller outside `codegg-providers`” claim.

## 4. Invariants that must not regress

- No reasoning label reaches a request unless the model's record declares it; a stored undeclared selection is dropped with a notice.
- No effort label is offered unless it comes from `accepted_effort_labels`.
- The capture base is test-only: `cfg(test)` or the `capture-test-support` feature, no config key, no environment variable, no CLI flag.
- The production constructor still resolves the shared profile origin; a capture run must not change what a shipped binary contacts.
- A guard's self-test must inject the defect it claims to catch.

## 5. Scope

In scope:

- the discovery path of the existing capture seam;
- a loopback test over the captured catalog;
- the semantic check in `check_reasoning_offer_provenance.py` and its self-test;
- the `has_ladder` predicate and its documentation;
- the R001 closure record's blocker, the roadmap's D1 wording, the registry row, and the two stale documentation paragraphs.

Out of scope:

- a live `opencode.ai` call, a provider credential, or a new capture feature;
- changing the reasoning vocabulary, the capability policy, or the wire encoders;
- the model picker's non-reasoning columns;
- R002's generated records (they are green).

## 6. Required changes

### Provider

- `opencode_go.rs`: when `capture_base` is set, `models` must use a discovery provider whose base is the capture base plus the profile-owned discovery path. Reuse the existing `OpenAiCompatibleProvider::simple_with_credential` shape; do not add a second HTTP client or a second discovery implementation.
- Keep the production branch byte-identical: with no capture base, `models` calls `self.discovery` as today.
- Add a focused unit test that the capture base reaches the discovery request path (the loopback server records the path and the request count).

### Test family

- Extend the root capture family (`tests/agent_loop/opencode_go_connection_trajectory.inc`) or add a sibling member under the same family. Serve the checked-in `opencode_go_catalog.json` on a loopback listener, including the discovery response shape the provider expects.
- Build the provider through `ProviderConnectionFactory::with_test_capture_base`, call `models()`, and resolve each id to its record.
- Assert:
  - `deepseek-v4.1-flash` resolves to its exact record and `reasoning_options` returns exactly the declared effort labels in the record's order;
  - a model that resolves only through the declares-nothing `(?i)deepseek` family offers zero `Effort` options;
  - a discovered model with no reviewed wire hint is omitted by `qualify_models`;
  - the loopback server saw the discovery request and no request left for the production origin.
- The test must not need the network. Bind `127.0.0.1:0` and read the assigned port.

### Guard

- Extend `scripts/check_reasoning_offer_provenance.py` to read the `reasoning_options` function body through `scripts/rust_test_scan.py` (never a regex over Rust). If the scanner does not expose function spans, add that helper to the scanner first.
- Fail when:
  - `KNOWN_REASONING_EFFORT_LABELS` appears anywhere in the `reasoning_options` body or in a function it calls for the effort arm;
  - an `Effort` construction appears outside the branch that reads `accepted_effort_labels`.
- Add a Rust property test in `crates/codegg-protocol`: for every combination of effort/disable/budget axis states and every accepted-label list, every `ReasoningMode::Effort(label)` in the returned set is a member of `accepted_effort_labels`. The guard also asserts this test exists, but the test carries the semantic guarantee.
- Extend `--self-test` with a deliberate ladder injection: the self-test writes a temporary copy of the source containing `KNOWN_REASONING_EFFORT_LABELS` in the offer arm and proves the check rejects it.

### Picker predicate

- Replace `has_ladder` with a predicate that means “offers an effort choice”: at least one option matches `ReasoningMode::Effort`. Rename it to `has_effort_choice` and update every call site; do not leave an alias with no caller.
- Add a unit test: a model with no capability has no effort choice; a model with declared labels has one; a model with a supported axis and no labels has none.

### Documentation and status

- `plans/closure/provider-reasoning-metadata-truthfulness-corrective/001-status.md`: replace the “no caller outside `codegg-providers`” and “cannot be produced in this environment” text with the loopback test and its result. Move R001 to `closed` only when work packages A–D pass; otherwise keep `conditionally closed` and name the failing item.
- `plans/subsystems/provider-reasoning-metadata-truthfulness-corrective-addendum.md`: narrow D1 to the effort axis, or state explicitly that disable and budget retain their historic dispositions. Record which.
- `plans/registry.md`: the R001 row names the discovery seam, not the false caller claim; the provider summary sentence uses the narrowed D1.
- `crates/codegg-protocol/src/core.rs`: the `KNOWN_REASONING_EFFORT_LABELS` doc says it is a recognised-vocabulary convenience set, not an offer.
- `architecture/provider.md`: the seam paragraph names the root-package caller and says the seam redirects the origin only, for tests.

## 7. Ordered work packages

### A — Make the seam reach discovery

Intent: the capture base must apply to `models` exactly as it applies to chat routes.

Acceptance: a unit test starts a loopback listener, constructs the provider with the capture base, calls `models`, and observes the discovery request on the listener. The production branch has no new conditional beyond the existing cfg gate.

### B — Loopback selector test

Intent: exercise discovery, record resolution and the offer in one test.

Acceptance: the assertions in §6 pass; the test runs with no network; the captured catalog's date is asserted; the output is recorded in the closure evidence.

### C — Guard and property test

Intent: make R003's guard fail on the defect it names.

Acceptance: the guard exits 0 on the current tree; its `--self-test` proves rejection of an injected ladder and of an undated record; the property test passes and would fail if a single undeclared label were added.

### D — Picker predicate

Intent: the level hint is shown only when there is an effort choice.

Acceptance: the predicate is renamed and no alias remains; the three unit cases pass; the dialog's render tests are updated if they asserted the old always-true behaviour.

### E — Record, roadmap and docs

Intent: the corpus states the narrowed condition and the local evidence.

Acceptance: R001's record and the registry agree on the closure word; D1 is effort-scoped or explicitly broader with the implementation gap named; the two documentation paragraphs no longer describe the fallback as current.

## 8. Failure, cancellation, restart, contention semantics

No runtime path changes. The loopback listener is per-test and binds an ephemeral port; a parallel test cannot collide. The guard is read-only. If the capture base fails to reach discovery, the test fails rather than falling back to the production origin; assert the production origin was never contacted by counting listener connections and by leaving the production host unresolvable in the test environment.

## 9. Compatibility and migration

No wire, storage or config change. The capture seam stays behind its existing cfg gate. `has_ladder` is a frontend predicate, not a public API; its rename is internal to `codegg-tui`.

## 10. Required tests

- `cargo test -p codegg-providers --lib opencode_go`
- `cargo test -p codegg-protocol --lib provider`
- `cargo test -p codegg-core --lib model_profile`
- `cargo test -p codegg-tui --lib reasoning`
- the new loopback family member
- `python3 scripts/check_reasoning_offer_provenance.py` and `--self-test`
- `python3 scripts/check_test_assertion_quality.py` and `check_test_duplication.py` for the new tests

## 11. Required verification commands

```bash
CARGO_BUILD_JOBS=2 cargo test -p codegg-providers --lib opencode_go
CARGO_BUILD_JOBS=2 cargo test -p codegg-protocol --lib provider
CARGO_BUILD_JOBS=2 cargo test -p codegg-core --lib model_profile
CARGO_BUILD_JOBS=2 cargo test -p codegg-tui --lib reasoning
CARGO_BUILD_JOBS=2 cargo test -p codegg --test agent_loop -- opencode_go_connection_trajectory
python3 scripts/check_reasoning_offer_provenance.py
python3 scripts/check_reasoning_offer_provenance.py --self-test
python3 scripts/check_test_assertion_quality.py
python3 scripts/check_test_duplication.py
```

## 12. Documentation updates

- `architecture/provider.md`: the capture seam's reach and its test-only gate.
- `docs/providers.md`: no user-facing change unless D1's narrowed wording changes what the selector shows; if it does, state that a model with no declared effort axis shows no effort choice.
- `plans/..`: the R001 record, the provider addendum's D1, the registry row.
- `crates/codegg-protocol/src/core.rs`: the vocabulary doc.

## 13. Acceptance criteria

1. A loopback test exercises `models` → record resolution → `reasoning_options` and asserts declared labels in order, no effort choice for a declares-nothing model, and omission of an unwired model.
2. The capture base reaches discovery and the production origin is never contacted in the test.
3. The guard rejects an injected `KNOWN_REASONING_EFFORT_LABELS` offer and its `--self-test` passes.
4. The property test proves every offered effort label is declared.
5. `has_effort_choice` is false when no effort option exists, and the dialog's hint follows it.
6. R001's record no longer claims the seam has no outer-crate caller or that the evidence is impossible here; its status matches the evidence.
7. The focused suites and the two guards exit 0.

## 14. Stop conditions

Stop and report rather than improvise if:

- the captured catalog cannot be served in the discovery response shape without changing production code beyond the origin redirect;
- `scripts/rust_test_scan.py` cannot expose a function body, and the alternative would be a regex over Rust;
- the guard would need to run `cargo` from `quick`;
- the loopback test would need a real TLS endpoint or a credential;
- a production constructor change would be required to make the test pass.

## 15. Closure evidence required

- The loopback test's command, exit code and assertion list.
- The guard's output, self-test output and the injected-ladder failure quote.
- The property test's name and the cases it covers.
- The old and new R001 status paragraphs, quoted.
- The `git diff --stat` for the provider crate, the test family, the guard, the picker and the four documents.

## 16. Handoff notes

The seam is already there; do not add a second one. The smallest honest change is the discovery branch in `models` plus the loopback test. If the test cannot prove the production origin was untouched, the receipt is not evidence of the real path and the milestone stops.
