#!/usr/bin/env python3
"""Print the source-derived command-surface census.

The Rust parsers live in check_command_catalog_ownership.py. This script is
only a stable projection of those shared scanner results, not a second parser
or a hand-maintained command list.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import check_command_catalog_ownership as guard

ROOT = Path(__file__).resolve().parent.parent


def build_census(root: Path) -> dict[str, object]:
    catalog = guard.parse_catalog(guard.read(root / guard.CATALOG_PATH))
    tui_text = guard.read(root / guard.TUI_COMMAND_PATH)
    composer = guard.parse_composer_commands(tui_text)
    dispatch_text = guard.read(root / guard.DISPATCH_PATH)
    arms = guard.parse_dispatch_arms(dispatch_text)
    effects = guard.parse_effect_table(guard.read(root / guard.DAEMON_COMMANDS_PATH))
    effect_set = set(effects)
    catalog_by_spelling: dict[str, list[guard.CatalogCommand]] = {}
    for command in catalog:
        for spelling in {command.name, *command.aliases}:
            catalog_by_spelling.setdefault(spelling, []).append(command)

    rows: list[dict[str, object]] = []
    for row in composer:
        candidates = catalog_by_spelling.get(row.name, [])
        command = candidates[0] if len(candidates) == 1 else None
        catalog_id = command.command_id if command is not None else None
        forms = (
            [{"form": form.form, "kind": form.kind} for form in command.forms]
            if command is not None
            else []
        )
        daemon_forms = [form["form"] for form in forms if form["kind"] == "DaemonEffect"]
        served_forms = [
            form for form in daemon_forms if (catalog_id, form) in effect_set
        ]
        if daemon_forms:
            served = f"{len(served_forms)}/{len(daemon_forms)}"
        else:
            served = "frontend-only"
        rows.append(
            {
                "name": row.name,
                "action": f"{row.action_kind}::{row.action}",
                "catalog_id": catalog_id,
                "declared_kind": command.kind if command is not None else None,
                "forms": forms,
                "served": served,
                "arm": row.action in arms if row.action_kind == "Builtin" else None,
                "description": row.description,
            }
        )
    rows.sort(key=lambda item: (str(item["name"]), str(item["action"]), str(item["catalog_id"])))

    unserved = sorted(
        {
            (command.command_id, form.form)
            for command in catalog
            for form in command.forms
            if form.kind == "DaemonEffect"
            and (command.command_id, form.form) not in effect_set
        }
    )
    unexecutable = sorted(guard.derive_unexecutable_rows(root, composer, dispatch_text))
    stubs = sorted(guard.derive_stub_rows(root, composer, dispatch_text))
    duplicates = sorted(guard.derive_duplicate_rows(catalog, composer))
    out_of_guard = sorted(
        (row.name, f"{row.action_kind}::{row.action}")
        for row in composer
        if len(catalog_by_spelling.get(row.name, [])) != 1
    )
    routes = guard.parse_send_command_routes(guard.command_route_sources(root))
    counts = {
        "composer_rows": len(composer),
        "builtin_rows": sum(row.action_kind == "Builtin" for row in composer),
        "dialog_rows": sum(row.action_kind == "Dialog" for row in composer),
        "template_rows": sum(row.action_kind == "Template" for row in composer),
        "catalog_ids": len(catalog),
        "dispatch_arms": len(arms),
        "effect_rows": len(effects),
        "effect_ids": len({command_id for command_id, _ in effects}),
        "unserved_daemon_effect_forms": len(unserved),
        "unserved_via_send_command": sum(key in routes for key in unserved),
        "unexecutable_rows": len(unexecutable),
        "stubs": len(stubs),
    }
    return {
        "counts": counts,
        "rows": rows,
        "unserved": [{"id": command_id, "form": form} for command_id, form in unserved],
        "unexecutable": [{"id": command_id, "form": form} for command_id, form in unexecutable],
        "stubs": [{"id": command_id, "form": form} for command_id, form in stubs],
        "duplicates": [{"id": command_id, "form": form} for command_id, form in duplicates],
        "out_of_guard": [{"id": name, "form": form} for name, form in out_of_guard],
    }


def print_table(census: dict[str, object]) -> None:
    counts = census["counts"]
    assert isinstance(counts, dict)
    print("Census counts:")
    for key, value in counts.items():
        print(f"  {key}={value}")
    print()
    print("name\taction\tcatalog_id\tdeclared_kind\tforms\tserved\tarm\tdescription")
    for row in census["rows"]:
        assert isinstance(row, dict)
        fields = [
            str(row["name"]),
            str(row["action"]),
            str(row["catalog_id"] if row["catalog_id"] is not None else "—"),
            str(row["declared_kind"] if row["declared_kind"] is not None else "—"),
            json.dumps(row["forms"], ensure_ascii=False, sort_keys=True),
            str(row["served"]),
            "yes" if row["arm"] is True else "no" if row["arm"] is False else "—",
            json.dumps(row["description"], ensure_ascii=False),
        ]
        print("\t".join(fields))


def main() -> int:
    census = build_census(ROOT)
    if "--json" in sys.argv:
        print(json.dumps(census, ensure_ascii=False, sort_keys=True, indent=2))
    else:
        print_table(census)
    return 0


if __name__ == "__main__":
    sys.exit(main())
