# Efficiency Measurement Pre-registration — EFF002

Status: **blocked** — no live pre-registration is frozen and no live run is authorized.

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Implementation plan: `plans/implementation/harness-token-efficiency-and-latency-corrective/002-efficiency-measurement-preregistration-and-paired-baseline.md`

## 1. Boundary

This record exists so the EFF002 closure does not claim a live pre-registration
that was never created. The offline validator and comparator at
`dev/harness_lab/efficiency.py` are implemented, but no live experiment manifest
has been frozen because the required live admission is absent:

- no fresh explicit authorization for this experiment has been recorded (the
  manifest requires `authorization.fresh_explicit = true`, an authorization
  reference and path, and the SHA-256 of the referenced bytes);
- no admitted budget policy reference/digest is recorded for this experiment;
- no live suite/verifier pair with matching frozen v1 case metadata, route/model,
  request settings, repeats and frozen command has been selected and validated;
- no live ledger receipt producer was found that supplies all the identity
  attestations the comparator requires (`provider_route`, `provider_model`,
  `request_settings_sha256`, `verifier_sha256`), so a live identity cannot be
  bound without new measured evidence.

An old Harness Lab self-improvement authorization is not reused, revived or
reinterpreted for this experiment.

## 2. What exists offline

- Strict validator and paired comparator: `dev/harness_lab/efficiency.py`
  (`validate_manifest`, `compare_ledger`, allowlisted token formulas,
  content-free receipts).
- CLI commands: `efficiency-validate` and `efficiency-compare` in
  `dev/harness_lab/__main__.py`.
- Synthetic mechanics fixture under `dev/harness_lab/fixtures/` with
  `experiment_kind = "synthetic_fixture"` and `campaign_eligible = false`.
  It proves validator/comparator mechanics only; it is **not** a baseline, a
  pre-registration of live behavior, or quality evidence.
- Focused tests: `dev/harness_lab/tests/test_efficiency.py` (23 tests passing
  offline as recorded in the EFF002 closure record).

## 3. Required fields before any live run

| Manifest area | Required live value | Current status |
|---|---|---|
| `arms.baseline` / `arms.candidate` | candidate ids, revisions, source and binary SHA-256 | not frozen |
| `suite` | repo-root-relative suite and verifier paths, SHA-256 digests, matching v1 case metadata | not selected |
| `pairs` | exact group/suite/case/repeat identities and expected terminals | not frozen |
| `route_model` / `request_settings_sha256` | concrete provider route, model and settings digest | not selected |
| `metrics` | predeclared token formulas and acceptance criterion | not frozen |
| `authorization` | fresh explicit reference, path, SHA-256, `fresh_explicit: true` | **absent** |
| `budget` | admitted budget policy path and SHA-256 | **absent** |
| frozen live command | exact command copied verbatim into the execution record | **absent** |

`sum(cache_write_tokens)` can only be optional because the current ledger does
not persist cache-write usage; a required cache-write metric is refused.

## 4. Next step

Only after fresh explicit authorization and an admitted budget are supplied may
a live manifest be frozen, validated with:

```bash
python3 -m dev.harness_lab efficiency-validate --manifest <manifest.json>
```

and the authorized baseline command recorded verbatim in
`plans/validation/harness-token-efficiency-and-latency-corrective/paired-baseline.md`.

## Source verification

**2026-12-24** — checked `dev/harness_lab/efficiency.py` (`validate_manifest`,
`compare_ledger`, `_live_authorization`, `_budget_reference`),
`dev/harness_lab/__main__.py` (efficiency CLI handlers),
`dev/harness_lab/fixtures/efficiency_synthetic_manifest.json` and
`dev/harness_lab/tests/test_efficiency.py`. Ran
`python3 -m unittest dev.harness_lab.tests.test_efficiency -v` (23 passed) and
inspected the ledger writer; no live provider or measurement command was run.
