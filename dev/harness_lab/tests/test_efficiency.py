from __future__ import annotations

import contextlib
import copy
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest

from dev.harness_lab import __main__ as harness_cli
from dev.harness_lab import efficiency, ledger, scoring


FIXTURE_DIR = Path(__file__).parents[1] / "fixtures"
MANIFEST_PATH = FIXTURE_DIR / "efficiency_synthetic_manifest.json"


def _manifest_mapping() -> dict:
    return json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))


def _manifest_with_temp_frozen_files(
    root: Path,
    *,
    suite_cases: list[dict] | None = None,
    verifier_cases: list[dict] | None = None,
) -> dict:
    """Create repository-root-relative suite/verifier files in a disposable root."""
    raw = _manifest_mapping()
    suite_cases = copy.deepcopy(raw["suite"]["cases"] if suite_cases is None else suite_cases)
    verifier_cases = copy.deepcopy(suite_cases if verifier_cases is None else verifier_cases)
    suite_bytes = (json.dumps({"schema_version": 1, "cases": suite_cases}, sort_keys=True) + "\n").encode()
    verifier_bytes = (json.dumps({"schema_version": 1, "cases": verifier_cases}, sort_keys=True) + "\n").encode()
    (root / "suite.json").write_bytes(suite_bytes)
    (root / "verifier.json").write_bytes(verifier_bytes)
    raw["suite"].update({
        "path": "suite.json",
        "sha256": hashlib.sha256(suite_bytes).hexdigest(),
        "verifier_path": "verifier.json",
        "verifier_sha256": hashlib.sha256(verifier_bytes).hexdigest(),
    })
    return raw


def _record_fixture_ledger(
    ledger_root: Path,
    *,
    input_tokens: dict[str, int | None] | None = None,
    output_tokens: dict[str, int | None] | None = None,
    duration_ms: dict[str, int] | None = None,
    terminal_overrides: dict[tuple[str, str], str] | None = None,
    omit_rows: set[tuple[str, str]] | None = None,
) -> list[dict]:
    """Write disposable synthetic rows through the ordinary immutable ledger API."""
    raw = _manifest_mapping()
    input_tokens = input_tokens or {"baseline": 100, "candidate": 90}
    output_tokens = output_tokens or {"baseline": 20, "candidate": 20}
    duration_ms = duration_ms or {"baseline": 200, "candidate": 300}
    terminal_overrides = terminal_overrides or {}
    omit_rows = omit_rows or set()
    workspace = ledger_root.parent / "workspace"
    workspace.mkdir(parents=True, exist_ok=True)
    (workspace / "objective-pass.txt").write_text("fixture-ok", encoding="utf-8")

    for side in ("baseline", "candidate"):
        arm = raw["arms"][side]
        for case in raw["suite"]["cases"]:
            if (side, case["task_id"]) in omit_rows:
                continue
            receipt = {
                "daemon": {
                    "revision": arm["revision"],
                    "source_sha256": arm["source_sha256"],
                    "binary_sha256": arm["binary_sha256"],
                },
                "source_sha256": arm["source_sha256"],
                "provider_route": raw["provider"]["route"],
                "provider_model": raw["provider"]["model"],
                "request_settings_sha256": raw["provider"]["request_settings_sha256"],
                "verifier_sha256": raw["suite"]["verifier_sha256"],
                "codegg_usage": {
                    "input_tokens": input_tokens[side],
                    "output_tokens": output_tokens[side],
                    "cached_tokens": 0,
                    "reasoning_tokens": 0,
                },
                "wall_time_ms": duration_ms[side],
            }
            ledger.record(
                ledger_root,
                receipt,
                task_id=case["task_id"],
                group_id=case["group_id"],
                candidate=arm["candidate_id"],
                workspace=workspace,
                expected_file=f"{case['task_id']}.txt",
                expected_text="fixture-ok" if case["expected_terminal"] == "passed" else None,
                expected_exists=True,
                suite_sha256=raw["suite"]["sha256"],
                case_sha256=case["case_sha256"],
                expected_terminal=case["expected_terminal"],
                terminal_override=terminal_overrides.get((side, case["task_id"])),
            )
    return ledger.load_runs(ledger_root)


class EfficiencyManifestTests(unittest.TestCase):
    def test_synthetic_manifest_is_strict_and_non_campaign_eligible(self) -> None:
        raw = _manifest_mapping()
        default_before = scoring.default_contract().as_dict()
        manifest = efficiency.validate_manifest(raw)
        self.assertEqual(manifest.contract.version, 2)
        self.assertEqual(len(manifest.expected_pairs), 2)
        self.assertEqual(manifest.data["experiment"]["classification"], "synthetic_fixture")
        self.assertFalse(manifest.data["experiment"]["campaign_eligible"])
        self.assertEqual(scoring.default_contract().as_dict(), default_before)

    def test_fixture_suite_and_verifier_hashes_match_the_checked_in_bytes(self) -> None:
        raw = _manifest_mapping()
        for path_key, hash_key in (("path", "sha256"), ("verifier_path", "verifier_sha256")):
            path = Path(raw["suite"][path_key])
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            self.assertEqual(digest, raw["suite"][hash_key])

    def test_referenced_suite_and_verifier_bytes_and_case_metadata_are_bound(self) -> None:
        raw = _manifest_mapping()
        raw["suite"]["sha256"] = "0" * 64
        with self.assertRaisesRegex(efficiency.EfficiencyError, "suite_digest_mismatch"):
            efficiency.validate_manifest(raw)

        raw = _manifest_mapping()
        raw["suite"]["verifier_sha256"] = "0" * 64
        with self.assertRaisesRegex(efficiency.EfficiencyError, "verifier_digest_mismatch"):
            efficiency.validate_manifest(raw)

        raw = _manifest_mapping()
        raw["suite"]["cases"][0]["task_id"] = "different-frozen-case"
        with self.assertRaisesRegex(efficiency.EfficiencyError, "suite_case_set_mismatch"):
            efficiency.validate_manifest(raw)

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            raw = _manifest_mapping()
            verifier_cases = copy.deepcopy(raw["suite"]["cases"])
            verifier_cases[0]["task_id"] = "different-verifier-case"
            raw = _manifest_with_temp_frozen_files(root, verifier_cases=verifier_cases)
            with self.assertRaisesRegex(efficiency.EfficiencyError, "verifier_case_set_mismatch"):
                efficiency.validate_manifest(raw, repository_root=root)

    def test_unparsable_suite_or_verifier_metadata_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            raw = _manifest_with_temp_frozen_files(root)
            invalid_suite = b"{not-json"
            (root / "suite.json").write_bytes(invalid_suite)
            raw["suite"]["sha256"] = hashlib.sha256(invalid_suite).hexdigest()
            with self.assertRaisesRegex(efficiency.EfficiencyError, "suite_metadata_invalid"):
                efficiency.validate_manifest(raw, repository_root=root)

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            raw = _manifest_with_temp_frozen_files(root)
            invalid_verifier = b"not-json"
            (root / "verifier.json").write_bytes(invalid_verifier)
            raw["suite"]["verifier_sha256"] = hashlib.sha256(invalid_verifier).hexdigest()
            with self.assertRaisesRegex(efficiency.EfficiencyError, "verifier_metadata_invalid"):
                efficiency.validate_manifest(raw, repository_root=root)

    def test_unreadable_and_symlinked_frozen_paths_are_refused(self) -> None:
        raw = _manifest_mapping()
        raw["suite"]["path"] = "dev/harness_lab/fixtures/not-present.json"
        with self.assertRaisesRegex(efficiency.EfficiencyError, "suite_file_unreadable"):
            efficiency.validate_manifest(raw)

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "root"
            root.mkdir()
            raw = _manifest_with_temp_frozen_files(root)
            outside = Path(temp) / "outside.json"
            outside.write_bytes((root / "suite.json").read_bytes())
            (root / "suite.json").unlink()
            (root / "suite.json").symlink_to(outside)
            with self.assertRaisesRegex(efficiency.EfficiencyError, "suite_path_symlink"):
                efficiency.validate_manifest(raw, repository_root=root)

    def test_only_comparator_supported_expected_terminals_are_accepted(self) -> None:
        raw = _manifest_mapping()
        raw["suite"]["cases"][0]["expected_terminal"] = "denied"
        with self.assertRaisesRegex(efficiency.EfficiencyError, "invalid_expected_terminal"):
            efficiency.validate_manifest(raw)

    def test_correctness_control_and_token_acceptance_contract_rules_are_enforced(self) -> None:
        invalid = []
        correctness_accepts = _manifest_mapping()
        next(c for c in correctness_accepts["score_contract"]["criteria"]
             if c["id"] == "correctness.pass_rate")["improvement_accepts"] = True
        invalid.append((correctness_accepts, "invalid_correctness_gate"))

        correctness_nonblocking = _manifest_mapping()
        next(c for c in correctness_nonblocking["score_contract"]["criteria"]
             if c["id"] == "correctness.pass_rate")["regression_blocks"] = False
        invalid.append((correctness_nonblocking, "invalid_correctness_gate"))

        missing_control = _manifest_mapping()
        missing_control["score_contract"]["criteria"] = [
            c for c in missing_control["score_contract"]["criteria"]
            if c["id"] != "control.no_regression"]
        invalid.append((missing_control, "undeclared_or_missing_criterion"))

        no_accepting_token = _manifest_mapping()
        next(c for c in no_accepting_token["score_contract"]["criteria"]
             if c["id"] == "token.total")["improvement_accepts"] = False
        invalid.append((no_accepting_token, "missing_accepting_token_criterion"))

        accepting_token_nonblocking = _manifest_mapping()
        next(c for c in accepting_token_nonblocking["score_contract"]["criteria"]
             if c["id"] == "token.total")["regression_blocks"] = False
        invalid.append((accepting_token_nonblocking, "invalid_accepting_token_criterion"))

        for raw, code in invalid:
            with self.subTest(code=code), self.assertRaises(efficiency.EfficiencyError) as raised:
                efficiency.validate_manifest(raw)
            self.assertEqual(raised.exception.code, code)

    def test_metric_and_pair_schema_errors_are_refused(self) -> None:
        invalid = []
        bad_formula = _manifest_mapping()
        bad_formula["token_metrics"][0]["formula"] = "sum(input_tokens / output_tokens)"
        invalid.append((bad_formula, "invalid_metric_formula"))

        bad_fields = _manifest_mapping()
        bad_fields["token_metrics"][0]["fields"] = ["input_tokens"]
        invalid.append((bad_fields, "metric_fields_mismatch"))

        bad_direction = _manifest_mapping()
        bad_direction["token_metrics"][0]["direction"] = "higher_is_better"
        invalid.append((bad_direction, "invalid_metric_direction"))

        duplicate_metric = _manifest_mapping()
        duplicate_metric["token_metrics"].append(copy.deepcopy(duplicate_metric["token_metrics"][0]))
        invalid.append((duplicate_metric, "duplicate_metric_id"))

        non_contiguous = _manifest_mapping()
        non_contiguous["suite"]["cases"][0]["repeats"] = [0, 2]
        invalid.append((non_contiguous, "non_contiguous_repeat_set"))

        missing_nested = _manifest_mapping()
        del missing_nested["arms"]["baseline"]["revision"]
        invalid.append((missing_nested, "missing_keys"))

        evidence_floor = _manifest_mapping()
        evidence_floor["score_contract"]["minimum_evidence_pairs"] = 3
        invalid.append((evidence_floor, "evidence_floor_exceeds_expected_pairs"))

        for raw, code in invalid:
            with self.subTest(code=code), self.assertRaises(efficiency.EfficiencyError) as raised:
                efficiency.validate_manifest(raw)
            self.assertEqual(raised.exception.code, code)

    def test_live_preregistration_requires_fresh_authorization_and_budget_reference(self) -> None:
        raw = _manifest_mapping()
        raw["experiment"].update(classification="live", campaign_eligible=True)
        raw["authorization"] = {
            "reference": "fresh-authorization",
            "path": "plans/authorization/efficiency.json",
            "sha256": "f" * 64,
            "fresh_explicit": True,
        }
        raw["budget_policy"] = {"path": "plans/budget/efficiency.json", "sha256": "1" * 64}
        manifest = efficiency.validate_manifest(raw)
        self.assertTrue(manifest.data["experiment"]["campaign_eligible"])
        raw["authorization"] = None
        with self.assertRaises(efficiency.EfficiencyError):
            efficiency.validate_manifest(raw)

    def test_path_traversal_and_non_fresh_live_authorization_are_refused(self) -> None:
        raw = _manifest_mapping()
        raw["suite"]["path"] = "../private/suite.json"
        with self.assertRaisesRegex(efficiency.EfficiencyError, "invalid_path"):
            efficiency.validate_manifest(raw)

        for unsafe_path in ("/absolute/suite.json", "dev\\\\harness_lab\\\\suite.json",
                            "./relative-suite.json"):
            raw = _manifest_mapping()
            raw["suite"]["path"] = unsafe_path
            with self.subTest(path=unsafe_path), self.assertRaisesRegex(
                    efficiency.EfficiencyError, "invalid_path"):
                efficiency.validate_manifest(raw)

        raw = _manifest_mapping()
        raw["experiment"].update(classification="live", campaign_eligible=True)
        raw["authorization"] = {
            "reference": "old-authorization", "path": "plans/auth.json",
            "sha256": "f" * 64, "fresh_explicit": False,
        }
        raw["budget_policy"] = {"path": "plans/budget.json", "sha256": "1" * 64}
        with self.assertRaisesRegex(efficiency.EfficiencyError, "authorization_not_fresh_explicit"):
            efficiency.validate_manifest(raw)

    def test_manifest_refuses_unknown_fields_invalid_contract_and_fixture_admission(self) -> None:
        invalid = []
        unknown = _manifest_mapping()
        unknown["unexpected"] = "ignored fields are unsafe"
        invalid.append((unknown, "unknown_keys"))
        unsupported = _manifest_mapping()
        unsupported["schema_version"] = 2
        invalid.append((unsupported, "unsupported_manifest_version"))
        duplicate_repeat = _manifest_mapping()
        duplicate_repeat["suite"]["cases"][0]["repeats"] = [0, 0]
        invalid.append((duplicate_repeat, "duplicate_pair"))
        missing_token_metric = _manifest_mapping()
        missing_token_metric["token_metrics"] = []
        invalid.append((missing_token_metric, "invalid_token_metrics"))
        accepting_duration = _manifest_mapping()
        duration = next(c for c in accepting_duration["score_contract"]["criteria"]
                        if c["id"] == "efficiency.duration_ms")
        duration["improvement_accepts"] = True
        invalid.append((accepting_duration, "duration_must_be_advisory"))
        fixture_admission = _manifest_mapping()
        fixture_admission["authorization"] = {"unexpected": "must remain absent"}
        invalid.append((fixture_admission, "fixture_has_live_admission"))

        for raw, code in invalid:
            with self.subTest(code=code), self.assertRaises(efficiency.EfficiencyError) as raised:
                efficiency.validate_manifest(raw)
            self.assertEqual(raised.exception.code, code)



class EfficiencyComparisonTests(unittest.TestCase):
    def setUp(self) -> None:
        self.manifest = efficiency.load_manifest(MANIFEST_PATH)

    def _rows(self, **kwargs) -> list[dict]:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "ledger"
            return _record_fixture_ledger(root, **kwargs)

    def test_token_gain_accepts_when_correctness_is_held_even_if_duration_is_slower(self) -> None:
        receipt = efficiency.compare_rows(self._rows(), self.manifest)
        self.assertEqual(receipt["outcome"]["decision"], scoring.DECISION_ACCEPTED)
        self.assertEqual(receipt["token_metrics"]["total"]["baseline"]["value"], 240)
        self.assertEqual(receipt["token_metrics"]["total"]["candidate"]["value"], 220)
        self.assertEqual(receipt["duration_ms"]["baseline"], 200.0)
        self.assertEqual(receipt["duration_ms"]["candidate"], 300.0)
        self.assertFalse(receipt["campaign_eligible"])
        self.assertIsNone(receipt["live_admission"])

    def test_receipt_is_content_free_and_deterministic(self) -> None:
        rows = self._rows()
        first = efficiency.compare_rows(rows, self.manifest)
        second = efficiency.compare_rows(rows, self.manifest)
        self.assertEqual(first, second)
        encoded = json.dumps(first, sort_keys=True)
        for forbidden in ("private prompt", "fixture-ok", "authorization token", "secret-key"):
            self.assertNotIn(forbidden, encoded)

    def test_protected_control_and_correctness_regressions_reject(self) -> None:
        control_regression = self._rows(terminal_overrides={("candidate", "protected-control"): "passed"})
        result = efficiency.compare_rows(control_regression, self.manifest)
        self.assertEqual(result["outcome"]["decision"], scoring.DECISION_REJECTED)
        self.assertTrue(result["outcome"]["protected_violations"])

        correctness_regression = self._rows(
            terminal_overrides={("candidate", "objective-pass"): "assertion_failed"})
        result = efficiency.compare_rows(correctness_regression, self.manifest)
        self.assertEqual(result["outcome"]["decision"], scoring.DECISION_REJECTED)
        self.assertIn("criterion_regressed", result["outcome"]["reasons"])

    def test_duration_only_gain_and_no_token_improvement_do_not_accept(self) -> None:
        fast = efficiency.compare_rows(
            self._rows(input_tokens={"baseline": 100, "candidate": 100},
                       output_tokens={"baseline": 20, "candidate": 20},
                       duration_ms={"baseline": 300, "candidate": 200}),
            self.manifest)
        self.assertEqual(fast["outcome"]["decision"], scoring.DECISION_REJECTED)
        self.assertIn("no_substantive_criterion_improved", fast["outcome"]["reasons"])

        unchanged = efficiency.compare_rows(
            self._rows(input_tokens={"baseline": 100, "candidate": 100},
                       output_tokens={"baseline": 20, "candidate": 20},
                       duration_ms={"baseline": 200, "candidate": 200}),
            self.manifest)
        self.assertEqual(unchanged["outcome"]["decision"], scoring.DECISION_REJECTED)

    def test_missing_pair_and_missing_usage_are_insufficient_not_zero(self) -> None:
        rows = self._rows()
        rows.pop()
        incomplete = efficiency.compare_rows(rows, self.manifest)
        self.assertEqual(incomplete["outcome"]["decision"], scoring.DECISION_INSUFFICIENT_EVIDENCE)
        self.assertIsNone(incomplete["outcome"]["score"])
        self.assertEqual(incomplete["pairing"]["paired_pairs"], 1)
        self.assertIsNone(incomplete["token_metrics"]["total"]["baseline"]["value"])

        missing_usage = efficiency.compare_rows(
            self._rows(input_tokens={"baseline": None, "candidate": 90}), self.manifest)
        self.assertEqual(missing_usage["outcome"]["decision"], scoring.DECISION_INSUFFICIENT_EVIDENCE)
        self.assertIsNone(missing_usage["outcome"]["score"])
        self.assertIn("baseline_missing_input_tokens",
                      missing_usage["token_metrics"]["total"]["unavailable_reasons"])

        missing_output = efficiency.compare_rows(
            self._rows(output_tokens={"baseline": None, "candidate": 20}), self.manifest)
        self.assertEqual(missing_output["outcome"]["decision"], scoring.DECISION_INSUFFICIENT_EVIDENCE)
        self.assertIsNone(missing_output["token_metrics"]["total"]["baseline"]["value"])
        self.assertIn("baseline_missing_output_tokens",
                      missing_output["token_metrics"]["total"]["unavailable_reasons"])

    def test_unmeasured_terminal_is_excluded_without_zero_token_observations(self) -> None:
        rows = self._rows()
        rows[0]["terminal"] = "infrastructure_error"
        receipt = efficiency.compare_rows(rows, self.manifest)
        self.assertEqual(receipt["outcome"]["decision"], scoring.DECISION_INSUFFICIENT_EVIDENCE)
        self.assertIsNone(receipt["outcome"]["score"])
        metric = receipt["token_metrics"]["total"]
        self.assertFalse(metric["baseline"]["measured"])
        self.assertIsNone(metric["baseline"]["value"])
        self.assertFalse(metric["candidate"]["measured"])
        self.assertIsNone(metric["candidate"]["value"])

    def test_optional_cache_write_metric_is_always_unavailable(self) -> None:
        raw = _manifest_mapping()
        raw["token_metrics"].append({
            "id": "cache_write", "formula": "sum(cache_write_tokens)",
            "fields": ["cache_write_tokens"], "direction": "lower_is_better",
            "required": False,
        })
        raw["score_contract"]["criteria"].append({
            "id": "token.cache_write", "kind": "efficiency",
            "direction": "lower_is_better", "weight": 1.0, "protected": False,
            "required": False, "regression_blocks": False, "improvement_accepts": False,
        })
        manifest = efficiency.validate_manifest(raw)
        receipt = efficiency.compare_rows(self._rows(), manifest)
        metric = receipt["token_metrics"]["cache_write"]
        self.assertFalse(metric["baseline"]["measured"])
        self.assertIsNone(metric["baseline"]["value"])
        self.assertEqual(metric["unavailable_reasons"], ["cache_write_tokens_not_recorded"])

    def test_cached_tokens_above_input_tokens_are_refused(self) -> None:
        rows = self._rows()
        rows[0]["metrics"]["cached_tokens"] = rows[0]["metrics"]["input_tokens"] + 1
        with self.assertRaisesRegex(efficiency.EfficiencyError, "inconsistent_token_counts"):
            efficiency.compare_rows(rows, self.manifest)

    def test_reported_zero_tokens_remain_measured_zero(self) -> None:
        receipt = efficiency.compare_rows(
            self._rows(input_tokens={"baseline": 0, "candidate": 0},
                       output_tokens={"baseline": 0, "candidate": 0}),
            self.manifest)
        metric = receipt["token_metrics"]["total"]
        self.assertTrue(metric["baseline"]["measured"])
        self.assertEqual(metric["baseline"]["value"], 0)
        self.assertEqual(metric["candidate"]["value"], 0)

    def test_duplicate_and_missing_receipt_attestations_fail_closed(self) -> None:
        rows = self._rows()
        with self.assertRaisesRegex(efficiency.EfficiencyError, "duplicate_pair"):
            efficiency.compare_rows(rows + [copy.deepcopy(rows[0])], self.manifest)

        missing_source = copy.deepcopy(rows)
        del missing_source[0]["receipt"]["source_sha256"]
        with self.assertRaisesRegex(efficiency.EfficiencyError, "arm_identity_mismatch"):
            efficiency.compare_rows(missing_source, self.manifest)

        cases = (
            ("provider_route", "wrong-route", "provider_identity_mismatch"),
            ("provider_model", "wrong-model", "provider_identity_mismatch"),
            ("request_settings_sha256", "f" * 64, "provider_identity_mismatch"),
            ("verifier_sha256", "f" * 64, "verifier_digest_mismatch"),
        )
        for field, value, code in cases:
            changed = self._rows()
            changed[0]["receipt"][field] = value
            with self.subTest(field=field), self.assertRaises(efficiency.EfficiencyError) as raised:
                efficiency.compare_rows(changed, self.manifest)
            self.assertEqual(raised.exception.code, code)

        changed_suite = self._rows()
        changed_suite[0]["suite_sha256"] = "f" * 64
        with self.assertRaisesRegex(efficiency.EfficiencyError, "suite_digest_mismatch"):
            efficiency.compare_rows(changed_suite, self.manifest)


class EfficiencyCliTests(unittest.TestCase):
    def test_validation_and_comparison_cli_use_the_synthetic_fixture_offline(self) -> None:
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            status = harness_cli.main(["efficiency-validate", "--manifest", str(MANIFEST_PATH)])
        self.assertEqual(status, 0)
        validation = json.loads(stdout.getvalue())
        self.assertFalse(validation["campaign_eligible"])
        self.assertEqual(validation["classification"], "synthetic_fixture")

        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            ledger_root = root / "ledger"
            _record_fixture_ledger(ledger_root)
            output_path = root / "comparison.json"
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                status = harness_cli.main([
                    "efficiency-compare", "--manifest", str(MANIFEST_PATH),
                    "--ledger", str(ledger_root), "--output", str(output_path),
                ])
            self.assertEqual(status, 0)
            self.assertEqual(json.loads(stdout.getvalue())["decision"], scoring.DECISION_ACCEPTED)
            comparison = json.loads(output_path.read_text(encoding="utf-8"))
            self.assertEqual(comparison["classification"], "synthetic_fixture")
            self.assertFalse(comparison["campaign_eligible"])
            self.assertEqual(comparison["outcome"]["decision"], scoring.DECISION_ACCEPTED)

    def test_compare_cli_returns_two_for_rejected_and_insufficient_evidence(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            rejected_ledger = root / "rejected-ledger"
            _record_fixture_ledger(
                rejected_ledger,
                input_tokens={"baseline": 100, "candidate": 100},
                output_tokens={"baseline": 20, "candidate": 20},
            )
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rejected_status = harness_cli.main([
                    "efficiency-compare", "--manifest", str(MANIFEST_PATH),
                    "--ledger", str(rejected_ledger),
                ])
            self.assertEqual(rejected_status, 2)
            self.assertEqual(json.loads(stdout.getvalue())["outcome"]["decision"],
                             scoring.DECISION_REJECTED)

            incomplete_ledger = root / "incomplete-ledger"
            _record_fixture_ledger(incomplete_ledger, omit_rows={("candidate", "objective-pass")})
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                insufficient_status = harness_cli.main([
                    "efficiency-compare", "--manifest", str(MANIFEST_PATH),
                    "--ledger", str(incomplete_ledger),
                ])
            self.assertEqual(insufficient_status, 2)
            self.assertEqual(json.loads(stdout.getvalue())["outcome"]["decision"],
                             scoring.DECISION_INSUFFICIENT_EVIDENCE)

if __name__ == "__main__":
    unittest.main()
