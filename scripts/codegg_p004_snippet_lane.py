#!/usr/bin/env python3
"""Capture bounded P004 snippet interactions in an isolated tui-test session."""
from __future__ import annotations

import datetime as dt
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RECEIPTS = ROOT / "plans/closure/session-panel-information-and-snippet/receipts"
BINARY = ROOT / "target/debug/codegg"
UUID_RE = re.compile(r"(?<![0-9a-f])[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![0-9a-f])", re.I)


def main() -> int:
    tui_test = shutil.which("tui-test")
    if not tui_test:
        print("tui-test not found on PATH", file=sys.stderr)
        return 2
    if not BINARY.is_file():
        print(f"missing built CLI: {BINARY}", file=sys.stderr)
        return 2

    run_id = "p004-live-followup-" + dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    run_root = RECEIPTS / run_id
    if run_root.exists():
        print(f"receipt already exists: {run_root}", file=sys.stderr)
        return 2
    workspace = run_root / "workspace"
    tui_home = run_root / "home"
    xdg_config = run_root / "xdg-config"
    xdg_data = run_root / "xdg-data"
    daemon_home = run_root / "daemon"
    data_home = run_root / "data"
    temp_home = run_root / "tmp"
    for path in (workspace / ".codegg", tui_home, xdg_config, xdg_data, daemon_home, data_home, temp_home):
        path.mkdir(parents=True, exist_ok=True)
    (data_home / "codegg").mkdir(parents=True, exist_ok=True)
    config = workspace / ".codegg/codegg.jsonc"
    config.write_text("{}\n", encoding="utf-8")
    aliases = {
        "HOME": Path("/tmp") / f"p004h-{os.getpid()}",
        "XDG_CONFIG_HOME": Path("/tmp") / f"p004c-{os.getpid()}",
        "XDG_DATA_HOME": Path("/tmp") / f"p004x-{os.getpid()}",
        "TMPDIR": Path("/tmp") / f"p004t-{os.getpid()}",
        "CODEGG_DAEMON_HOME": Path("/tmp") / f"p004d-{os.getpid()}",
        "CODEGG_DATA_HOME": Path("/tmp") / f"p004b-{os.getpid()}",
    }
    alias_targets = {
        "HOME": tui_home,
        "XDG_CONFIG_HOME": xdg_config,
        "XDG_DATA_HOME": xdg_data,
        "TMPDIR": temp_home,
        "CODEGG_DAEMON_HOME": daemon_home,
        "CODEGG_DATA_HOME": data_home,
    }
    created_aliases: list[Path] = []
    for alias, target in alias_targets.items():
        link = aliases[alias]
        if link.exists() or link.is_symlink():
            print(f"isolated short path already exists: {link}", file=sys.stderr)
            return 2
        link.symlink_to(target, target_is_directory=True)
        created_aliases.append(link)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
        "HOME": str(aliases["HOME"]),
        "XDG_CONFIG_HOME": str(aliases["XDG_CONFIG_HOME"]),
        "XDG_DATA_HOME": str(aliases["XDG_DATA_HOME"]),
        "TMPDIR": str(aliases["TMPDIR"]),
        "CODEGG_DAEMON_HOME": str(aliases["CODEGG_DAEMON_HOME"]),
        "CODEGG_DATA_HOME": str(aliases["CODEGG_DATA_HOME"]),
        "CODEGG_TUI_CONFIG": str(config),
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
    }
    child_env = dict(env)
    child_env["HOME"] = str(tui_home)
    child_env["CODEGG_TUI_CONFIG"] = str(config)
    session = run_id
    results: list[dict[str, object]] = []
    captures: list[str] = []
    observed = {
        "empty_title_refusal": False,
        "tab_return_to_title": False,
        "edit_and_confirmed_delete": False,
        "single_token_insert": False,
        "panel_row_insert": False,
        "ambiguous_title_count_and_ids": False,
    }
    session_started = False
    error: str | None = None

    def invoke(*args: str, expected: int = 0) -> str:
        argv = [tui_test, "--verbose", "--session", session, *args]
        completed = subprocess.run(argv, cwd=workspace, env=env, capture_output=True, text=True)
        stdout = completed.stdout.strip()
        stderr = completed.stderr.strip()
        results.append({
            "invocation": " ".join(argv),
            "exit_code": completed.returncode,
            "stdout": stdout,
            "stderr": stderr,
        })
        if completed.returncode != expected:
            raise RuntimeError(f"{argv[1:]} exited {completed.returncode}; expected {expected}: {stderr or stdout}")
        return stdout

    def expect(text: str) -> str:
        return invoke("expect", "text", text, "--timeout", "15000")

    def capture(name: str) -> None:
        path = run_root / name
        invoke("screenshot", str(path))
        if not path.is_file() or path.stat().st_size == 0:
            raise RuntimeError(f"screenshot was not created: {path}")
        captures.append(name)

    try:
        validated = subprocess.run([str(BINARY), "validate", "--config", str(config)], cwd=workspace, env=env, capture_output=True, text=True)
        results.append({"invocation": f"{BINARY} validate --config {config}", "exit_code": validated.returncode, "stdout": validated.stdout.strip(), "stderr": validated.stderr.strip()})
        if validated.returncode != 0:
            raise RuntimeError(f"config validation exited {validated.returncode}: {validated.stderr or validated.stdout}")
        launch = ["run", "--backend", "xtermjs", "--cols", "150", "--rows", "45", "--cwd", str(workspace)]
        for key, value in child_env.items():
            launch.extend(["--env", f"{key}={value}"])
        launch.append(str(BINARY))
        invoke(*launch)
        session_started = True
        state = invoke("state")
        if "150" not in state or "45" not in state:
            raise RuntimeError(f"tui-test state did not report 150x45: {state}")
        invoke("expect", "mode", "alternate_screen", "--timeout", "30000")
        invoke("wait", "idle", "--timeout", "30000")
        initial_screen = invoke("text")
        if not initial_screen.strip():
            raise RuntimeError("TUI screen remained empty after the initial idle checkpoint")
        capture("p004-initial-150x45.png")

        invoke("submit", "/snippet add")
        invoke("key", "press", "Tab")
        invoke("type", "P004_EMPTY_TITLE_BODY")
        invoke("key", "press", "Enter")
        expect("a snippet needs a title")
        observed["empty_title_refusal"] = True
        capture("p004-empty-title-refusal-150x45.png")
        invoke("key", "press", "Esc")
        invoke("key", "press", "a")
        invoke("type", "P004 revisit")
        invoke("key", "press", "Tab")
        invoke("type", "echo P004_REVISIT_BODY")
        invoke("key", "press", "Tab")
        capture("p004-editor-tab-return-title-150x45.png")
        invoke("type", "--", "-RETURNED")
        invoke("key", "press", "Tab")
        invoke("key", "press", "Enter")
        expect("P004 revisit-RETURNED")
        observed["tab_return_to_title"] = True
        capture("p004-editor-tab-return-saved-150x45.png")

        invoke("key", "press", "e")
        edit_screen = invoke("text")
        if "enter saves" not in edit_screen or "echo P004_REVISIT_BODY" not in edit_screen:
            raise RuntimeError(f"e did not open the selected record editor: {edit_screen}")
        capture("p004-editor-e-open-150x45.png")
        invoke("type", " revised")
        expect("P004_REVISIT_BODY revised")
        capture("p004-editor-e-body-revised-150x45.png")
        invoke("key", "press", "Enter")
        expect("saved P004 revisit-RETURNED")
        invoke("key", "press", "d")
        deletion = invoke("text")
        if "? y confirms" not in deletion or "P004 revisit-RETURNED" not in deletion:
            raise RuntimeError(f"d did not show the selected-record confirmation: {deletion}")
        capture("p004-delete-confirm-150x45.png")
        invoke("key", "press", "Enter")
        deletion_result = invoke("text")
        if "no snippets yet" not in deletion_result.lower():
            raise RuntimeError(f"confirmed delete did not leave an empty list: {deletion_result}")
        observed["edit_and_confirmed_delete"] = True

        invoke("key", "press", "a")
        invoke("type", "weekly")
        invoke("key", "press", "Tab")
        invoke("type", "SINGLE_TOKEN_BODY")
        invoke("key", "press", "Enter")
        expect("weekly")
        invoke("key", "press", "Esc")
        invoke("submit", "/snippet weekly")
        expect("SINGLE_TOKEN_BODY")
        observed["single_token_insert"] = True
        capture("p004-single-token-insert-150x45.png")
        invoke("key", "press", *(["Backspace"] * len("SINGLE_TOKEN_BODY")))

        invoke("submit", "/snippet add")
        invoke("type", "P004 panel row")
        invoke("key", "press", "Tab")
        invoke("type", "PANEL_ROW_BODY")
        invoke("key", "press", "Enter")
        expect("P004 panel row")
        invoke("key", "press", "Esc")
        expect("P004 panel row")
        capture("p004-panel-row-before-activation-150x45.png")
        invoke("mouse", "click", "--on-text", "P004 panel row")
        panel_after_click = invoke("text")
        if "PANEL_ROW_BODY" in panel_after_click:
            observed["panel_row_insert"] = True
            capture("p004-panel-row-insert-150x45.png")
            invoke("key", "press", *(["Backspace"] * len("PANEL_ROW_BODY")))
        else:
            capture("p004-panel-row-click-no-insert-150x45.png")

        for index in (1, 2):
            invoke("submit", "/snippet add")
            invoke("type", "P004 ambiguous")
            invoke("key", "press", "Tab")
            invoke("type", f"DUPLICATE_BODY_{index}")
            invoke("key", "press", "Enter")
            expect("saved P004 ambiguous")
            invoke("key", "press", "Esc")
        invoke("submit", "/snippet P004 ambiguous")
        ambiguous = invoke("text")
        if "2 snippets are titled P004 ambiguous:" in ambiguous and len(UUID_RE.findall(ambiguous)) >= 2:
            observed["ambiguous_title_count_and_ids"] = True
            capture("p004-ambiguous-title-refusal-150x45.png")
        else:
            capture("p004-ambiguous-title-result-not-proven-150x45.png")
    except Exception as exc:  # retain the partial receipt and exact command result
        error = str(exc)
    finally:
        if session_started:
            try:
                invoke("close")
            except Exception as exc:
                error = error or f"session close failed: {exc}"
        stopped = subprocess.run([str(BINARY), "daemon", "stop"], cwd=workspace, env=env, capture_output=True, text=True)
        results.append({"invocation": f"{BINARY} daemon stop", "exit_code": stopped.returncode, "stdout": stopped.stdout.strip(), "stderr": stopped.stderr.strip()})
        if stopped.returncode != 0 and not error:
            error = f"isolated CodeGG daemon stop exited {stopped.returncode}: {stopped.stderr or stopped.stdout}"
        tui_stopped = subprocess.run([tui_test, "--session", session, "daemon", "stop"], cwd=workspace, env=env, capture_output=True, text=True)
        results.append({"invocation": f"{tui_test} --session {session} daemon stop", "exit_code": tui_stopped.returncode, "stdout": tui_stopped.stdout.strip(), "stderr": tui_stopped.stderr.strip()})
        if tui_stopped.returncode not in (0, 3) and not error:
            error = f"isolated tui-test daemon stop exited {tui_stopped.returncode}: {tui_stopped.stderr or tui_stopped.stdout}"
        for link in reversed(created_aliases):
            link.unlink()

    receipt = {
        "schema_version": 1,
        "run_id": run_id,
        "recorded_on": dt.datetime.now().date().isoformat(),
        "worktree": str(ROOT),
        "branch": "feat/auto-20261128-eff72923",
        "isolation": {"root": str(run_root) + "/", "workspace": "workspace/", "config": "workspace/.codegg/codegg.jsonc (contents: {})", "daemon_home": "daemon/", "data_home": "data/", "tui_home": "home/", "environment": "isolated HOME, XDG_CONFIG_HOME, XDG_DATA_HOME, TMPDIR, CODEGG_DAEMON_HOME and CODEGG_DATA_HOME"},
        "terminal": {"columns": 150, "rows": 45},
        "command_results": results,
        "captures": captures,
        "live_observations": observed,
        "remaining_live_gates": [
            "Unknown/Loading versus verified-empty correlation",
            "controlled failed-list and older-daemon unknown-tag refusal",
            "compare-and-set conflict and re-list",
            "title completion rows for /snippet and /snippet edit",
            *(["edit and confirmed-delete live gestures"] if not observed["edit_and_confirmed_delete"] else []),
            *(["single-token title insertion live"] if not observed["single_token_insert"] else []),
            *(["panel-row insertion live"] if not observed["panel_row_insert"] else []),
            *(["ambiguous-title count and ids live"] if not observed["ambiguous_title_count_and_ids"] else []),
            *(["Tab return to title live"] if not observed["tab_return_to_title"] else []),
        ],
        "error": error,
    }
    receipt_path = run_root / "receipt.json"
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"receipt": str(receipt_path), "error": error, "captures": captures}, indent=2))
    return 1 if error else 0


if __name__ == "__main__":
    raise SystemExit(main())
