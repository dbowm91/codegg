# Harness Token Efficiency and Latency Corrective Milestone 002 — Efficiency measurement pre-registration and paired baseline

Status: blocked

Closure record: `plans/closure/harness-token-efficiency-and-latency-corrective/002-status.md`

Repository baseline: `923d39792a225466b3bba12f9009cfff4363a374`

Source roadmap:

- `plans/subsystems/harness-token-efficiency-and-latency-corrective-addendum.md#7-milestones` (EFF002)

Long-term requirements:

- `plans/000-long-term-specification.md#29-system-invariants`
- `plans/000-long-term-specification.md#28-observability`
- `plans/000-long-term-specification.md#47-correctness-before-transparent-magic`
- `plans/003-planning-process.md`

Applicable ADRs:

- None for the development-only Harness Lab extension. The existing Harness Lab
  authorization and budget gates remain authoritative. If a production protocol, storage or
  provider change is needed, stop and register an ADR in the owning subsystem.

Primary class: infrastructure

## 1. Objective

Extend `dev/harness_lab` with a versioned pre-registration manifest/validator and a paired
token-efficiency comparison, and record a fresh-authorized baseline receipt for the current
harness, so EFF003 and EFF004 can be judged by predeclared correctness and token-efficiency
criteria without touching production behavior.

## 2. Why this milestone is ready

No hard dependency. The development-only Harness Lab already provides the stable interfaces
this milestone consumes:

- versioned, pure scoring in `dev/harness_lab/scoring.py` (including a strict
  `contract_from_mapping`, protected controls, `insufficient_evidence` and the rule that
  missing measurements are never zero);
- immutable ledger recording, expected-terminal resolution, paired identity checks and
  optional token fields in `dev/harness_lab/ledger.py`;
- paired-trial scoring helpers and protected-control classification in
  `dev/harness_lab/improve.py` and `dev/harness_lab/autonomy_run.py`;
- fail-closed provider budget admission in `dev/harness_lab/budget.py` and campaign
  authorization preflight in `dev/harness_lab/campaign_authorization.py`;
- command dispatch in `dev/harness_lab/__main__.py` and the existing unit-test suite under
  `dev/harness_lab/tests/`.

The offline implementation can start now. The live baseline receipt is gated on **fresh
explicit authorization and an admitted budget**; absence of that authorization is a stop
condition for the live step, not a reason to substitute a fixture or borrow the Harness Lab
self-improvement line's authorizations.

## 3. Current implementation evidence

At baseline `923d39792a225466b3bba12f9009cfff4363a374`:

- `dev/harness_lab/scoring.py` implements `SCORE_CONTRACT_VERSION = 2`. Its
  `default_contract()` accepts only `correctness.pass_rate`; `reliability.success_rate`
  and `efficiency.duration_ms` are advisory, and `control.no_regression` is protected.
  `contract_from_mapping` parses an explicitly versioned contract and `score_candidate`
  supports criteria that declare `improvement_accepts`, with protected regressions
  rejecting first and missing required observations yielding `insufficient_evidence`.
- `dev/harness_lab/ledger.py` records content-free immutable rows keyed by candidate,
  task/case identity, group, repeat and suite digest, with optional `input_tokens`,
  `output_tokens`, `cached_tokens`, `reasoning_tokens` and named
  `usage_unavailable` reasons. Its `compare` function refuses duplicate or incomplete
  pairs, mismatched suite/case/group identity, and returns measured token aggregates, but it
  does not score token criteria against a pre-registered contract. Its pair identity fields
  include revision, so it is **not** sufficient by itself for a cross-revision
  baseline/candidate efficiency comparison.
- `dev/harness_lab/improve.py::score_candidate_trials` maps paired rows to the four
  default observations and protected controls; `dev/harness_lab/autonomy_run.py::compare_runs`
  scores recorded autonomy runs under the default contract. Neither emits token-efficiency
  observations or validates a pre-registration manifest.
- `dev/harness_lab/budget.py` admits live budget policies fail-closed before provider work,
  and `campaign_authorization.py` owns existing campaign authorization checks. The
  Harness Lab self-improvement roadmap records consumed live starts and exhausted
  authorizations that this milestone must not reuse.
- Existing tests in `dev/harness_lab/tests/` cover `test_scoring`, `test_ledger`,
  `test_measurement_budget`, `test_campaign_authorization`, `test_improve`,
  `test_autonomy_run`, `test_cli` and related controller paths.

**Why existing verification missed it.** The default v2 contract is deliberately
correctness-only, so existing scoring tests assert that an efficiency-only improvement is
rejected. Ledger tests assert pairing and unavailable-usage handling but do not bind a
pre-registration artifact or compare token criteria for acceptance. There is no versioned
manifest that freezes the suite/verifier digests, route, settings, repeats, authorization
and budget before measurement, and no comparator that both refuses mismatched/incomplete
pairs and accepts a predeclared token criterion only when correctness and protected controls
hold.

## 4. Invariants that must not regress

- **Correctness first.** A protected-control regression always rejects; a correctness
  regression on any paired trial blocks efficiency acceptance. Acceptance in this profile
  requires a predeclared token criterion to improve while correctness and protected controls
  hold.
- **Duration remains advisory.** No duration criterion may accept or block a candidate in
  this profile; duration is measured and reported only.
- **Missing metrics are not zero.** A token metric is measured only when both arms report
  every required field for every expected paired trial. A missing value yields
  `insufficient_evidence`, never `0`. A reported zero is a real value and remains
  distinguishable from absence; optional cache-write/uncached metrics that are unavailable
  remain unavailable.
- **Default contract v2 is unchanged.** Existing qualification, optimization and autonomy
  scoring behavior and `default_contract()` remain byte/semantics compatible. The new
  efficiency profile is explicit and versioned in a pre-registration.
- **Pairing is exact and complete.** Only matching group/suite/case/repeat pairs count;
  incomplete pairs, duplicate conflicting rows, route/settings/verifier/suite mismatches and
  unverifiable identities are refused. Baseline and candidate code identities may differ
  only as declared in the manifest.
- **Authorizations are fresh and bounded.** No command reuses, revives or reinterprets a
  Harness Lab self-improvement authorization. Live work is admitted through the existing
  budget/campaign gates and recorded with its authorization reference.
- **Content-free records.** Pre-registrations, validation records, ledgers and comparison
  receipts contain no prompts, tool/verifier output, file contents, credentials, headers or
  server configuration—only identifiers, digests, bounded settings, counts and decisions.
- **Deterministic fixtures are mechanics tests only.** A synthetic fixture proves the code
  paths and is marked non-campaign-eligible; it cannot serve as an authorized baseline or
  live quality evidence.

## 5. Scope

### In scope

- A versioned pre-registration manifest shape and strict validator under
  `dev/harness_lab/` (for example, a new `efficiency.py` module; exact file split is a
  local implementation choice).
- A paired efficiency comparator that consumes existing immutable ledger rows, validates
  them against the manifest and emits a content-free receipt with measured values,
  availability reasons and a `scoring.ScoreContract` verdict.
- A documented CLI path for validating pre-registrations and comparing recorded arms,
  without changing existing `evaluate`, `compare`, `qualify`, `autonomy-compare` or
  `autonomy-rescore` semantics.
- Deterministic unit and CLI tests, including synthetic fixtures that never claim live
  eligibility.
- One fresh-authorized baseline acquisition using the existing authorized live run path,
  recorded under `plans/validation/harness-token-efficiency-and-latency-corrective/`, plus
  the closure record.

### Explicitly out of scope

- Any production Rust, provider, prompt, tool or protocol change.
- Replacing or broadening the Harness Lab controller, live runners, budget gate or campaign
  authorization system.
- Making duration accepting, a wall-clock gate, or a latency acceptance campaign.
- Changing default score contract v2 or weakening protected negative controls.
- Reusing or reviving existing self-improvement authorizations.
- A latency benchmark, new provider routes, UI work or autonomous candidate proposal.

## 6. Required production changes

### Core/domain

This milestone is development tooling only; it changes no production Rust crate.

Implement in `dev/harness_lab`:

1. **Pre-registration manifest and validator.** Define a versioned (schema-versioned) JSON
   manifest with strict unknown-key rejection. Required content (names may be idiomatic,
   but the semantics are fixed):
   - experiment identity/title and a declared source classification
     (`live` vs `synthetic_fixture`; fixture records are explicitly non-campaign-eligible);
   - baseline and candidate arm declarations: exact subject revision and binary/source
     digests, with the candidate allowed to differ from baseline in code identity;
   - frozen suite and verifier paths plus SHA-256 digests, group/case identities and
     repeat count (every expected `(group, suite, case, repeat)` pair derivable and unique);
   - provider route and model identifier, plus request-affecting settings (bounded values or
     canonical digests) that must match across arms;
   - predeclared score contract version 2 mapping and token metric definitions, including at
     least one token criterion that may accept; correctness criteria are gating and
     non-accepting; duration criteria are non-accepting and non-blocking; a protected
     `control.no_regression` criterion is present; unknown criteria, missing required
     correctness/control criteria, duplicate ids or invalid directions are rejected;
   - explicit token aggregation formulas over reported usage fields (for example sum across
     complete paired trials of `input_tokens + output_tokens`, or a declared optional
     cached/input metric), with the exact direction (lower/higher is better) and field
     availability rules;
   - fresh authorization reference and budget-policy digest/path for live records; a
     fixture manifest uses a clearly marked synthetic classification and cannot validate as
     live-eligible;
   - no content-bearing keys; descriptions are digests or bounded non-secret settings.
2. **Validator behavior.** Refuse missing/extra keys, unsupported versions, empty repeat
   sets, duplicate pair keys, mismatched suite/verifier digests, undeclared/unknown criteria,
   duration acceptance, absent/ambiguous protected control, correctness criteria that accept
   or fail to block regressions, missing token criterion, invalid metric formula and
   live-eligible records lacking authorization/budget fields. Validation is pure and
   deterministic; it performs no I/O beyond reading the explicitly supplied manifest and
   referenced frozen-suite metadata.
3. **Paired efficiency comparator.** Consume immutable ledger rows for the two named arms
   and the manifest. Pair only exact
   `(group_id, suite_sha256, case_sha256/task_id, repeat)` keys over the full expected set;
   refuse missing/extra/duplicate pairs, mismatched suite/verifier digests, route/model or
   settings disagreements, and an arm whose recorded identity contradicts the manifest.
   Reuse the existing expected-terminal and protected-control semantics; do not infer
   controls by failure text. Unlike the legacy same-revision `ledger.compare`, the baseline
   and candidate revisions/digests may differ as declared, while all other identity fields
   must match. Do not change `ledger.compare`'s existing behavior.
4. **Token observations and decision.** For each predeclared token metric, aggregate only
   when every paired trial on both arms reports all required fields; otherwise emit an
   unmeasured `scoring.Observation` and let the contract return `insufficient_evidence`.
   Preserve reported zero as a measured value and named absence as unavailable. Build the
   correctness, protected-control, token and advisory-duration observations and call
   `scoring.score_candidate` with the predeclared contract. Do not alter
   `default_contract()`; if a new named profile helper is added, it must construct an
   explicit contract through the existing version-2 parser.
5. **Content-free receipt.** Emit measured values, identities/digests, paired counts,
   unavailable-metric reasons, authorization/budget references and verdict. Never copy raw
   prompts, tool results, verifier output, credentials or environment values into the
   receipt, pre-registration record or new ledger fields.

### Storage and migrations

Use the existing immutable ledger format and validation records. Do not rewrite prior
ledger rows, manifests or closure records. New records may add a sidecar content-free
pre-registration/baseline document under
`plans/validation/harness-token-efficiency-and-latency-corrective/`. If the implementation
finds that the live baseline cannot be recorded without changing a production protocol or a
persisted production schema, stop.

### Protocol and DTOs

No production protocol or DTO change. Any new `dev/harness_lab` dataclass/JSON shape is
development-only, versioned and strict.

### Runtime and concurrency

Pure offline comparison over immutable rows: deterministic, no clock/random/network in the
scoring path. Live baseline acquisition uses the existing authorized Harness Lab run path
and budget gate; cancellation/unmeasured trials follow existing retry bounds and are never
scored as zero.

### Frontend or operator surface

A documented CLI entry point under `dev/harness_lab` (for example a dedicated
`efficiency-compare` subcommand) and readable output in existing report style: verdict,
reasons, measured values and unavailable reasons, without dumping raw content.

### Security and authorization

- Reuse `budget.py` admission and existing campaign authorization evidence; do not create a
  weaker parallel authorization path.
- No secret or user content in manifests, receipts or validation records; route/settings
  descriptors are non-secret and bounded.
- A fixture run remains classified as synthetic and cannot satisfy the live-baseline
  closure condition.
- If authorization is absent or expired, stop before any provider request and record the
  plan as blocked.

### Documentation and static guards

- Update `dev/harness_lab/README.md` with the pre-registration shape, validation and
  comparison commands, token-metric availability rules, correctness/duration policy and the
  fresh-authorization requirement.
- Write `plans/validation/harness-token-efficiency-and-latency-corrective/measurement-preregistration.md`
  and `.../paired-baseline.md` (or clearly named equivalents) as content-free execution
  records with dated `## Source verification` notes.
- No production documentation or generated asset changes are expected.

## 7. Ordered work packages

### Work package A — Versioned manifest and strict validator

Intent:

Make the experiment's identities, frozen inputs, route/settings, repeats, authorization
requirements and acceptance criteria immutable before any measurement.

Required changes:

- Add the pre-registration manifest shape and strict validator under `dev/harness_lab`.
- Reject malformed/unknown fields, unsupported versions, incomplete pair definitions,
  invalid score contracts (including duration acceptance), missing correctness/protected
  controls, missing token criterion and live-eligible manifests without authorization/budget
  references.
- Keep fixture-classified manifests clearly non-campaign-eligible.

Acceptance evidence:

Unit tests in `dev/harness_lab/tests/test_efficiency.py` (or equivalent) cover valid live
and fixture manifests and each rejection case; validation output contains only digests and
metadata.

### Work package B — Paired token comparator and score integration

Intent:

Compute a correctness-gated token-efficiency verdict over recorded immutable pairs without
changing default contract v2 or existing comparison commands.

Required changes:

- Implement composite-key pairing and manifest/row identity checks, refusing incomplete or
  mismatched arms while allowing manifest-declared baseline/candidate revision differences.
- Reuse expected-terminal and protected-control classification and call
  `scoring.score_candidate` with the predeclared contract.
- Emit token observations only when every required pair reports every required field;
  report unavailable reasons otherwise. Keep zero distinct from missing.
- Ensure duration is advisory and reported with its measured value/availability.

Acceptance evidence:

Tests cover complete pairs, missing pairs, duplicate rows, mismatched route/settings/suite/
verifier, baseline vs candidate revisions, successful token acceptance with correctness
held, protected-control regression rejection, correctness-regression rejection, no token
improvement rejection, faster-duration-only rejection, slower-duration-with-token-gain
acceptance (advisory), and unmeasured token fields yielding `insufficient_evidence`.

### Work package C — CLI, fixtures and regression preservation

Intent:

Expose the contract through a documented offline command and prove fixture mechanics
without presenting fixtures as live evidence.

Required changes:

- Add a CLI subcommand/path for validation/comparison consistent with
  `dev/harness_lab/__main__.py` help and exit conventions.
- Add deterministic fixtures/tests that exercise the mechanics end to end and carry the
  existing synthetic/non-eligible markers.
- Verify existing `evaluate`, `compare`, `autonomy-compare`, `autonomy-rescore`,
  scoring and ledger behavior are unchanged.

Acceptance evidence:

Focused CLI tests pass; existing Harness Lab test modules pass; receipt contains measured
values and unavailable reasons and no raw prompts/tool content/secrets.

### Work package D — Authorized baseline acquisition and closure

Intent:

Record the real baseline that EFF003 and EFF004 will compare against.

Required changes:

- Obtain fresh explicit authorization and an admitted budget (using the existing gates).
- Freeze the live pre-registration before running; run only the exact authorized command
  recorded in it through the existing live path; record ledger identities, digests,
  authorization/budget references, measured baseline token values/availability and the
  command in `paired-baseline.md`.
- If authorization or usable metrics are unavailable, stop blocked and record that state;
  do not fabricate a baseline.
- Write closure evidence and update registry only after the baseline receipt exists.

Acceptance evidence:

A readable content-free pre-registration and baseline record name the frozen suite/verifier
digests, route/model, settings, repeats, authorization and budget admission, ledger rows and
measured baseline values; closure links them.

## 8. Failure, cancellation, restart, and contention semantics

- Validation and comparison are pure/deterministic and may be rerun freely; duplicate or
  conflicting artifacts are refused rather than overwritten.
- An unmeasured live trial (`infrastructure_error`, `interrupted_unknown` or a usage
  gap) is excluded under existing ledger rules and retried only within the recorded
  measurement-retry bound; it is never scored as zero. A pair that exhausts retries remains
  unmeasured and yields `insufficient_evidence`.
- A crash during a live run leaves immutable ledger rows; a resume uses the existing
  ledger/reconciliation path and must not mint a fresh budget or authorization.
- Concurrent comparisons read immutable rows; output writes use atomic replacement like
  existing ledger helpers, never partial JSON.
- Cancellation after a provider call still follows existing budget/usage accounting; no
  unrecorded token spend is treated as zero.

## 9. Compatibility and migration

- No production compatibility surface changes. Existing Harness Lab commands and default
  contract v2 retain their behavior.
- Existing ledger schema versions stay readable; new pre-registrations reference existing
  immutable rows rather than rewriting them. If a new optional field is needed, it must be
  additive and versioned; otherwise stop.
- Fixture-classified records remain clearly non-eligible; prior Harness Lab
  self-improvement runs and authorizations are historical evidence only.
- Rollback is development-only: remove or disable the new CLI/comparator without affecting
  production or prior ledgers.

## 10. Required tests

### Focused unit tests

- Manifest validator accepts a complete live record and a fixture record; rejects each
  missing/unknown key, wrong version, duplicate/incomplete expected pairs, mismatched
  suite/verifier digest, missing repeats, route/settings absence, invalid score contract,
  duration acceptance, correctness acceptance, missing protected control, no token criterion
  and missing authorization/budget for live eligibility.
- Contract construction uses version 2 and never mutates `default_contract()`; default v2
  still rejects an efficiency-only improvement.
- Comparator pairing rejects incomplete pairs, duplicate rows, mismatched group/case/suite/
  verifier/route/settings, unverifiable identities and candidate/baseline identity
  contradictions; it accepts distinct manifest-declared revisions/digests.
- Token metrics: sum/aggregate correct values; missing input/output on any pair gives
  unmeasured; reported zero stays zero; cached/uncached/cache-write fields remain
  unavailable when unreported; inconsistent derived counts are refused.
- Decision tests: protected control regression rejects; correctness regression rejects;
  token improvement with correctness held accepts; no token improvement rejects; duration
  faster alone rejects; duration slower with token gain still accepts (advisory); missing
  pair/metric returns `insufficient_evidence` with no numeric score.
- Receipt/pre-registration are content-free (no prompt/tool/verifier content or secrets),
  include measured values next to verdict, and mark fixtures non-campaign-eligible.

### Integration tests

- End-to-end fixture run through the new CLI path and existing fixture ledger, producing a
  receipt with measured values, unavailable reasons and non-eligible classification.
- Existing `evaluate`, `compare`, `autonomy-compare` and `autonomy-rescore` CLI tests
  continue to pass; existing scoring and ledger behavior unchanged.

### Restart and recovery tests

- Reload immutable ledger rows after process restart and reproduce the same comparison
  verdict; duplicate compare invocation does not mutate rows.
- An unmeasured/interrupted pair remains excluded/retried under the existing bound and never
  appears as a zero observation.

### Contention and cancellation tests

- Concurrent read-only comparisons of the same ledger produce identical receipts and do
  not corrupt atomic outputs.
- Cancel/drop a simulated live trial before observation according to existing fixture
  semantics; verify no zero is recorded and the retry bound is respected.

### Security and negative tests

- Malformed manifests, path traversal in referenced paths, invalid settings shapes and
  attempts to embed content/credentials in forbidden fields are refused.
- No secret values appear in validation errors, receipts or validation records.
- A synthetic fixture cannot validate or close as an authorized live baseline.

### Migration and compatibility tests

- Prior ledger rows (including v1 rows and rows with `usage_unavailable`) remain readable
  and comparable without rewriting.
- Existing default score contract version and reason vocabulary stay unchanged; an
  unsupported contract version is refused.

## 11. Required verification commands

Run from the repository root after implementation. Record every invocation and actual
result; never claim an unrun command.

```bash
python3 -m unittest dev.harness_lab.tests.test_efficiency -v
python3 -m unittest dev.harness_lab.tests.test_scoring dev.harness_lab.tests.test_ledger dev.harness_lab.tests.test_improve dev.harness_lab.tests.test_measurement_budget dev.harness_lab.tests.test_campaign_authorization dev.harness_lab.tests.test_cli -v
python3 -m compileall -q dev/harness_lab
git diff --check
scripts/verify.sh scoped
```

The authorized live baseline is run only after fresh explicit authorization and an admitted
budget are recorded in the pre-registration, through the exact command frozen there. That
command is copied verbatim into `paired-baseline.md` with its exit status and ledger
receipt identities. Do not run any live provider command from offline verification, and do
not substitute a fixture command for the baseline.

If tests require a different module path because the implementation places the comparator
in another development-only module, keep the focused test module name and update §10/§11
together in the implementation record rather than silently omitting tests.

## 12. Documentation updates

- `dev/harness_lab/README.md`: document pre-registration manifest/validation, token
  criteria and availability semantics, correctness/duration policy, content-free records,
  CLI examples, fixture non-eligibility and the fresh-authorization gate.
- `plans/validation/harness-token-efficiency-and-latency-corrective/measurement-preregistration.md`
  (planned): the frozen live experiment record with digests, route, settings, repeats,
  criteria, authorization reference, budget digest and exact command; dated source
  verification.
- `plans/validation/harness-token-efficiency-and-latency-corrective/paired-baseline.md`
  (planned): baseline ledger identities, measured values/unavailability, command result and
  eligibility classification; dated source verification.
- No production architecture doc or skill is changed unless the implementation unexpectedly
  alters a production contract; that would trigger a stop condition.

## 13. Acceptance criteria

Externally observable or contract-level statements:

1. A versioned pre-registration manifest and validator exist; valid live records are
   accepted and malformed, incomplete, mismatched or non-eligible records are refused with
   stable errors.
2. Pairing uses exact group/suite/case/repeat identity, refuses incomplete/mismatched pairs,
   validates arm identity against the manifest and allows only the manifest-declared
   baseline/candidate code identity difference.
3. Correctness and protected controls gate acceptance; at least one predeclared token
   criterion accepts only when those controls hold; duration is reported advisory and cannot
   accept or block; missing metrics give `insufficient_evidence` with no numeric score.
4. Default score contract v2 and all existing Harness Lab commands retain their behavior.
5. Deterministic fixtures prove mechanics and are explicitly non-campaign-eligible; records
   and receipts are content-free and report measured values next to verdicts.
6. Fresh explicit authorization and an admitted budget are recorded for the baseline; no
   Harness Lab self-improvement authorization is reused or revived.
7. An authorized baseline receipt exists under the validation path, or the plan is stopped
   as blocked with the missing authorization/budget/metric stated rather than fabricated.
8. §11 checks pass or every failure is reported with its actual result.

## 14. Stop conditions

The agent must stop and report rather than improvise when:

- fresh explicit live authorization or an admitted budget is absent, expired or unusable;
- satisfying the baseline requires reusing, reviving or reinterpreting a Harness Lab
  self-improvement authorization;
- provider-reported token usage needed by the predeclared metric is unavailable; do not
  estimate, infer or replace it with zero—record `insufficient_evidence` or block;
- a production protocol, storage schema or provider change would be required to record the
  experiment;
- preserving default contract v2 or existing protected controls would be weakened, or
  existing `compare` semantics would need to change to make the new comparison pass;
- the manifest cannot bind a required identity (suite/verifier digest, route/model, settings
  or arm revision) because the recorded evidence does not carry it;
- scope would expand into a new live runner, autonomous optimization or latency-acceptance
  campaign.

## 15. Closure evidence required

The closure record must live at
`plans/closure/harness-token-efficiency-and-latency-corrective/002-status.md` and contain:

- a requirement-to-evidence matrix covering §13 and the pre-registration/comparison tests;
- exact changed development files and confirmation that no production code, production
  schema, protocol or provider behavior changed;
- actual command outputs from §11, clearly separating offline mechanics tests from the
  authorized live baseline;
- links to the content-free pre-registration and baseline validation records, including
  suite/verifier digests, route/model, settings, repeats, authorization reference, budget
  admission, exact command and ledger identities;
- the measured baseline token values and explicit unavailable fields; no zero substitutions;
- confirmation that default contract v2 and existing Harness Lab tests/commands are
  unchanged;
- any unresolved findings stated as findings;
- roadmap disposition and registry status update;
- a dated `## Source verification` note naming the checked baseline/tree and the commands
  actually run.

## 16. Handoff notes

- This is development-only tooling. Do not touch Cargo dependencies, production Rust,
  provider adapters or production docs.
- Reuse existing ledger immutability, expected-terminal resolution, protected-control
  classification, scoring and budget/authorization gates. Do not build an independent
  scoring or spend implementation.
- Keep the live command out of unit tests. A synthetic fixture proves mechanics only; a
  green fixture run is not a qualified baseline.
- The base `ledger.compare` deliberately enforces same-revision pair identity for its
  existing users; do not weaken it to support cross-revision efficiency comparison. Implement
  the manifest-aware comparator separately or factor shared pairing predicates without
  changing legacy behavior.
- When the baseline is recorded, note the exact suite composition and repeats so EFF003 and
  EFF004 know whether they can reuse the frozen baseline or must register an additional
  pre-registration with matching identity.
- Preserve user changes and immutable historical records; do not edit prior validation or
  closure entries.

## Source verification

**2026-12-23** — planned read-only against baseline
`923d39792a225466b3bba12f9009cfff4363a374`: checked
`dev/harness_lab/{README.md,scoring.py,ledger.py,improve.py,autonomy_run.py,budget.py,campaign_authorization.py,__main__.py}`
and the listed tests under `dev/harness_lab/tests/`, plus
`plans/subsystems/harness-lab-self-improvement-resumption-roadmap.md` for the
authorization boundary. No Cargo, build, test, verify, formatting or live provider command
was run for this planning pass.

**2026-12-24** — closure disposition recorded in
`plans/closure/harness-token-efficiency-and-latency-corrective/002-status.md`; offline
validator/comparator and tests verified in the working tree, with the live pre-registration
and baseline recorded as blocked in the validation records. No live provider command was
run.
