# Harness Token Efficiency and Latency Corrective Milestone 005 — Efficiency measurement offline validation and coverage corrective

Status: ready for handoff

Corrective of:

- `plans/implementation/harness-token-efficiency-and-latency-corrective/002-efficiency-measurement-preregistration-and-paired-baseline.md`
- `plans/closure/harness-token-efficiency-and-latency-corrective/002-status.md`

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Source roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#7-milestones` (EFF002)
- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#12-milestone-status` (EFF005)

Long-term requirements:

- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/000-long-term-specification.md#28-observability`
- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/003-planning-process.md`

Applicable ADRs:

- None. This is development-only Harness Lab tooling. The existing Harness Lab
  authorization and budget gates remain authoritative; no production protocol, storage,
  provider or config change is in scope.

Primary class: infrastructure

## 1. Objective

Correct the offline EFF002 validator/comparator defects found by the 2026-12-24 review so
the Harness Lab efficiency layer fails closed on malformed ledger data, binds every identity
it claims to bind, states the structural limits of live validation truthfully, and carries
the tests required by the original plan. The live baseline remains blocked; this corrective
does not create an authorization, budget or measured result.

## 2. Why this corrective is ready

The EFF002 working-tree implementation is present on baseline
`923d39792a225466b3bba12f9009cfff4363a374`: `dev/harness_lab/efficiency.py`,
`dev/harness_lab/__main__.py`, the synthetic fixtures, focused tests and the two validation
records exist. The defects are reproducible offline, have no dependency on a live provider
or fresh authorization, and require no ADR. The legacy Harness Lab modules are untouched by
EFF002 and must remain so.

## 3. Current implementation evidence and review findings

The 2026-12-24 read-only review checked `compare_ledger`, `compare_rows`,
`_parse_frozen_cases`, `_validate_row_identity`, `_live_authorization`,
`_budget_reference` and the CLI error handler, and reproduced the following:

| Finding | Evidence | Impact |
|---|---|---|
| Malformed ledger crashes instead of typed refusal | `dev/harness_lab/efficiency.py::compare_ledger` catches `OSError`, `ValueError`, `KeyError`, `TypeError`; `ledger.load_runs` -> `_load_indexed_run` calls `manifest.get` on a JSON list and raises `AttributeError`; `_verify_sqlite_index` can raise `sqlite3.Error` and `efficiency.py` does not import `sqlite3`; `compare_rows(None)`/`compare_rows(42)` raises `TypeError` before the row loop. CLI exits 1 with a traceback and local paths. | Closure §6's `ledger_unreadable` claim is false for these classes; README promises error exits 2. |
| Required §10 test classes absent | `dev/harness_lab/tests/test_efficiency.py` has 23 tests but no restart/reload, concurrent atomic-output, migration/v1/`usage_unavailable`, `extra_pair`, CLI error-exit or uncached-formula-missing-field coverage. | Closure's “offline infrastructure is complete” overstates evidence; the malformed-ledger defect survived. |
| Frozen metadata accepts unknown keys | `_parse_frozen_cases` checks required fields only and reconstructs a fixed dict, so unknown top-level and per-case keys are silently dropped. | Strictness gap against “malformed/incomplete/content-bearing records refused”; bytes are digest-bound and extras are not echoed. |
| Foreign-candidate rows are silently ignored | `compare_rows` skips every row whose `candidate` matches neither manifest arm, without distinguishing absent/null from a third string candidate. | Undocumented, untested policy contradicting a literal “refuse extra pairs” reading; a row for a third candidate can hide ledger contamination. Policy decided below: refuse a string candidate matching no manifest arm, skip only absent/null. |
| Arm identity binding is narrower than claimed | `_validate_row_identity` accepts missing `subject.source_sha256` and never cross-checks `receipt.daemon` against `subject`; a corrupted `receipt.daemon.binary_sha256` can pass. The real producer (`dev/harness_lab/supervisor.py::_assert_daemon_identity`) returns only `revision` and `binary_sha256`; `receipt.source_sha256` is `spec.binary_sha256`; `ledger.record` sets `subject = receipt.get("daemon", {})` with no `subject.source_sha256`. | “Validates arm identity against the manifest” covers only the duplicated `subject` fields; requiring `subject.source_sha256` naively would refuse every genuine live row. |
| Live admission fields are structural only | `_live_authorization`/`_budget_reference` validate field shapes and digests, not referenced bytes or admission; `live_admission` is only a metadata echo and `validation_receipt()` has no admission-verified field; the README correctly says validation is not authorization or admission. | The validator must stay pure per original plan §6.2; the boundary must be machine-visible (`live_admission_verified: false` on all receipts) so no output reads as admission proof. |

## 4. Invariants that must not regress

- **No live claim.** No authorization, budget admission, live manifest, baseline receipt or
  provider request is created by this milestone. The EFF002 status remains blocked until
  fresh explicit authorization, an admitted budget and live evidence exist.
- **Legacy behavior unchanged.** `scoring.default_contract()` (version 2), `ledger.compare`
  same-revision semantics, existing CLI commands and the 169-test legacy suite retain
  behavior. `ledger.py` is untouched, and `scoring.py`, `improve.py`, `budget.py` and
  `campaign_authorization.py` are untouched; the corrective edits
  `dev/harness_lab/efficiency.py`, its tests/fixtures, `dev/harness_lab/__main__.py` only if
  an additive error-handler adaptation is needed, README and planning records.
- **Correctness before efficiency.** Correctness and `control.no_regression` gate acceptance;
  duration stays non-accepting/non-blocking; missing metrics are never zero; reported zero is
  measured zero; synthetic fixtures remain `synthetic_fixture`/`campaign_eligible: false`.
- **Pure deterministic validation.** Validator I/O stays limited to the supplied manifest
  and referenced frozen suite/verifier metadata. Live authorization/budget admission remains
  the existing Harness Lab gates at the live runner; this plan does not add a weaker parallel
  gate or perform admission during validation.
- **Content-free evidence.** Errors, receipts and validation records contain no prompt, tool,
  verifier, credential, environment or raw file content.
- **Production untouched.** No production Rust crate, protocol, config or schema changes.

## 5. Scope

### In scope

- `dev/harness_lab/efficiency.py`: error mapping in `compare_ledger`/`compare_rows`,
  row/identity validation, exact frozen metadata parsing, foreign-candidate policy and
  content-free admission-boundary markers.
- `dev/harness_lab/tests/test_efficiency.py` and synthetic fixtures.
- `dev/harness_lab/__main__.py` only if the existing global `main` exception handler needs
  an additive adaptation; it already catches `ValueError` (including `EfficiencyError`),
  prints `{"ok": false, "error": "<code>"}` to stderr and returns 2. No new CLI flag or
  command is added.
- `dev/harness_lab/README.md` and a dated review/corrective note in the EFF002 closure
  record and validation records.

### Explicitly out of scope

- Live baseline acquisition, fresh authorization, admitted budget, provider calls or
  measured token values.
- Any change to `ledger.py`, `scoring.py`, `improve.py`, `budget.py` or
  `campaign_authorization.py` (including `ledger.load_runs`, `_load_indexed_run` and legacy
  `ledger.compare`); changing default contract v2; adding a live runner.
- Production code, docs, config, protocol or storage.

## 6. Required changes

### Development tooling

- **Error mapping (`efficiency.py` only).** In `compare_ledger`, wrap `ledger.load_runs(root)` and map every load-path escape `(OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, sqlite3.Error)` to `EfficiencyError("ledger_unreadable")`; `efficiency.py` must `import sqlite3` because `ledger._verify_sqlite_index` can raise `sqlite3.Error` before its inner handler. `ledger.py` is not edited. In `compare_rows`, refuse `rows` that is not a `Sequence` or is `str`/`bytes` (for example `None` or `42`) and any non-mapping entry with `EfficiencyError("invalid_ledger_row")`.
- **Strict frozen metadata.** `_parse_frozen_cases` requires exactly `{"schema_version", "cases"}` at the top level and exactly `{"group_id", "task_id", "case_sha256", "expected_terminal", "repeats"}` per case; any missing or unknown key fails with the existing `{kind}_metadata_invalid` class for both `suite` and `verifier` kinds. The checked-in `efficiency_synthetic_cases.json` and `efficiency_synthetic_verifier.txt` fixtures already match these exact key sets.
- **Arm identity binding.** Accept the real producer shape: `_receipt` requires a mapping `receipt` (`missing_row_attestation` when missing or non-mapping); `receipt.source_sha256` must be a valid 64-hex string equal to `arm.source_sha256`; `subject.revision` and `subject.binary_sha256` must equal the arm's `revision` and `binary_sha256`; `receipt.daemon` must be a mapping whose `revision` and `binary_sha256` equal `subject.revision` and `subject.binary_sha256` (and therefore the arm). Optional copies `subject.source_sha256` and `receipt.daemon.source_sha256` may be absent, but when present must equal `receipt.source_sha256`. Do not require `subject.source_sha256`: `dev/harness_lab/supervisor.py::_assert_daemon_identity` returns only `revision` and `binary_sha256`, `receipt.source_sha256` is `spec.binary_sha256`, and `dev/harness_lab/ledger.py::record` sets `subject = receipt.get("daemon", {})`. Any missing `receipt.daemon` or disagreement fails with `arm_identity_mismatch`.
- **Legacy v1 outcome.** A hand-written v1 row (`subject: {}`, `receipt: {}`) passed to manifest-aware `compare_rows` fails closed with `EfficiencyError("arm_identity_mismatch")` — never a positive verdict, never `insufficient_evidence`, never a crash. `ledger.load_runs` and legacy `ledger.compare` remain unchanged and keep reading such rows.
- **Foreign-candidate policy (decided, not either/or).** A row whose `candidate` is absent or `null` is skipped because it cannot affect the manifest pair set; this includes legitimate reconciled orphan rows (`candidate: None`) and unmeasured rows with `task_id: None`. A row whose `candidate` is a string matching neither manifest arm id is refused with the new content-free code `foreign_candidate_row`. A non-string, non-null `candidate` or a non-mapping row is refused with `invalid_ledger_row`. Rows carrying a manifest arm's candidate id that are extra, duplicate or mismatched remain refused with `extra_pair`, `duplicate_pair`, `expected_terminal_mismatch` and the existing validators.
- **Admission-verified marker.** Add `"live_admission_verified": False` to `validation_receipt()`, the complete `compare_rows` receipt and `_incomplete_receipt` for every manifest class, including `synthetic_fixture`. Keep the existing `live_admission` key as the null/metadata echo of the declared authorization and budget references and document that it is declared metadata only, not admission verification. Do not imply that structural validation admitted a live run.
- **CLI exit mechanism.** The existing `dev/harness_lab/__main__.py::main` global handler catches `(HarnessError, ValueError, RuntimeError, TimeoutError, OSError)` — `EfficiencyError` subclasses `ValueError` — prints `{"ok": false, "error": "<code>"}` to stderr and returns 2. Keep the existing CLI conventions: `efficiency-validate` exits 0 only on valid structure; `efficiency-compare` exits 0 only on accepted, 2 on rejected, insufficient or any error; error output contains no traceback or local content. Prove the exit-2 path with a subprocess test rather than adding a second handler.

### Storage and migrations

None beyond test fixtures. Existing immutable ledgers are read only; no prior ledger rows,
validation records or closure history are rewritten.

### Protocol and DTOs

No production protocol/DTO change. Development-only JSON receipt fields
(`live_admission_verified`, the existing `live_admission` metadata echo and the
`foreign_candidate_row` error code) are additive and content-free. `RECEIPT_VERSION` stays
1: no strict existing consumer requires a bump (the only reader is
`dev/harness_lab/__main__.py::main` printing `validation_receipt`).

### Runtime and concurrency

Comparisons remain pure and deterministic. No new runner, retry, clock, network or
background path is added. Concurrent comparisons read immutable rows and write outputs
atomically.

### Frontend or operator surface

No frontend change. Operator-facing CLI output remains content-free JSON; documented exit
codes are accurate.

### Security and authorization

- Preserve the existing Harness Lab authorization/budget authority; do not add a parallel
  gate or perform admission during pure validation.
- Refuse symlink/path escape and strictly parse frozen metadata; keep all errors
  content-free and path-free at the stable error-code boundary.
- State the structural-only live validation boundary in README and receipts.

### Documentation and static guards

- Update `dev/harness_lab/README.md` for strict frozen metadata, malformed-ledger exit 2,
  foreign-candidate policy, identity binding, migration behavior and the explicit
  structural-only live validation boundary; keep a current dated `## Source verification`.
- Append a dated post-closure review correction to
  `plans/closure/harness-token-efficiency-and-latency-corrective/002-status.md` and note the
  corrective plan in the validation records; do not rewrite prior history.
- No production docs, generated assets or skills change unless evidence requires it; run
  planning guards after the closure/registry update.

## 7. Ordered work packages

### Work package A — Fail-closed ledger loading and strict frozen metadata

Intent: turn malformed input into stable typed refusals instead of crashes or silent
acceptance.

Required changes:

- In `compare_ledger`, wrap `ledger.load_runs(root)` and map every load-path escape
  `(OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, sqlite3.Error)`
  to `EfficiencyError("ledger_unreadable")`; `efficiency.py` imports `sqlite3` and
  `ledger.py` is not edited. In `compare_rows`, refuse `rows` that is not a `Sequence` or
  is `str`/`bytes` (for example `None` or `42`) and any non-mapping entry with
  `EfficiencyError("invalid_ledger_row")`.
- Enforce exact frozen metadata keys in `_parse_frozen_cases`: top level exactly
  `{"schema_version", "cases"}` and each case exactly
  `{"group_id", "task_id", "case_sha256", "expected_terminal", "repeats"}`; missing or
  unknown keys fail with the existing `{kind}_metadata_invalid` class for `suite` and
  `verifier` kinds. The checked-in `efficiency_synthetic_cases.json` and
  `efficiency_synthetic_verifier.txt` fixtures already match exactly.
- Add regression cases for non-object run manifests, non-object index/event rows, missing
  ledger fields, malformed JSON and `sqlite3.Error`.

Acceptance evidence:

Malformed ledger fixtures produce `EfficiencyError("ledger_unreadable")` (or
`invalid_ledger_row` for bad `rows`); the existing `__main__.main` handler catches
`ValueError` (including `EfficiencyError`), prints `{"ok": false, "error": "<code>"}` to
stderr and returns 2, so a subprocess CLI test asserts exit 2, empty stdout and a code-only
stderr. Unknown frozen keys are refused; existing 23 tests still pass.

### Work package B — Identity binding, foreign rows and admission boundary

Intent: make every identity and admission claim match what was actually checked.

Required changes:

- Strengthen `_validate_row_identity`: `_receipt` requires a mapping `receipt`
  (`missing_row_attestation` when missing/non-mapping); `receipt.source_sha256` must be a
  valid 64-hex string equal to `arm.source_sha256`; `subject.revision` and
  `subject.binary_sha256` must equal the arm's fields; `receipt.daemon` must be a mapping
  whose `revision` and `binary_sha256` equal `subject.revision` and
  `subject.binary_sha256` (and therefore the arm). Optional `subject.source_sha256` and
  `receipt.daemon.source_sha256` may be absent — the real
  `supervisor._assert_daemon_identity` emits only `revision` and `binary_sha256`, and
  `ledger.record` copies `receipt["daemon"]` into `subject` — but when present must equal
  `receipt.source_sha256`. Any missing `receipt.daemon` or disagreement fails with
  `arm_identity_mismatch`. Do not require `subject.source_sha256`.
- Define and test the legacy v1 outcome exactly: a hand-written v1 row (`subject: {}`,
  `receipt: {}`) passed through manifest-aware `compare_rows` fails with
  `EfficiencyError("arm_identity_mismatch")` — never a positive verdict, never
  `insufficient_evidence`, never a crash. `ledger.load_runs` and legacy `ledger.compare`
  stay unchanged and keep reading such rows.
- Apply the foreign-candidate policy: absent/null `candidate` rows are skipped (including
  legitimate reconciled orphan rows with `candidate: None` and unmeasured rows with
  `task_id: None`); a string candidate matching neither manifest arm is refused with the
  new content-free code `foreign_candidate_row`; a non-string, non-null candidate or
  non-mapping row is refused with `invalid_ledger_row`. Manifest-arm rows that are extra,
  duplicate or mismatched remain refused (`extra_pair`, `duplicate_pair`,
  `expected_terminal_mismatch`).
- Add `"live_admission_verified": False` to `validation_receipt()`, the complete
  `compare_rows` receipt and `_incomplete_receipt` for every manifest class (including
  `synthetic_fixture`); keep `live_admission` as the null/metadata echo and document it as
  declared metadata only. Update README/closure wording; add a test proving a fabricated
  live manifest never yields `live_admission_verified: true`.

Acceptance evidence:

Probes for missing/contradictory `receipt.daemon`/`subject` attestations fail with
`arm_identity_mismatch`; a legacy v1 row through manifest-aware `compare_rows` yields
`arm_identity_mismatch`; a string foreign-candidate row yields `foreign_candidate_row`
while absent/null-candidate rows are skipped with documented tests; validation, complete
and incomplete receipts carry `live_admission_verified: false` and fabricated live
admission metadata never yields an admission-verified claim.

### Work package C — Close the required §10 test matrix

Intent: supply the evidence the original plan required and that the closure claimed.

Required changes:

- Add focused tests for restart/reload reproducibility, duplicate compare immutability,
  concurrent comparisons with atomic output integrity, unmeasured/interrupted pair handling
  without zero, v1/`usage_unavailable` readability and comparator outcome, extra-pair
  refusal, uncached formula missing fields, and CLI error exits.
- Keep fixtures deterministic and content-free; do not add a live runner.

Acceptance evidence:

The new test classes pass alongside the existing suite; no command is claimed unrun.

### Work package D — Documentation and closure reconciliation

Intent: bring the EFF002 record and operator documentation into line with the corrected
offline behavior without claiming a live baseline.

Required changes:

- Update README source verification, append the EFF002 closure review correction and
  confirm this corrective plan's registration: it is already in roadmap §12 and
  `plans/registry.md`, and this readiness review moves it from proposed to ready in the
  plan header, roadmap §12 and registry.
- Keep the live validation records blocked with the same missing-evidence list.

Acceptance evidence:

Guards pass; README, closure and registry agree that offline validation is structural only
and live baseline remains blocked.

## 8. Failure, cancellation, restart and contention semantics

- Any malformed ledger/manifest/frozen-file input produces a stable content-free error code,
  never a traceback, partial verdict or zero observation. Non-sequence `rows` and
  non-mapping entries yield `invalid_ledger_row`; load-path escapes yield
  `ledger_unreadable`; legacy v1 rows lacking required attestations yield
  `arm_identity_mismatch`.
- A comparison is pure over immutable rows; repeating it after reload returns the identical
  receipt; concurrent readers do not mutate rows; atomic output writes cannot leave partial
  JSON.
- Unmeasured/interrupted rows remain excluded or yield `insufficient_evidence`; they are
  never converted to zero and no retry bound is changed.
- Validation performs no network, provider or subprocess work.

## 9. Compatibility and migration

- Existing scoring contract v2 and legacy `ledger.compare` remain unchanged.
- Legacy v1 and `usage_unavailable` ledger rows remain readable through the existing ledger
  APIs (`ledger.load_runs`, legacy `ledger.compare`); manifest-aware `compare_rows` fails
  closed on them with `EfficiencyError("arm_identity_mismatch")`, documented and tested
  rather than implied.
- New receipt fields (`live_admission_verified`, the `live_admission` metadata echo and the
  `foreign_candidate_row` code) are development-only and content-free; `RECEIPT_VERSION`
  remains 1; no production compatibility surface changes.
- Prior validation records are preserved; corrections are appended with dates.

## 10. Required tests

### Focused unit tests

- Every malformed-manifest and malformed-ledger shape maps to a stable `EfficiencyError`
  (including `AttributeError`-producing JSON lists, `sqlite3.Error`, non-sequence `rows`
  such as `None`/`42`, and non-object rows).
- Exact frozen suite/verifier metadata keys; unknown or missing top-level and case keys
  refused with `{kind}_metadata_invalid`.
- Missing/contradictory `subject`/`receipt.daemon` attestations refused with
  `arm_identity_mismatch`; absent optional `subject.source_sha256` and
  `receipt.daemon.source_sha256` accepted; arm-swap remains refused; absent/null candidate
  skipped and a string foreign candidate refused with `foreign_candidate_row`.
- Existing manifest, scoring, duration, missing-vs-zero, cache-write-unavailable and receipt
  tests pass; `validation_receipt`, complete and incomplete comparison receipts carry
  `live_admission_verified: false` for both synthetic and live-classified manifests, and
  fabricated live admission is never labeled verified.
- Uncached formula missing fields and extra-pair rows refuse or yield the documented typed
  outcome.

### Integration tests

- Synthetic fixture CLI path still validates and compares end to end; receipt remains
  content-free, deterministic and non-eligible.
- Subprocess CLI error paths (missing manifest, invalid manifest JSON, malformed ledger
  index/run manifest, non-mapping ledger rows) exit 2 with empty stdout, stderr containing
  only `{"ok": false, "error": "<code>"}`, and no traceback or path/content leakage.
- Existing legacy CLI/scoring/ledger test modules pass unchanged.

### Restart and recovery tests

- Reload immutable rows in a fresh process/ledger instance and reproduce the same verdict
  and receipt; duplicate comparisons do not mutate rows.
- Unmeasured/interrupted/unresolved rows remain excluded/insufficient and never appear as
  zero.

### Contention and cancellation tests

- Concurrent read-only comparisons produce identical receipts; atomic output replacement
  leaves valid JSON and no partial file.
- A cancelled/dropped simulated trial is represented through existing fixture/ledger
  semantics without zero usage; no live runner is added.

### Security and negative tests

- Path traversal, absolute paths, symlinked frozen paths, duplicate JSON keys and
  content-bearing forbidden fields remain refused.
- Error/receipt output contains no prompt, tool, verifier, credential, environment or path
  content.
- Synthetic fixtures cannot validate as live-eligible or close as a baseline.

### Migration and compatibility tests

- Hand-written v1 ledger rows and `usage_unavailable` rows remain readable through
  `ledger.load_runs` without rewriting; legacy `ledger.compare` behavior is unchanged.
- Manifest-aware comparison of a hand-written v1 row (`subject: {}`, `receipt: {}`) fails
  with `EfficiencyError("arm_identity_mismatch")`, never a positive verdict,
  `insufficient_evidence` or crash.
- Default scoring contract version, reason vocabulary and existing fixture ledgers are
  unchanged.

## 11. Required verification commands

```bash
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest dev.harness_lab.tests.test_efficiency -v
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest dev.harness_lab.tests.test_scoring dev.harness_lab.tests.test_ledger dev.harness_lab.tests.test_improve dev.harness_lab.tests.test_measurement_budget dev.harness_lab.tests.test_campaign_authorization dev.harness_lab.tests.test_cli -v
PYTHONDONTWRITEBYTECODE=1 python3 -m compileall -q dev/harness_lab
git diff --check
scripts/verify.sh quick
```

`scripts/verify.sh scoped` is not a required command for this Python-only corrective: its
nextest sweep aborts on two pre-existing `agent::registry` built-in-count tests unrelated to
Harness Lab. If run anyway, record those two failures as expected baseline outcomes rather
than claiming a green run or a regression. No live baseline or provider command is part of
this corrective.

## 12. Documentation updates

- `dev/harness_lab/README.md`: strictness, error exits, identity binding, foreign-row
  policy, migration and structural-only admission marker; dated source verification.
- `plans/closure/harness-token-efficiency-and-latency-corrective/002-status.md`: append the
  2026-12-24 review correction and link EFF005; status remains blocked.
- `plans/validation/harness-token-efficiency-and-latency-corrective/measurement-preregistration.md`
  and `paired-baseline.md`: note that offline structural validation is not live admission;
  remain blocked with the same missing evidence.
- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md` and
  `plans/registry.md`: EFF005 is already registered; after this readiness review its status
  is `ready` (plan header `ready for handoff`), not proposed.
- No production docs, skills or generated assets unless guard evidence requires it; re-bank
  any changed budget only through its sanctioned script.

## 13. Acceptance criteria

1. All malformed ledger/manifest/frozen inputs produce stable content-free refusals; no
   traceback or exit 1 escape for the covered malformed shapes; CLI error exits are 2.
2. Frozen suite/verifier metadata rejects unknown or missing keys; identity validation
   covers `receipt.daemon`/subject agreement, requires `receipt.source_sha256`, accepts
   absent optional `subject.source_sha256`/`receipt.daemon.source_sha256`, and fails closed
   with `arm_identity_mismatch`; legacy v1 rows fail with `arm_identity_mismatch` in
   manifest-aware comparison while remaining readable through `ledger.load_runs` and
   legacy `ledger.compare`.
3. Foreign-candidate row handling is explicit, documented and tested: absent/null
   candidates are skipped; a string candidate matching no manifest arm is refused with
   `foreign_candidate_row`; extra/duplicate rows for manifest arms remain refused.
4. Live validation output never claims admission verification: `validation_receipt`,
   complete and incomplete comparison receipts include `live_admission_verified: false`;
   `live_admission` is a declared-metadata echo only; actual admission remains with the
   existing budget/campaign gates and the live baseline remains blocked.
5. Every previously missing §10 test class (restart, contention/atomic output,
   cancellation/unmeasured, migration, extra pair, CLI errors, uncached missing field) exists
   and passes.
6. Legacy Harness Lab modules (`ledger.py`, `scoring.py`, `improve.py`, `budget.py`,
   `campaign_authorization.py`), default score contract v2, `ledger.compare` and existing
   suite behavior remain unchanged; `RECEIPT_VERSION` stays 1.
7. Documentation, closure correction, roadmap and registry agree; guards pass; all command
   results are recorded without unrun claims.

## 14. Stop conditions

Stop and report rather than improvise when:

- a fix would require changing production code, a production schema/protocol, legacy
  scoring/ledger semantics or the default score contract;
- live authorization or admission would need to be invented, reused or treated as verified
  by offline validation;
- malformed-ledger refusal cannot be made total without changing legacy ledger behavior;
  record the exact boundary instead of weakening a contract;
- scope would expand into a live runner, autonomous optimization or a new authorization
  system.

## 15. Closure evidence required

- Corrective closure record at
  `plans/closure/harness-token-efficiency-and-latency-corrective/005-status.md`.
- Requirement-to-evidence matrix for §13 and every finding above.
- Exact commands and results, separating offline tests from the still-blocked live baseline.
- Confirmation of unchanged legacy modules/contracts and content-free probes for fabricated
  admission and malformed input.
- Updated README/closure/validation/roadmap/registry and dated source verification.

## 16. Handoff notes

- Start from the current working tree on baseline `923d39792a225466b3bba12f9009cfff4363a374`;
  do not commit unless the owner asks.
- Preserve all prior user changes and historical validation records.
- Treat “validation is not admission” as a hard invariant: make it explicit in output and
  tests rather than adding live I/O to the pure validator.
- `ledger.py` is not edited; all load-path mapping lives in `efficiency.py::compare_ledger`,
  and `ledger.load_runs`/legacy `ledger.compare` behavior is protected by regression tests
  rather than changed.
- The live producer shape is authoritative: `supervisor._assert_daemon_identity` returns
  `{revision, binary_sha256}`, `receipt["source_sha256"] = spec.binary_sha256`, and
  `ledger.record` sets `subject = receipt["daemon"]`. Do not require
  `subject.source_sha256`.
- `__main__.main` already maps `ValueError` (including `EfficiencyError`) to stderr JSON and
  exit 2; prove it with a subprocess test rather than adding a second handler.
- The live baseline remains separate and requires fresh explicit authorization and an
  admitted budget; EFF005 cannot unblock EFF002's live criterion.

## Source verification

**2026-12-24** — read-only review of the working tree at baseline
`923d39792a225466b3bba12f9009cfff4363a374`: checked
`dev/harness_lab/efficiency.py` (`validate_manifest`, `load_manifest`,
`compare_rows`, `compare_ledger`, `_parse_frozen_cases`,
`_validate_row_identity`, `_live_authorization`, `_budget_reference`),
`dev/harness_lab/ledger.py` (`load_runs`, `_load_indexed_run`),
`dev/harness_lab/__main__.py`, `dev/harness_lab/tests/test_efficiency.py`,
`dev/harness_lab/README.md`, EFF002 closure/validation records and the original plan;
reproduced the malformed-ledger `AttributeError` probe and ran the planning guards and
reading checks. No code changes, no live baseline, no provider or authorization/budget
command was run.

**2026-12-24 (readiness review)** — re-checked this plan against the working tree before
handoff: `dev/harness_lab/efficiency.py` (`compare_rows`, `compare_ledger`,
`_parse_frozen_cases`, `_validate_row_identity`, `validation_receipt`,
`_incomplete_receipt`, `RECEIPT_VERSION = 1`, no `sqlite3` import),
`dev/harness_lab/ledger.py` (`load_runs` calling `_verify_sqlite_index`, `record` setting
`subject = receipt.get("daemon", {})`), `dev/harness_lab/supervisor.py`
(`_assert_daemon_identity` returning only `revision`/`binary_sha256`; receipt
`source_sha256 = spec.binary_sha256`), `dev/harness_lab/__main__.py::main` (global
`except (HarnessError, ValueError, ...)` printing stderr JSON and returning 2), and the
frozen fixture key sets (`efficiency_synthetic_cases.json`,
`efficiency_synthetic_verifier.txt`). Corrected the plan with the decided error mapping,
exact metadata keys, identity binding, foreign-candidate policy, admission marker, CLI
exit mechanism and verification/closure paths; moved it to `ready for handoff`. No code
changes, live baseline or provider/authorization/budget command was run.
