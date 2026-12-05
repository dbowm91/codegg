#!/usr/bin/env python3
"""Generate OpenCode Go reasoning records from a dated provider catalog capture."""

from __future__ import annotations

import argparse
import json
import sys
import tomllib
from datetime import date, datetime, timezone
from pathlib import Path
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parent.parent
CAPTURE_PATH = ROOT / "crates/codegg-core/assets/model-adapters/opencode_go_catalog.json"
ASSET_PATHS = (
    ROOT / "crates/codegg-core/assets/model-adapters/opencode_go.toml",
    ROOT / "crates/codegg-core/assets/model-adapters/opencode_go_deepseek.toml",
)
SOURCE_URL = "https://opencode.ai/zen/go/v1/models"
HEADER_START = "# BEGIN GENERATED CAPTURE NOTICE"
HEADER_END = "# END GENERATED CAPTURE NOTICE"
RECORD_START = "# BEGIN GENERATED REASONING RECORD"
RECORD_END = "# END GENERATED REASONING RECORD"


def fail(message: str) -> ValueError:
    return ValueError(message)


def string_list(capture: dict, field: str) -> list[str]:
    value = capture.get(field)
    if not isinstance(value, list) or any(not isinstance(item, str) or not item for item in value):
        raise fail(f"capture.{field} must be a list of non-empty strings")
    if len(value) != len(set(value)):
        raise fail(f"capture.{field} contains duplicate ids")
    return value


def validate_capture(capture: object) -> tuple[dict, dict[str, dict]]:
    if not isinstance(capture, dict):
        raise fail("capture root must be an object")
    if capture.get("format_version") != 1:
        raise fail("capture.format_version must be 1")
    if capture.get("source_url") != SOURCE_URL:
        raise fail(f"capture.source_url must be {SOURCE_URL}")
    captured_on = capture.get("captured_on")
    if not isinstance(captured_on, str):
        raise fail("capture.captured_on is required")
    try:
        if date.fromisoformat(captured_on).isoformat() != captured_on:
            raise ValueError
    except ValueError as error:
        raise fail("capture.captured_on must be an ISO date") from error

    catalog = capture.get("catalog")
    models = catalog.get("data") if isinstance(catalog, dict) else None
    if not isinstance(models, list):
        raise fail("capture.catalog.data must be a list")
    by_id: dict[str, dict] = {}
    for index, model in enumerate(models):
        if not isinstance(model, dict) or not isinstance(model.get("id"), str) or not model["id"]:
            raise fail(f"catalog line {index + 1}: each model needs a non-empty id")
        model_id = model["id"]
        if model_id in by_id:
            raise fail(f"catalog line {index + 1}: duplicate model id {model_id}")
        by_id[model_id] = model

    wire_ids = string_list(capture, "wire_resolved_model_ids")
    selectable_ids = string_list(capture, "selectable_model_ids")
    wire_set = set(wire_ids)
    expected = {
        model_id
        for model_id, model in by_id.items()
        if model.get("type") == "chat" and model_id in wire_set
    }
    if set(selectable_ids) != expected:
        raise fail("capture.selectable_model_ids must equal catalog chat ids with reviewed wire routes")
    return capture, by_id


def load_capture(path: Path = CAPTURE_PATH) -> tuple[dict, dict[str, dict]]:
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise fail(f"{path}: cannot read capture: {error}") from error
    return validate_capture(raw)


def parse_asset(source: str, label: str) -> tuple[dict, list[tuple[int, int]]]:
    try:
        parsed = tomllib.loads(source)
    except tomllib.TOMLDecodeError as error:
        raise fail(f"{label}: invalid TOML: {error}") from error
    matches = parsed.get("match")
    if not isinstance(matches, list):
        raise fail(f"{label}: no match array")
    lines = source.splitlines(keepends=True)
    starts = [index for index, line in enumerate(lines) if line.strip() == "[[match]]"]
    if len(starts) != len(matches):
        raise fail(f"{label}: cannot map parsed match records to source sections")
    ranges = []
    for start_index, start in enumerate(starts):
        end = starts[start_index + 1] if start_index + 1 < len(starts) else len(lines)
        for index in range(start + 1, end):
            value = lines[index].strip()
            if value.startswith("[") and not value.startswith("[match."):
                end = index
                break
        ranges.append((start, end))
    return parsed, ranges


def exact_model_locations(asset_sources: dict[str, str]) -> dict[str, str]:
    locations: dict[str, str] = {}
    for label, source in asset_sources.items():
        parsed, _ = parse_asset(source, label)
        for match in parsed["match"]:
            exact_models = match.get("exact_model", [])
            if not isinstance(exact_models, list):
                raise fail(f"{label}: exact_model must be a list")
            for model_id in exact_models:
                if model_id in locations:
                    raise fail(f"duplicate exact model match for {model_id}")
                locations[model_id] = label
    return locations


def validate_coverage(capture: dict, asset_sources: dict[str, str]) -> None:
    locations = exact_model_locations(asset_sources)
    for model_id in capture["selectable_model_ids"]:
        if model_id not in locations:
            raise fail(f"selectable model {model_id} has no exact adapter match")


def capability_for(model: dict, label: str) -> dict | None:
    capabilities = model.get("capabilities")
    reasoning = capabilities.get("reasoning") if isinstance(capabilities, dict) else None
    if not isinstance(reasoning, dict):
        return None

    api = model.get("recommended_api")
    if api in ("responses", "chat-completions"):
        surface = "openai"
    elif api == "messages":
        surface = "messages"
    else:
        raise fail(f"{label}: unsupported reasoning surface {api!r} for {model['id']}")

    effort = reasoning.get("effort")
    if effort is not None and (
        not isinstance(effort, list)
        or any(not isinstance(item, str) or not item for item in effort)
        or len(effort) != len(set(effort))
    ):
        raise fail(f"{label}: catalog effort for {model['id']} must be a unique string list")
    if surface == "openai" and effort:
        effort_status = "supported"
        labels = effort
    else:
        effort_status = "unsupported"
        labels = None

    toggle = reasoning.get("toggle")
    if toggle is not None and not isinstance(toggle, bool):
        raise fail(f"{label}: catalog toggle for {model['id']} must be boolean")
    disable_status = (
        "supported"
        if toggle is True or (surface == "openai" and effort and "none" in effort)
        else "unsupported"
        if toggle is False
        else "unknown"
    )

    record = {
        "effort_status": effort_status,
        "accepted_effort_labels": labels,
        "disable_status": disable_status,
        "budget_status": "unsupported" if surface == "openai" else "unknown",
        "min_thinking_budget": None,
        "max_thinking_budget": None,
    }
    if surface == "messages" and "budget" in reasoning:
        budget = reasoning["budget"]
        if not isinstance(budget, dict):
            raise fail(f"{label}: catalog budget for {model['id']} must be an object")
        record["budget_status"] = "supported"
        for source_key, target_key in (("min", "min_thinking_budget"), ("max", "max_thinking_budget")):
            value = budget.get(source_key)
            if value is not None and (not isinstance(value, int) or isinstance(value, bool) or value < 0):
                raise fail(f"{label}: catalog budget bound for {model['id']} must be a non-negative integer")
            record[target_key] = value
    return record


def render_record(record: dict, captured_on: str, model_ids: list[str]) -> list[str]:
    source_ref = f"opencode_go_catalog.json#model:{','.join(model_ids)}/capabilities/reasoning"
    lines = ["[match.reasoning_capability]\n", f"{RECORD_START}\n"]
    lines.append(f"# Source: {captured_on} {source_ref}\n")
    lines.append(f'effort_status = {json.dumps(record["effort_status"])}\n')
    if record["accepted_effort_labels"] is not None:
        lines.append(f'accepted_effort_labels = {json.dumps(record["accepted_effort_labels"], ensure_ascii=False)}\n')
    lines.append(f'disable_status = {json.dumps(record["disable_status"])}\n')
    lines.append(f'budget_status = {json.dumps(record["budget_status"])}\n')
    for key in ("min_thinking_budget", "max_thinking_budget"):
        if record[key] is not None:
            lines.append(f"{key} = {record[key]}\n")
    lines.append(f"{RECORD_END}\n")
    return lines


def generated_header(captured_on: str) -> str:
    return (
        f"{HEADER_START}\n"
        "# Do not edit generated reasoning-capability records by hand.\n"
        f"# Capture: crates/codegg-core/assets/model-adapters/opencode_go_catalog.json; captured {captured_on}.\n"
        f"{HEADER_END}\n"
    )


def update_header(source: str, captured_on: str, label: str) -> str:
    block = generated_header(captured_on)
    start = source.find(HEADER_START)
    end = source.find(HEADER_END)
    if start == -1 and end == -1:
        return block + "\n" + source
    if start == -1 or end == -1 or end < start:
        raise fail(f"{label}: incomplete generated capture header")
    end += len(HEADER_END)
    if end < len(source) and source[end] == "\n":
        end += 1
    return source[:start] + block + source[end:]


def update_reasoning_records(source: str, models_by_id: dict[str, dict], label: str, captured_on: str) -> str:
    parsed, ranges = parse_asset(source, label)
    lines = source.splitlines(keepends=True)
    patches: list[tuple[int, int, list[str]]] = []

    for match, (start, end) in zip(parsed["match"], ranges):
        exact_models = match.get("exact_model", [])
        if not exact_models:
            continue
        current_models = [model_id for model_id in exact_models if model_id in models_by_id]
        if current_models and len(current_models) != len(exact_models):
            exact_line = next(
                (index for index in range(start + 1, end) if lines[index].strip().startswith("exact_model =")),
                None,
            )
            if exact_line is None or not lines[exact_line].rstrip().endswith("]"):
                raise fail(f"{label}: cannot rewrite stale exact models in this match clause")
            prefix = lines[exact_line][: lines[exact_line].index("exact_model =") + len("exact_model =")]
            newline = "\n" if lines[exact_line].endswith("\n") else ""
            patches.append((exact_line, exact_line + 1, [prefix + " " + json.dumps(current_models) + newline]))
        records = [capability_for(models_by_id[model_id], label) for model_id in current_models]
        if records and any(record != records[0] for record in records[1:]):
            raise fail(f"{label}: exact models with different catalog records need separate match clauses")
        record = records[0] if records else None

        capability_start = next(
            (index for index in range(start + 1, end) if lines[index].strip() == "[match.reasoning_capability]"),
            None,
        )
        if capability_start is None:
            if record is not None:
                insertion = end
                addition = render_record(record, captured_on, current_models)
                if insertion > 0 and lines[insertion - 1].strip():
                    addition.insert(0, "\n")
                patches.append((insertion, insertion, addition))
            continue

        record_start = next(
            (index for index in range(capability_start + 1, end) if lines[index].strip() == RECORD_START),
            None,
        )
        record_end = next(
            (index for index in range(record_start + 1, end) if lines[index].strip() == RECORD_END),
            None,
        ) if record_start is not None else None
        if record_start is not None and record_end is None:
            raise fail(f"{label}: incomplete generated reasoning record")

        if record_start is not None:
            if record is None:
                patches.append((capability_start, record_end + 1, []))
            else:
                fields = render_record(record, captured_on, current_models)[2:-1]
                patches.append((record_start + 1, record_end, fields))
            continue

        fields_end = capability_start + 1
        while fields_end < end:
            value = lines[fields_end].strip()
            if not value or value.startswith("#") or value.startswith("["):
                break
            if "=" not in value:
                raise fail(f"{label}: cannot parse reasoning record line {fields_end + 1}")
            fields_end += 1
        patches.append((capability_start, fields_end, render_record(record, captured_on, current_models) if record is not None else []))

    for start, end, replacement in sorted(patches, reverse=True):
        lines[start:end] = replacement
    return "".join(lines)


def generate_assets(capture: dict, models_by_id: dict[str, dict], asset_sources: dict[str, str]) -> dict[str, str]:
    validate_coverage(capture, asset_sources)
    expected = {}
    for label, source in asset_sources.items():
        updated = update_reasoning_records(source, models_by_id, label, capture["captured_on"])
        expected[label] = update_header(updated, capture["captured_on"], label)
    return expected


def run_self_test() -> None:
    fixture = {
        "format_version": 1,
        "source_url": SOURCE_URL,
        "captured_on": "2026-12-04",
        "wire_resolved_model_ids": ["fixture-model", "no-reasoning"],
        "selectable_model_ids": ["fixture-model", "no-reasoning"],
        "catalog": {
            "data": [
                {"id": "fixture-model", "type": "chat", "recommended_api": "responses", "capabilities": {"reasoning": {"supported": True, "effort": ["low", "high"]}}},
                {"id": "no-reasoning", "type": "chat", "recommended_api": "responses"},
            ]
        },
    }
    checked, models = validate_capture(fixture)
    source = (
        'schema_version = 1\n\n[adapter]\nid = "fixture"\nversion = 1\npriority = 1\ndescription = "fixture"\n\n'
        '[[match]]\nprovider = ["opencode_go"]\nexact_model = ["fixture-model"]\n\n'
        '[[match]]\nprovider = ["opencode_go"]\nexact_model = ["no-reasoning"]\n\n'
        '[tools]\ntext_tool_repair = "fenced_code"\n'
    )
    assets = {"fixture.toml": source}
    generated = generate_assets(checked, models, assets)["fixture.toml"]
    parsed = tomllib.loads(generated)
    if parsed["match"][0]["reasoning_capability"]["accepted_effort_labels"] != ["low", "high"]:
        raise fail("self-test: catalog labels were not generated in order")
    if "reasoning_capability" in parsed["match"][1]:
        raise fail("self-test: missing reasoning block did not remain unestablished")
    if parsed["tools"]["text_tool_repair"] != "fenced_code":
        raise fail("self-test: non-reasoning fields were changed")

    stale_reason_source = source.replace(
        'exact_model = ["fixture-model"]\n\n',
        'exact_model = ["fixture-model", "retired-model"]\n\n',
    )
    stale_reason_generated = generate_assets(checked, models, {"fixture.toml": stale_reason_source})["fixture.toml"]
    stale_reason_parsed = tomllib.loads(stale_reason_generated)
    if stale_reason_parsed["match"][0]["exact_model"] != ["fixture-model"]:
        raise fail("self-test: stale exact model was not removed from a current match")
    if "#model:fixture-model/capabilities/reasoning" not in stale_reason_generated:
        raise fail("self-test: current model provenance was not generated")
    if "retired-model/capabilities/reasoning" in stale_reason_generated:
        raise fail("self-test: stale model was included in reasoning provenance")

    def rejects_drift(candidate: str, expected: str, name: str) -> None:
        if candidate == expected:
            raise fail(f"self-test: {name} drift was not detected")

    changed_label = generated.replace('accepted_effort_labels = ["low", "high"]', 'accepted_effort_labels = ["low", "xhigh"]')
    rejects_drift(changed_label, generated, "changed label")
    stale_header = generated.replace("captured 2026-12-04", "captured 2026-12-03")
    rejects_drift(stale_header, generated, "stale source date")

    stale_clause = (
        '[[match]]\nprovider = ["opencode_go"]\nexact_model = ["retired-model"]\n'
        '[match.reasoning_capability]\neffort_status = "supported"\naccepted_effort_labels = ["low"]\n'
    )
    stale_source = source.replace('[tools]\n', stale_clause + '\n[tools]\n')
    stale_generated = generate_assets(checked, models, {"fixture.toml": stale_source})["fixture.toml"]
    if stale_generated == stale_source:
        raise fail("self-test: stale record was not removed")
    rejects_drift(stale_source, stale_generated, "stale record")

    mixed_source = source.replace(
        'exact_model = ["no-reasoning"]\n\n',
        'exact_model = ["no-reasoning", "retired-model"]\n'
        '[match.reasoning_capability]\neffort_status = "unsupported"\n'
        'disable_status = "unknown"\nbudget_status = "unsupported"\n\n',
    )
    mixed_generated = generate_assets(checked, models, {"fixture.toml": mixed_source})["fixture.toml"]
    mixed_parsed = tomllib.loads(mixed_generated)
    if "reasoning_capability" in mixed_parsed["match"][1]:
        raise fail("self-test: stale reasoning was retained for a current no-reasoning match")
    if mixed_parsed["match"][1]["exact_model"] != ["no-reasoning"]:
        raise fail("self-test: current exact models were not preserved while stale IDs were removed")

    missing_exact = dict(checked)
    missing_exact["wire_resolved_model_ids"] = ["fixture-model", "no-reasoning", "new-model"]
    missing_exact["selectable_model_ids"] = ["fixture-model", "no-reasoning", "new-model"]
    missing_exact["catalog"] = {"data": checked["catalog"]["data"] + [{"id": "new-model", "type": "chat"}]}
    bad_capture, bad_models = validate_capture(missing_exact)
    try:
        generate_assets(bad_capture, bad_models, assets)
    except ValueError:
        pass
    else:
        raise fail("self-test: missing exact selectable model was accepted")
    print("self-test passed: missing reasoning, preservation, label/date drift, stale records, and exact coverage")


def refresh_capture() -> None:
    current, _ = load_capture()
    request = Request(SOURCE_URL, headers={"Accept": "application/json", "User-Agent": "codegg-model-adapter-capture/1"})
    try:
        with urlopen(request, timeout=30) as response:
            catalog = json.loads(response.read().decode("utf-8"))
    except Exception as error:
        raise fail(f"cannot fetch provider catalog from {SOURCE_URL}: {error}") from error
    wire_ids = current["wire_resolved_model_ids"]
    wire_set = set(wire_ids)
    models = catalog.get("data") if isinstance(catalog, dict) else None
    if not isinstance(models, list):
        raise fail("provider response does not contain a catalog data list")
    selectable = sorted(
        model["id"]
        for model in models
        if isinstance(model, dict)
        and isinstance(model.get("id"), str)
        and model.get("type") == "chat"
        and model["id"] in wire_set
    )
    updated = {
        "format_version": 1,
        "source_url": SOURCE_URL,
        "captured_on": datetime.now(timezone.utc).date().isoformat(),
        "wire_resolved_model_ids": sorted(wire_ids),
        "selectable_model_ids": selectable,
        "catalog": catalog,
    }
    validate_capture(updated)
    CAPTURE_PATH.write_text(json.dumps(updated, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"refreshed {CAPTURE_PATH.relative_to(ROOT)} from {SOURCE_URL}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="check generated assets without writing")
    mode.add_argument("--self-test", action="store_true", help="exercise drift, coverage, and preservation checks")
    mode.add_argument("--refresh", action="store_true", help="fetch a dated provider catalog capture, then regenerate")
    args = parser.parse_args()
    try:
        if args.self_test:
            run_self_test()
            return 0
        if args.refresh:
            refresh_capture()
        capture, models = load_capture()
        sources = {str(path.relative_to(ROOT)): path.read_text(encoding="utf-8") for path in ASSET_PATHS}
        expected = generate_assets(capture, models, sources)
        if args.check:
            stale = [label for label, content in expected.items() if sources[label] != content]
            if stale:
                print("generated adapter drift: " + ", ".join(stale), file=sys.stderr)
                return 1
            print("capture and OpenCode Go reasoning records are current")
            return 0
        changed = []
        for path in ASSET_PATHS:
            label = str(path.relative_to(ROOT))
            if sources[label] != expected[label]:
                path.write_text(expected[label], encoding="utf-8")
                changed.append(label)
        if changed:
            print("updated generated reasoning records: " + ", ".join(changed))
        else:
            print("OpenCode Go reasoning records are already generated")
        return 0
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
