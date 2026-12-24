"""Strict pre-registration and paired token-efficiency comparison for Harness Lab.

This module consumes content-free manifest metadata and immutable ledger rows.
It never runs a trial or reads prompt, tool, verifier, or provider content.
"""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
import math
from pathlib import Path, PurePosixPath
import re
import statistics
from typing import Any, Mapping, Sequence

from . import improve, ledger, scoring

MANIFEST_VERSION = 1
RECEIPT_VERSION = 1
_MAX_CASES = 10_000
_MAX_REPEATS_PER_CASE = 1_000
_HASH_RE = re.compile(r"\A[0-9a-f]{64}\Z")
_ID_RE = re.compile(r"\A[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}\Z")
_TITLE_RE = re.compile(r"\A[a-zA-Z0-9][a-zA-Z0-9 ._-]{0,127}\Z")
_ROUTE_RE = re.compile(r"\A[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}\Z")
_MODEL_RE = re.compile(r"\A[a-zA-Z0-9][a-zA-Z0-9._/-]{0,127}\Z")
_PATH_RE = re.compile(r"\A[a-zA-Z0-9._/-]{1,240}\Z")

# Formula strings are allowlisted, not interpreted. The second tuple is the
# exact provider-field set and the required score direction.
_FORMULAS: dict[str, tuple[tuple[str, ...], str]] = {
    "sum(input_tokens + output_tokens)": (("input_tokens", "output_tokens"), "lower_is_better"),
    "sum(input_tokens)": (("input_tokens",), "lower_is_better"),
    "sum(output_tokens)": (("output_tokens",), "lower_is_better"),
    "sum(cached_tokens)": (("cached_tokens",), "higher_is_better"),
    "sum(reasoning_tokens)": (("reasoning_tokens",), "lower_is_better"),
    "sum(input_tokens - cached_tokens)": (("input_tokens", "cached_tokens"), "lower_is_better"),
    # The current ledger does not persist cache-write usage, so this is optional only.
    "sum(cache_write_tokens)": (("cache_write_tokens",), "lower_is_better"),
}


class EfficiencyError(ValueError):
    """Stable content-free error code for validation/comparison refusals."""

    def __init__(self, code: str):
        super().__init__(code)
        self.code = code


@dataclass(frozen=True)
class ExpectedPair:
    group_id: str
    task_id: str
    case_sha256: str
    repeat: int
    expected_terminal: str

    def key(self, suite_sha256: str) -> tuple[str, str, str, str, int]:
        return (self.group_id, suite_sha256, self.case_sha256, self.task_id, self.repeat)


@dataclass(frozen=True)
class ValidatedManifest:
    data: Mapping[str, Any]
    contract: scoring.ScoreContract
    expected_pairs: tuple[ExpectedPair, ...]

    @property
    def suite_sha256(self) -> str:
        return self.data["suite"]["sha256"]

    @property
    def verifier_sha256(self) -> str:
        return self.data["suite"]["verifier_sha256"]

    @property
    def expected_by_key(self) -> dict[tuple[str, str, str, str, int], ExpectedPair]:
        return {pair.key(self.suite_sha256): pair for pair in self.expected_pairs}


def _fail(code: str) -> None:
    raise EfficiencyError(code)


def _mapping(value: Any) -> Mapping[str, Any]:
    if not isinstance(value, Mapping):
        _fail("invalid_object")
    if any(not isinstance(key, str) for key in value):
        _fail("invalid_key")
    return value


def _exact_keys(value: Any, expected: set[str]) -> Mapping[str, Any]:
    mapping = _mapping(value)
    if set(mapping) - expected:
        _fail("unknown_keys")
    if expected - set(mapping):
        _fail("missing_keys")
    return mapping


def _identifier(value: Any, pattern: re.Pattern[str] = _ID_RE) -> str:
    if not isinstance(value, str) or not pattern.fullmatch(value):
        _fail("invalid_identifier")
    return value


def _digest(value: Any) -> str:
    if not isinstance(value, str) or not _HASH_RE.fullmatch(value):
        _fail("invalid_sha256")
    return value


def _title(value: Any) -> str:
    if (not isinstance(value, str) or not _TITLE_RE.fullmatch(value)
            or value != value.strip()):
        _fail("invalid_title")
    return value


def _path(value: Any) -> str:
    if (not isinstance(value, str) or not _PATH_RE.fullmatch(value)
            or "\\" in value or "//" in value or "/./" in value):
        _fail("invalid_path")
    parsed = PurePosixPath(value)
    if (parsed.is_absolute()
            or any(part in {"", ".", ".."} for part in value.split("/"))):
        _fail("invalid_path")
    return value


def _boolean(value: Any) -> bool:
    if not isinstance(value, bool):
        _fail("invalid_boolean")
    return value


def _repeats(value: Any) -> tuple[int, ...]:
    if not isinstance(value, list) or not value or len(value) > _MAX_REPEATS_PER_CASE:
        _fail("empty_or_oversized_repeat_set")
    result = []
    for repeat in value:
        if isinstance(repeat, bool) or not isinstance(repeat, int) or repeat < 0:
            _fail("invalid_repeat_set")
        result.append(repeat)
    if len(set(result)) != len(result):
        _fail("duplicate_pair")
    if sorted(result) != list(range(len(result))):
        _fail("non_contiguous_repeat_set")
    return tuple(sorted(result))


def _arm(value: Any) -> dict[str, str]:
    item = _exact_keys(value, {"candidate_id", "revision", "source_sha256", "binary_sha256"})
    return {"candidate_id": _identifier(item["candidate_id"]),
            "revision": _identifier(item["revision"]),
            "source_sha256": _digest(item["source_sha256"]),
            "binary_sha256": _digest(item["binary_sha256"])}


def _live_authorization(value: Any) -> dict[str, Any]:
    item = _exact_keys(value, {"reference", "path", "sha256", "fresh_explicit"})
    if not _boolean(item["fresh_explicit"]):
        _fail("authorization_not_fresh_explicit")
    return {"reference": _identifier(item["reference"]), "path": _path(item["path"]),
            "sha256": _digest(item["sha256"]), "fresh_explicit": True}


def _budget_reference(value: Any) -> dict[str, str]:
    item = _exact_keys(value, {"path", "sha256"})
    return {"path": _path(item["path"]), "sha256": _digest(item["sha256"])}


def _token_metrics(value: Any) -> list[dict[str, Any]]:
    if not isinstance(value, list) or not value or len(value) > 32:
        _fail("invalid_token_metrics")
    result: list[dict[str, Any]] = []
    seen: set[str] = set()
    for raw in value:
        item = _exact_keys(raw, {"id", "formula", "fields", "direction", "required"})
        metric_id = _identifier(item["id"])
        if metric_id in seen:
            _fail("duplicate_metric_id")
        seen.add(metric_id)
        formula = item["formula"]
        if not isinstance(formula, str) or formula not in _FORMULAS:
            _fail("invalid_metric_formula")
        fields, direction = _FORMULAS[formula]
        if (not isinstance(item["fields"], list)
                or any(not isinstance(field, str) for field in item["fields"])
                or tuple(item["fields"]) != fields):
            _fail("metric_fields_mismatch")
        if item["direction"] != direction:
            _fail("invalid_metric_direction")
        required = _boolean(item["required"])
        if formula == "sum(cache_write_tokens)" and required:
            _fail("unavailable_metric_cannot_be_required")
        result.append({"id": metric_id, "formula": formula, "fields": list(fields),
                       "direction": direction, "required": required})
    return result


def _score_contract(value: Any, metrics: Sequence[Mapping[str, Any]], expected_count: int,
                    has_controls: bool, has_objectives: bool) -> scoring.ScoreContract:
    raw = _mapping(value)
    try:
        contract = scoring.contract_from_mapping(raw)
    except (TypeError, ValueError, KeyError):
        _fail("invalid_score_contract")
    if contract.version != scoring.SCORE_CONTRACT_VERSION:
        _fail("unsupported_score_contract_version")
    by_id = {criterion.id: criterion for criterion in contract.criteria}
    expected_ids = {"correctness.pass_rate", "control.no_regression", "efficiency.duration_ms"}
    expected_ids.update(f"token.{metric['id']}" for metric in metrics)
    if set(by_id) != expected_ids:
        _fail("undeclared_or_missing_criterion")
    correctness = by_id["correctness.pass_rate"]
    if (correctness.kind != "correctness" or correctness.direction != "higher_is_better"
            or correctness.protected or not correctness.required
            or not correctness.regression_blocks or correctness.improvement_accepts):
        _fail("invalid_correctness_gate")
    control = by_id["control.no_regression"]
    if (control.kind != "correctness" or control.direction != "higher_is_better"
            or not control.protected or not control.required
            or not control.regression_blocks or control.improvement_accepts):
        _fail("invalid_protected_control")
    if sum(criterion.protected for criterion in contract.criteria) != 1:
        _fail("ambiguous_protected_control")
    if not has_controls:
        _fail("suite_missing_protected_control_case")
    if not has_objectives:
        _fail("suite_missing_correctness_case")
    duration = by_id["efficiency.duration_ms"]
    if (duration.kind != "efficiency" or duration.direction != "lower_is_better"
            or duration.protected or duration.required or duration.regression_blocks
            or duration.improvement_accepts):
        _fail("duration_must_be_advisory")
    accepting = 0
    for metric in metrics:
        criterion = by_id[f"token.{metric['id']}"]
        if (criterion.kind != "efficiency" or criterion.protected
                or criterion.direction != metric["direction"]
                or criterion.required != metric["required"]):
            _fail("token_criterion_metric_mismatch")
        if criterion.improvement_accepts:
            if not criterion.required or not criterion.regression_blocks:
                _fail("invalid_accepting_token_criterion")
            accepting += 1
    if accepting == 0:
        _fail("missing_accepting_token_criterion")
    if contract.minimum_evidence_pairs > expected_count:
        _fail("evidence_floor_exceeds_expected_pairs")
    return contract


def validate_manifest(value: Any, *, repository_root: Path | None = None) -> ValidatedManifest:
    """Validate a content-free pre-registration and its repo-root-relative frozen files."""
    manifest = _exact_keys(value, {
        "schema_version", "experiment", "arms", "suite", "provider",
        "score_contract", "token_metrics", "authorization", "budget_policy",
    })
    version = manifest["schema_version"]
    if isinstance(version, bool) or version != MANIFEST_VERSION:
        _fail("unsupported_manifest_version")

    experiment = _exact_keys(manifest["experiment"], {"id", "title", "classification", "campaign_eligible"})
    experiment_id = _identifier(experiment["id"])
    title = _title(experiment["title"])
    classification = experiment["classification"]
    if not isinstance(classification, str) or classification not in {"live", "synthetic_fixture"}:
        _fail("malformed_classification")
    campaign_eligible = _boolean(experiment["campaign_eligible"])
    if ((classification == "synthetic_fixture" and campaign_eligible)
            or (classification == "live" and not campaign_eligible)):
        _fail("malformed_classification")

    arms = _exact_keys(manifest["arms"], {"baseline", "candidate"})
    baseline = _arm(arms["baseline"])
    candidate = _arm(arms["candidate"])
    if baseline["candidate_id"] == candidate["candidate_id"]:
        _fail("arms_must_be_distinct")

    suite = _exact_keys(manifest["suite"], {"path", "sha256", "verifier_path", "verifier_sha256", "cases"})
    suite_path = _path(suite["path"])
    suite_sha256 = _digest(suite["sha256"])
    verifier_path = _path(suite["verifier_path"])
    verifier_sha256 = _digest(suite["verifier_sha256"])
    raw_cases = suite["cases"]
    if not isinstance(raw_cases, list) or not raw_cases or len(raw_cases) > _MAX_CASES:
        _fail("invalid_case_set")
    expected: list[ExpectedPair] = []
    case_rows: list[dict[str, Any]] = []
    frozen_cases: list[dict[str, Any]] = []
    seen_tasks: set[str] = set()
    for raw_case in raw_cases:
        case = _exact_keys(raw_case, {"group_id", "task_id", "case_sha256", "expected_terminal", "repeats"})
        group_id = _identifier(case["group_id"])
        task_id = _identifier(case["task_id"])
        if task_id in seen_tasks:
            _fail("duplicate_pair")
        seen_tasks.add(task_id)
        case_sha256 = _digest(case["case_sha256"])
        terminal = case["expected_terminal"]
        if (not isinstance(terminal, str)
                or terminal not in ({"passed"} | improve.PROTECTED_CONTROL_TERMINALS)):
            _fail("invalid_expected_terminal")
        repeats = _repeats(case["repeats"])
        if len(expected) + len(repeats) > _MAX_CASES:
            _fail("oversized_expected_pair_set")
        case_rows.append({"task_id": task_id, "expected_terminal": terminal,
                          "repeats": len(repeats)})
        frozen_cases.append({"group_id": group_id, "task_id": task_id,
                             "case_sha256": case_sha256,
                             "expected_terminal": terminal, "repeats": list(repeats)})
        expected.extend(ExpectedPair(group_id, task_id, case_sha256, repeat, terminal)
                         for repeat in repeats)
    root = _repository_root() if repository_root is None else Path(repository_root)
    suite_bytes = _read_frozen_file(root, suite_path, "suite")
    if hashlib.sha256(suite_bytes).hexdigest() != suite_sha256:
        _fail("suite_digest_mismatch")
    parsed_suite_cases = _parse_frozen_cases(suite_bytes, "suite")
    if _sorted_case_records(frozen_cases) != parsed_suite_cases:
        _fail("suite_case_set_mismatch")

    verifier_bytes = _read_frozen_file(root, verifier_path, "verifier")
    if hashlib.sha256(verifier_bytes).hexdigest() != verifier_sha256:
        _fail("verifier_digest_mismatch")
    parsed_verifier_cases = _parse_frozen_cases(verifier_bytes, "verifier")
    if _sorted_case_records(frozen_cases) != parsed_verifier_cases:
        _fail("verifier_case_set_mismatch")

    expected.sort(key=lambda pair: pair.key(suite_sha256))
    has_controls = any(case["expected_terminal"] != "passed" for case in case_rows)
    has_objectives = any(case["expected_terminal"] == "passed" for case in case_rows)

    provider = _exact_keys(manifest["provider"], {"route", "model", "request_settings_sha256"})
    provider_data = {"route": _identifier(provider["route"], _ROUTE_RE),
                     "model": _identifier(provider["model"], _MODEL_RE),
                     "request_settings_sha256": _digest(provider["request_settings_sha256"])}
    metrics = _token_metrics(manifest["token_metrics"])
    contract = _score_contract(manifest["score_contract"], metrics, len(expected),
                               has_controls, has_objectives)

    authorization = manifest["authorization"]
    budget_policy = manifest["budget_policy"]
    if classification == "synthetic_fixture":
        if authorization is not None or budget_policy is not None:
            _fail("fixture_has_live_admission")
    else:
        authorization = _live_authorization(authorization)
        budget_policy = _budget_reference(budget_policy)

    normalized = {
        "schema_version": MANIFEST_VERSION,
        "experiment": {"id": experiment_id, "title": title,
                       "classification": classification, "campaign_eligible": campaign_eligible},
        "arms": {"baseline": baseline, "candidate": candidate},
        "suite": {"path": suite_path, "sha256": suite_sha256,
                  "verifier_path": verifier_path, "verifier_sha256": verifier_sha256,
                  "cases": [{"group_id": case["group_id"], "task_id": case["task_id"],
                             "case_sha256": case["case_sha256"],
                             "expected_terminal": case["expected_terminal"],
                             "repeats": list(case["repeats"])} for case in raw_cases]},
        "provider": provider_data, "score_contract": contract.as_dict(),
        "token_metrics": metrics, "authorization": authorization,
        "budget_policy": budget_policy,
    }
    return ValidatedManifest(normalized, contract, tuple(expected))


def _pairs_no_duplicates(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            _fail("duplicate_json_key")
        result[key] = value
    return result


def _repository_root() -> Path:
    """Return the repository root used by manifest-relative frozen paths."""
    return Path(__file__).resolve().parents[2]


def _read_frozen_file(root: Path, relative_path: str, kind: str) -> bytes:
    """Read one allowlisted repository-relative file without following symlinks."""
    try:
        root_path = Path(root).expanduser().resolve(strict=True)
        parsed = PurePosixPath(relative_path)
        candidate = root_path.joinpath(*parsed.parts)
        current = root_path
        for part in parsed.parts:
            current = current / part
            if current.is_symlink():
                _fail(f"{kind}_path_symlink")
        resolved = candidate.resolve(strict=True)
        if resolved == root_path or root_path not in resolved.parents:
            _fail(f"{kind}_path_escape")
        if not resolved.is_file():
            _fail(f"{kind}_file_unreadable")
        return resolved.read_bytes()
    except EfficiencyError:
        raise
    except (OSError, RuntimeError, ValueError):
        _fail(f"{kind}_file_unreadable")


def _sorted_case_records(cases: Sequence[Mapping[str, Any]]) -> list[dict[str, Any]]:
    return sorted((dict(case) for case in cases),
                  key=lambda case: (case["group_id"], case["task_id"],
                                    case["case_sha256"], case["expected_terminal"],
                                    tuple(case["repeats"])))


def _parse_frozen_cases(payload: bytes, kind: str) -> list[dict[str, Any]]:
    """Parse the metadata-only v1 suite/verifier projection, never expose file text."""
    error_code = f"{kind}_metadata_invalid"
    try:
        parsed = json.loads(payload.decode("utf-8"), object_pairs_hook=_pairs_no_duplicates)
        if (not isinstance(parsed, Mapping)
                or isinstance(parsed.get("schema_version"), bool)
                or parsed.get("schema_version") != 1
                or not isinstance(parsed.get("cases"), list)
                or not parsed["cases"] or len(parsed["cases"]) > _MAX_CASES):
            _fail(error_code)
        cases: list[dict[str, Any]] = []
        for raw_case in parsed["cases"]:
            case = _mapping(raw_case)
            required = {"group_id", "task_id", "case_sha256", "expected_terminal", "repeats"}
            if required - set(case):
                _fail(error_code)
            terminal = case["expected_terminal"]
            if not isinstance(terminal, str):
                _fail(error_code)
            repeats = _repeats(case["repeats"])
            cases.append({"group_id": _identifier(case["group_id"]),
                          "task_id": _identifier(case["task_id"]),
                          "case_sha256": _digest(case["case_sha256"]),
                          "expected_terminal": terminal,
                          "repeats": list(repeats)})
        return _sorted_case_records(cases)
    except EfficiencyError:
        _fail(error_code)
    except (UnicodeError, json.JSONDecodeError, TypeError, ValueError):
        _fail(error_code)


def load_manifest(path: Path, *, repository_root: Path | None = None) -> ValidatedManifest:
    """Read one JSON manifest and validate it without exposing input text."""
    try:
        raw = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=_pairs_no_duplicates)
    except EfficiencyError:
        raise
    except (OSError, UnicodeError, json.JSONDecodeError):
        _fail("manifest_unreadable")
    return validate_manifest(raw, repository_root=repository_root)


def _receipt(row: Mapping[str, Any]) -> Mapping[str, Any]:
    value = row.get("receipt")
    if not isinstance(value, Mapping):
        _fail("missing_row_attestation")
    return value


def _validate_row_identity(row: Mapping[str, Any], manifest: ValidatedManifest, arm_name: str) -> None:
    arm = manifest.data["arms"][arm_name]
    subject = row.get("subject")
    if not isinstance(subject, Mapping):
        _fail("arm_identity_mismatch")
    receipt = _receipt(row)
    source_sha256 = receipt.get("source_sha256")
    subject_source_sha256 = subject.get("source_sha256")
    if (not isinstance(source_sha256, str) or not _HASH_RE.fullmatch(source_sha256)
            or (subject_source_sha256 is not None and subject_source_sha256 != source_sha256)
            or subject.get("revision") != arm["revision"]
            or subject.get("binary_sha256") != arm["binary_sha256"]
            or source_sha256 != arm["source_sha256"]):
        _fail("arm_identity_mismatch")
    provider = manifest.data["provider"]
    if (receipt.get("provider_route") != provider["route"]
            or receipt.get("provider_model") != provider["model"]
            or receipt.get("request_settings_sha256") != provider["request_settings_sha256"]):
        _fail("provider_identity_mismatch")
    if receipt.get("verifier_sha256") != manifest.verifier_sha256:
        _fail("verifier_digest_mismatch")


def _row_key(row: Mapping[str, Any], manifest: ValidatedManifest) -> tuple[str, str, str, str, int]:
    if row.get("suite_sha256") != manifest.suite_sha256:
        _fail("suite_digest_mismatch")
    group_id, task_id, case_sha256 = row.get("group_id"), row.get("task_id"), row.get("case_sha256")
    repeat = row.get("repeat", 0)
    if (not isinstance(group_id, str) or not isinstance(task_id, str)
            or not isinstance(case_sha256, str) or isinstance(repeat, bool)
            or not isinstance(repeat, int) or repeat < 0):
        _fail("invalid_row_pair_identity")
    return (group_id, manifest.suite_sha256, case_sha256, task_id, repeat)


def _count(metrics: Mapping[str, Any], field: str) -> int | None:
    if field not in metrics or metrics[field] is None:
        return None
    value = metrics[field]
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        _fail("invalid_token_count")
    return value


def _usage_reason(row: Mapping[str, Any]) -> str | None:
    reason = row.get("usage_unavailable")
    allowed = set(ledger.USAGE_UNAVAILABLE_REASONS) | {ledger.LEGACY_USAGE_UNAVAILABLE}
    return reason if isinstance(reason, str) and reason in allowed else None


def _aggregate(rows: Mapping[tuple[str, int], Mapping[str, Any]], pairs: Sequence[ExpectedPair],
               metric: Mapping[str, Any], side: str) -> tuple[int | None, set[str]]:
    formula = metric["formula"]
    if formula == "sum(cache_write_tokens)":
        return None, {"cache_write_tokens_not_recorded"}
    total = 0
    reasons: set[str] = set()
    for pair in pairs:
        row = rows[(pair.task_id, pair.repeat)]
        metrics = row.get("metrics")
        if not isinstance(metrics, Mapping):
            _fail("invalid_row_metrics")
        values = {field: _count(metrics, field) for field in metric["fields"]}
        input_count = _count(metrics, "input_tokens")
        cached_count = _count(metrics, "cached_tokens")
        if input_count is not None and cached_count is not None and cached_count > input_count:
            _fail("inconsistent_token_counts")
        missing = [field for field in metric["fields"] if values[field] is None]
        if missing:
            reasons.update(f"{side}_missing_{field}" for field in missing)
            usage_reason = _usage_reason(row)
            if usage_reason:
                reasons.add(f"{side}_usage_unavailable_{usage_reason}")
            continue
        if formula == "sum(input_tokens + output_tokens)":
            count = values["input_tokens"] + values["output_tokens"]
        elif formula == "sum(input_tokens)":
            count = values["input_tokens"]
        elif formula == "sum(output_tokens)":
            count = values["output_tokens"]
        elif formula == "sum(cached_tokens)":
            count = values["cached_tokens"]
        elif formula == "sum(reasoning_tokens)":
            count = values["reasoning_tokens"]
        elif formula == "sum(input_tokens - cached_tokens)":
            count = values["input_tokens"] - values["cached_tokens"]
            if count < 0:
                _fail("inconsistent_token_counts")
        else:
            _fail("invalid_metric_formula")
        total += count
    return (None, reasons) if reasons else (total, set())


def _duration(rows: Mapping[tuple[str, int], Mapping[str, Any]], pairs: Sequence[ExpectedPair],
              side: str) -> tuple[float | None, list[str]]:
    values: list[float] = []
    for pair in pairs:
        metrics = rows[(pair.task_id, pair.repeat)].get("metrics")
        if not isinstance(metrics, Mapping):
            _fail("invalid_row_metrics")
        value = metrics.get("wall_time_ms")
        if value is None:
            return None, [f"{side}_duration_incomplete"]
        if (isinstance(value, bool) or not isinstance(value, (int, float))
                or not math.isfinite(float(value)) or value < 0):
            _fail("invalid_duration")
        values.append(float(value))
    return float(statistics.median(values)), []


def _observation(criterion_id: str, value: float | int | None) -> scoring.Observation:
    return scoring.Observation(criterion_id, None if value is None else float(value), value is not None)


def _render_observations(items: Sequence[scoring.Observation]) -> list[dict[str, Any]]:
    return [{"criterion_id": item.criterion_id, "measured": item.measured,
             "value": None if item.value is None else float(item.value)} for item in items]


def _incomplete_receipt(manifest: ValidatedManifest, *, paired_pairs: int,
                        missing_baseline: int, missing_candidate: int) -> dict[str, Any]:
    """Render an incomplete ledger as unscored evidence, never as zero usage."""
    observations = [_observation(criterion.id, None) for criterion in manifest.contract.criteria]
    token_metrics = {}
    for metric in manifest.data["token_metrics"]:
        token_metrics[metric["id"]] = {
            "formula": metric["formula"], "fields": list(metric["fields"]),
            "direction": metric["direction"], "required": metric["required"],
            "baseline": {"measured": False, "value": None},
            "candidate": {"measured": False, "value": None},
            "unavailable_reasons": ["incomplete_pair_set"],
        }
    outcome = scoring.score_candidate(manifest.contract, observations, observations,
                                      evidence_pairs=paired_pairs)
    auth = manifest.data["authorization"]
    budget_ref = manifest.data["budget_policy"]
    return {
        "schema_version": RECEIPT_VERSION,
        "experiment_id": manifest.data["experiment"]["id"],
        "classification": manifest.data["experiment"]["classification"],
        "campaign_eligible": manifest.data["experiment"]["campaign_eligible"],
        "arms": {name: dict(manifest.data["arms"][name]) for name in ("baseline", "candidate")},
        "provider": dict(manifest.data["provider"]),
        "suite": {"sha256": manifest.suite_sha256,
                  "verifier_sha256": manifest.verifier_sha256},
        "pairing": {"expected_pairs": len(manifest.expected_pairs),
                     "paired_pairs": paired_pairs,
                     "missing_baseline": missing_baseline,
                     "missing_candidate": missing_candidate,
                     "groups": sorted({pair.group_id for pair in manifest.expected_pairs})},
        "observations": {"baseline": _render_observations(observations),
                         "candidate": _render_observations(observations)},
        "token_metrics": token_metrics,
        "duration_ms": {"baseline": None, "candidate": None,
                        "unavailable_reasons": ["incomplete_pair_set"]},
        "score_contract": manifest.contract.as_dict(),
        "outcome": outcome.as_dict(),
        "live_admission": None if auth is None else {
            "authorization_reference": auth["reference"],
            "authorization_sha256": auth["sha256"],
            "budget_policy_sha256": budget_ref["sha256"],
        },
    }


def compare_rows(rows: Sequence[Mapping[str, Any]], manifest: ValidatedManifest) -> dict[str, Any]:
    """Compare complete manifest-bound immutable pairs and emit a safe receipt."""
    if not isinstance(manifest, ValidatedManifest):
        _fail("manifest_not_validated")
    arm_ids = {name: manifest.data["arms"][name]["candidate_id"]
               for name in ("baseline", "candidate")}
    expected = manifest.expected_by_key
    indexed: dict[str, dict[tuple[str, int], Mapping[str, Any]]] = {"baseline": {}, "candidate": {}}
    for row in rows:
        if not isinstance(row, Mapping):
            _fail("invalid_ledger_row")
        arm_name = next((name for name, candidate_id in arm_ids.items()
                         if row.get("candidate") == candidate_id), None)
        if arm_name is None:
            continue
        terminal = row.get("terminal")
        unmeasured = isinstance(terminal, str) and terminal in ledger.UNMEASURED_TERMINALS
        if unmeasured and row.get("task_id") is None:
            continue
        key = _row_key(row, manifest)
        pair = expected.get(key)
        if pair is None:
            _fail("extra_pair")
        if row.get("expected_terminal") is not None and row.get("expected_terminal") != pair.expected_terminal:
            _fail("expected_terminal_mismatch")
        if unmeasured:
            continue
        if not isinstance(terminal, str) or terminal not in ledger.TERMINALS:
            _fail("invalid_terminal")
        _validate_row_identity(row, manifest, arm_name)
        pair_key = (pair.task_id, pair.repeat)
        if pair_key in indexed[arm_name]:
            _fail("duplicate_pair")
        indexed[arm_name][pair_key] = row

    expected_task_keys = {(pair.task_id, pair.repeat) for pair in manifest.expected_pairs}
    baseline_keys = set(indexed["baseline"])
    candidate_keys = set(indexed["candidate"])
    if baseline_keys != expected_task_keys or candidate_keys != expected_task_keys:
        return _incomplete_receipt(
            manifest,
            paired_pairs=len(baseline_keys & candidate_keys),
            missing_baseline=len(expected_task_keys - baseline_keys),
            missing_candidate=len(expected_task_keys - candidate_keys))

    # Delegate expectation resolution and negative-control classification to
    # the existing helpers. The manifest requires unique task IDs and repeats
    # contiguous from zero, matching their established pair-key semantics.
    expected_terminals = {(pair.task_id, pair.repeat): pair.expected_terminal
                          for pair in manifest.expected_pairs}
    ordered_keys = sorted(expected_task_keys)
    try:
        expectations = ledger._expected_terminals(expected_terminals, indexed["baseline"],
                                                   indexed["candidate"], ordered_keys)
        control_cases = [{"task_id": case["task_id"],
                          "expected_terminal": case["expected_terminal"],
                          "repeats": len(case["repeats"])}
                         for case in manifest.data["suite"]["cases"]]
        controls = improve.protected_control_keys(control_cases)
    except (KeyError, TypeError, ValueError):
        _fail("expected_terminal_unavailable")
    objective_keys = [key for key in ordered_keys if key not in controls]
    control_keys = [key for key in ordered_keys if key in controls]

    def match_rate(side: str, keys: Sequence[tuple[str, int]]) -> float | None:
        if not keys:
            return None
        return sum(indexed[side][key].get("terminal") == expectations[key] for key in keys) / len(keys)

    base_duration, base_duration_reason = _duration(indexed["baseline"], manifest.expected_pairs, "baseline")
    candidate_duration, candidate_duration_reason = _duration(indexed["candidate"], manifest.expected_pairs, "candidate")
    duration_reasons = base_duration_reason + candidate_duration_reason
    if duration_reasons:
        base_duration = candidate_duration = None

    token_receipts: dict[str, dict[str, Any]] = {}
    token_values: dict[str, tuple[int | None, int | None]] = {}
    for metric in manifest.data["token_metrics"]:
        base, base_reasons = _aggregate(indexed["baseline"], manifest.expected_pairs, metric, "baseline")
        candidate, candidate_reasons = _aggregate(indexed["candidate"], manifest.expected_pairs, metric, "candidate")
        unavailable = sorted(base_reasons | candidate_reasons)
        if unavailable:
            base = candidate = None
        token_values[metric["id"]] = (base, candidate)
        token_receipts[metric["id"]] = {
            "formula": metric["formula"], "fields": list(metric["fields"]),
            "direction": metric["direction"], "required": metric["required"],
            "baseline": {"measured": base is not None, "value": base},
            "candidate": {"measured": candidate is not None, "value": candidate},
            "unavailable_reasons": unavailable,
        }

    base_observations: list[scoring.Observation] = []
    candidate_observations: list[scoring.Observation] = []
    for criterion in manifest.contract.criteria:
        if criterion.id == "correctness.pass_rate":
            base = match_rate("baseline", objective_keys)
            candidate = match_rate("candidate", objective_keys)
        elif criterion.id == "control.no_regression":
            base = match_rate("baseline", control_keys)
            candidate = match_rate("candidate", control_keys)
        elif criterion.id == "efficiency.duration_ms":
            base, candidate = base_duration, candidate_duration
        else:
            base, candidate = token_values[criterion.id.removeprefix("token.")]
        base_observations.append(_observation(criterion.id, base))
        candidate_observations.append(_observation(criterion.id, candidate))
    outcome = scoring.score_candidate(manifest.contract, base_observations,
                                      candidate_observations,
                                      evidence_pairs=len(manifest.expected_pairs))
    auth = manifest.data["authorization"]
    budget_ref = manifest.data["budget_policy"]
    return {
        "schema_version": RECEIPT_VERSION,
        "experiment_id": manifest.data["experiment"]["id"],
        "classification": manifest.data["experiment"]["classification"],
        "campaign_eligible": manifest.data["experiment"]["campaign_eligible"],
        "arms": {name: dict(manifest.data["arms"][name]) for name in ("baseline", "candidate")},
        "provider": dict(manifest.data["provider"]),
        "suite": {"sha256": manifest.suite_sha256,
                  "verifier_sha256": manifest.verifier_sha256},
        "pairing": {"expected_pairs": len(manifest.expected_pairs),
                     "paired_pairs": len(manifest.expected_pairs),
                     "groups": sorted({pair.group_id for pair in manifest.expected_pairs})},
        "observations": {"baseline": _render_observations(base_observations),
                         "candidate": _render_observations(candidate_observations)},
        "token_metrics": token_receipts,
        "duration_ms": {"baseline": base_duration, "candidate": candidate_duration,
                        "unavailable_reasons": duration_reasons},
        "score_contract": manifest.contract.as_dict(),
        "outcome": outcome.as_dict(),
        "live_admission": None if auth is None else {
            "authorization_reference": auth["reference"],
            "authorization_sha256": auth["sha256"],
            "budget_policy_sha256": budget_ref["sha256"],
        },
    }


def compare_ledger(root: Path, manifest_path: Path) -> dict[str, Any]:
    """Load immutable rows, compare them under a validated manifest, and refuse safely."""
    manifest = load_manifest(manifest_path)
    try:
        rows = ledger.load_runs(root)
    except (OSError, ValueError, KeyError, TypeError):
        _fail("ledger_unreadable")
    return compare_rows(rows, manifest)


def validation_receipt(manifest: ValidatedManifest) -> dict[str, Any]:
    """Return the safe summary printed by the validation CLI."""
    return {"ok": True, "schema_version": RECEIPT_VERSION,
            "manifest_version": MANIFEST_VERSION,
            "experiment_id": manifest.data["experiment"]["id"],
            "classification": manifest.data["experiment"]["classification"],
            "campaign_eligible": manifest.data["experiment"]["campaign_eligible"],
            "expected_pairs": len(manifest.expected_pairs),
            "suite_sha256": manifest.suite_sha256,
            "verifier_sha256": manifest.verifier_sha256,
            "score_contract_version": manifest.contract.version}
