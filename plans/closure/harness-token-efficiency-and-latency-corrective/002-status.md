# Harness Token Efficiency and Latency Corrective EFF002 — Closure Status

Status: blocked

Source implementation plan:

- `plans/implementation/harness-token-efficiency-and-latency-corrective/002-efficiency-measurement-preregistration-and-paired-baseline.md`

Source subsystem roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` (§7 EFF002, §12)

Repository baseline reviewed: `923d39792a225466b3bba12f9009cfff4363a374`

Implementation commits: none; offline work is a working-tree change on top of the baseline, with no commit made.

## 1. Executive finding

The offline infrastructure is complete: a versioned pre-registration manifest and strict validator, a paired token-efficiency comparator with correctness/protected-control gates, duration treated as advisory, missing metrics reported as `insufficient_evidence`, and the synthetic non-eligible mechanics fixture. Default score contract v2 and legacy `ledger.compare` behavior are unchanged.

EFF002 is **blocked**, not closed. No live pre-registration or authorized baseline was created: no fresh explicit live authorization, no admitted budget, no frozen live suite/verifier/route/settings/pairs/command, and no live ledger receipt producer for the required identity attestations (`provider_route`, `provider_model`, `request_settings_sha256`, `verifier_sha256`). Per the plan stop condition, the synthetic fixture was not substituted for a live baseline.

## 2. Requirement-to-evidence matrix

| Requirement | Evidence | Result | Notes |
|---|---|---|---|
| §13.1 Versioned manifest and strict validator; malformed/incomplete/mismatched/non-eligible refused with stable errors | `dev/harness_lab/efficiency.py` (`MANIFEST_VERSION`, `validate_manifest`, `load_manifest`, `EfficiencyError`); tests `test_synthetic_manifest_is_strict_and_non_campaign_eligible`, `test_manifest_refuses_unknown_fields_invalid_contract_and_fixture_admission`, `test_metric_and_pair_schema_errors_are_refused`, `test_referenced_suite_and_verifier_bytes_and_case_metadata_are_bound` | Pass offline | Frozen file bytes and parsed v1 case metadata are bound by SHA-256 |
| §13.2 Exact group/suite/case/repeat pairing; incomplete/mismatched pairs refused; manifest-bound arm identity | `compare_rows`, `_row_key`, `_validate_row_identity`, `ExpectedPair`; tests `test_duplicate_and_missing_receipt_attestations_fail_closed`, `test_missing_pair_and_missing_usage_are_insufficient_not_zero` | Pass offline | Live ledger row identity producers are absent (see blocker) |
| §13.3 Correctness and protected controls gate acceptance; one predeclared token criterion may accept; duration advisory; missing metrics `insufficient_evidence` | `compare_rows` delegates to `scoring.score_candidate` with the manifest version-2 contract; tests `test_token_gain_accepts_when_correctness_is_held_even_if_duration_is_slower`, `test_protected_control_and_correctness_regressions_reject`, `test_duration_only_gain_and_no_token_improvement_do_not_accept`, `test_missing_pair_and_missing_usage_are_insufficient_not_zero`, `test_reported_zero_tokens_remain_measured_zero` | Pass offline | Faster duration alone never accepts; slower duration does not erase a token gain |
| §13.4 Default score contract v2 and existing Harness Lab commands unchanged | `dev/harness_lab/{scoring,ledger,improve,budget}.py` have no diff; legacy suite command: 169 passed, 2 skipped | Pass | New `efficiency-validate`/`efficiency-compare` commands are additive |
| §13.5 Deterministic fixtures prove mechanics and are non-campaign-eligible; content-free receipts | `dev/harness_lab/fixtures/efficiency_synthetic_manifest.json` (`classification: synthetic_fixture`, `campaign_eligible: false`, null authorization/budget); `validation_receipt`; tests `test_receipt_is_content_free_and_deterministic`, `test_optional_cache_write_metric_is_always_unavailable` | Pass offline | No prompt, tool, verifier or provider content in receipts |
| §13.6 Fresh explicit authorization and admitted budget recorded for the baseline; no self-improvement authorization reused | `_live_authorization`/`_budget_reference` require `fresh_explicit: true`, an authorization reference/path/digest and a budget-policy digest; test `test_live_preregistration_requires_fresh_authorization_and_budget_reference` | **Blocked** | No fresh authorization or admitted budget was supplied |
| §13.7 Authorized baseline receipt exists, or stopped blocked with missing evidence stated | `plans/validation/harness-token-efficiency-and-latency-corrective/measurement-preregistration.md` and `.../paired-baseline.md` are marked blocked and list absent authorization, budget, frozen manifest/command, ledger identities and live identity producers | **Blocked as documented** | No baseline receipt exists; synthetic fixture not substituted |
| §13.8 §11 checks pass or failures reported with actual results | Verification table below | Pass offline with baseline failures reported | No live provider command run |

## 3. Production implementation evidence

No production code changed. Changed development-only paths:

- New: `dev/harness_lab/efficiency.py` (manifest validation, path-bound byte/metadata checks, paired comparison, allowlisted token formulas, content-free receipts).
- Modified: `dev/harness_lab/__main__.py` (additive `efficiency-validate` and `efficiency-compare` handlers; compare exits 0 only on accepted).
- Modified: `dev/harness_lab/README.md` (manifest/comparison semantics, availability rules, fixture non-eligibility, live gate, source verification).
- New: `dev/harness_lab/tests/test_efficiency.py` (23 tests).
- New fixtures: `dev/harness_lab/fixtures/efficiency_synthetic_cases.json`, `efficiency_synthetic_manifest.json`, `efficiency_synthetic_verifier.txt`.
- Validation records: `plans/validation/harness-token-efficiency-and-latency-corrective/measurement-preregistration.md` and `paired-baseline.md`.

No measured baseline token values exist: every baseline evidence field is absent/unavailable as listed in `paired-baseline.md` (not zero and not estimated), and no live ledger identities exist.

Repository-wide budget maintenance for the EFF001–EFF004 change set also re-banked `docs/test-portfolio.toml` (20,325), updated `architecture/overview.md` and re-banked `docs/skill-budget.toml` (30 skills, 389,387 bytes) through their sanctioned scripts; those are not EFF002 production changes.

## 4. Verification executed

| Command | Result |
|---|---|
| `python3 -m unittest dev.harness_lab.tests.test_efficiency -v` | 23 passed, 0 failed |
| `python3 -m unittest dev.harness_lab.tests.test_scoring dev.harness_lab.tests.test_ledger dev.harness_lab.tests.test_improve dev.harness_lab.tests.test_measurement_budget dev.harness_lab.tests.test_campaign_authorization dev.harness_lab.tests.test_cli -v` | 169 passed, 2 skipped |
| `python3 -m compileall -q dev/harness_lab` | exit 0 |
| `git diff --check` | exit 0 |
| `scripts/verify.sh scoped` | exit 100: 151 guards passed; nextest aborted at 427/19,799 with 425 passed, 2 failed (`agent::registry::tests::test_registry_loads_builtins`, `test_registry_into_agents_equivalent`: expected 10 built-ins, tree has 11), 12 skipped; unrelated baseline failure |
| `scripts/verify.sh quick` | exit 0 |
| `cargo fmt --all -- --check` | exit 0 |

No live baseline or provider command was run. The synthetic fixture proves mechanics only and is not baseline evidence.

## 5. Invariant review

- Correctness before efficiency: default v2 contract and protected controls are unchanged; a token criterion can accept only after correctness and `control.no_regression` hold.
- Measured paired acceptance: exact pair identity, complete pairs, manifest-declared arm identity and identity attestations are required; incomplete pairs return `insufficient_evidence`.
- Missing metrics are never zero: `_count` preserves missing versus reported zero; unavailable metrics carry reasons with no numeric score.
- Legacy compatibility: `ledger.compare` still enforces its existing same-revision semantics; the manifest-aware comparator is separate.
- No durable/production activation: development-only files; no production schema, protocol, config or provider change.

## 6. Failure and recovery review

Manifest validation, path resolution, metadata parsing, duplicate/missing keys, duplicate receipt attestations, invalid terminals and ledger read failures fail closed with stable content-free error codes. An unreadable ledger becomes `ledger_unreadable`. No new runner, retry, cancellation or background execution path was added.

## 7. Migration and compatibility review

No production migration or compatibility change. The new CLI commands are additive and leave existing Harness Lab commands and `ledger.compare` behavior intact. The synthetic fixture is explicitly `synthetic_fixture`/`campaign_eligible: false` and refuses fixture admission as live evidence.

## 8. Security review

Live manifests require fresh explicit authorization and a budget-policy digest; path traversal, absolute paths, symlinks and unreadable frozen files are refused. Receipts contain only identifiers, digests and counts (no prompt, tool, verifier or provider content). No Harness Lab self-improvement authorization was reused, revived or reinterpreted.

## 9. Documentation and operations

`dev/harness_lab/README.md` documents the EFF002 path, availability semantics, CLI examples, fixture non-eligibility and the fresh-authorization gate, with a 2026-12-24 `## Source verification`. The two validation records under `plans/validation/harness-token-efficiency-and-latency-corrective/` state the blocked boundary and required live fields with dated source verification.

## 10. Unresolved findings

| Severity | Finding | Impact | Required action |
|---|---|---|---|
| High (evidence blocker) | No fresh explicit authorization, admitted budget, frozen live pre-registration or authorized baseline; live receipt producers for `provider_route`, `provider_model`, `request_settings_sha256` and `verifier_sha256` were not found | EFF002 cannot close; EFF003 and EFF004 live candidate qualification cannot start | Supply fresh explicit authorization and an admitted budget for this experiment, select and freeze the live suite/verifier/route/settings/pairs/command, and establish live identity attestations |
| Low | `cache_write_tokens` is not persisted by the current ledger, so `sum(cache_write_tokens)` is optional-only and always unavailable | Cache-write efficiency cannot be an accepting metric without a follow-up | Keep optional in pre-registration; add ledger persistence only under a future bounded plan if required |
| Low | `scripts/verify.sh scoped` nextest aborts on the two pre-existing `agent::registry` built-in-count tests | Scoped nextest cannot finish green at the baseline | Baseline hygiene item outside EFF002 |

## 11. Roadmap disposition

**EFF002 is blocked.** Offline tooling and tests are complete, but the required live pre-registration and authorized baseline are absent. EFF003 and EFF004 remain blocked on the closed EFF002 baseline and fresh live authorization; no live quality or token claim is made.

## 12. Registry updates

`plans/registry.md` (workstream row and EFF002 row), roadmap §12, and the EFF002 plan header are updated to blocked with this record and the validation records cited.

## Source verification

**2026-12-24** — checked the working tree at repository baseline `923d39792a225466b3bba12f9009cfff4363a374` against `dev/harness_lab/efficiency.py` (`validate_manifest`, `compare_rows`, `compare_ledger`, `_live_authorization`, `_budget_reference`, `_read_frozen_file`), `dev/harness_lab/__main__.py` (efficiency CLI handlers), `dev/harness_lab/fixtures/efficiency_synthetic_manifest.json`, `dev/harness_lab/tests/test_efficiency.py`, and the two validation records; ran the §11 offline commands and `scripts/verify.sh scoped` with the results above. No live baseline or provider call was made.

## Post-closure review correction (2026-12-24)

A read-only post-implementation review reproduced an uncaught malformed-ledger
`AttributeError` (JSON list run manifest) escaping `compare_ledger`/the CLI, found that
`_parse_frozen_cases` accepts unknown keys, that arm identity validation does not
cross-check `receipt.daemon` against `subject` or require `subject.source_sha256`, that
foreign-candidate rows are silently ignored, and that several required original §10 test
classes are absent. The original closure claims above are preserved as history; this
addendum corrects the "offline complete" wording for those gaps.

Proposed corrective plan:
`plans/implementation/harness-token-efficiency-and-latency-corrective/005-efficiency-measurement-offline-validation-corrective.md`
(Status: proposed, registered as EFF005 in roadmap §12 and `plans/registry.md`). The live
baseline remains blocked with the same missing-authorization, budget, manifest and
attestation evidence; no live baseline, provider call or code change was made by this
review.

### Readiness review (2026-12-24)

EFF005 was reviewed read-only against the current working tree and corrected before
handoff: the plan now specifies `efficiency.py`-only error mapping (`ledger_unreadable`
for load-path escapes including `AttributeError` and `sqlite3.Error`;
`invalid_ledger_row` for non-sequence `rows`/non-mapping entries; `ledger.py` untouched),
exact frozen metadata key sets, `receipt`/`receipt.daemon`/`subject` identity binding
matching the real producer shape (optional absent `source_sha256` copies, legacy v1
`arm_identity_mismatch`), the `foreign_candidate_row` policy (absent/null skipped), the
`live_admission_verified: false` marker on all receipts (`RECEIPT_VERSION` stays 1), the
existing `__main__.main` exit-2 mechanism with a subprocess test, exact closure path
`plans/closure/harness-token-efficiency-and-latency-corrective/005-status.md`, and required
verification commands without the unrelated scoped baseline failures. The plan header is
now `Status: ready for handoff`; roadmap §12 and the registry EFF005 row read `ready`.
EFF002 remains blocked on the same fresh authorization, admitted budget, frozen manifest
and live identity attestations; no code, live baseline, provider or authorization/budget
command was run by this review.
