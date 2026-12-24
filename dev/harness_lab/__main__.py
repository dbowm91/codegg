from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile
import time
from datetime import datetime, timezone
from typing import Optional

from .supervisor import HarnessError, lane_root as supervisor_lane_root, run_exec_trial, run_smoke, run_tool_trial
from . import autonomy as autonomy_module
from . import autonomy_run as autonomy_run_module
from . import budget
from . import campaign_authorization
from . import efficiency
from . import ledger
from . import improve
from . import scoring
from . import pilot as pilot_module
from . import sustained as sustained_module


def _safe_runner_failure_class(error: Exception) -> str:
    """Map runner failures to a fixed public class without retaining details."""
    if isinstance(error, HarnessError):
        return "harness_error"
    if isinstance(error, budget.BudgetExhausted):
        return "budget_exhausted"
    if isinstance(error, TimeoutError):
        return "timeout"
    if isinstance(error, OSError):
        return "os_error"
    if isinstance(error, ValueError):
        return "value_error"
    if isinstance(error, RuntimeError):
        return "runtime_error"
    return "unexpected_exception"


_SAFE_RUNNER_FAILURE_SITE_MODULE = re.compile(
    r"dev\.harness_lab(?:\.[A-Za-z_][A-Za-z0-9_]*)+\Z"
)
_SAFE_RUNNER_FAILURE_SITE_FUNCTION = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\Z")
_SAFE_RUNNER_BUILTIN_EXCEPTION_TYPES = frozenset({
    "AssertionError", "AttributeError", "BlockingIOError", "BrokenPipeError",
    "ChildProcessError", "ConnectionAbortedError", "ConnectionError",
    "ConnectionRefusedError", "ConnectionResetError", "EOFError", "ExceptionGroup",
    "FileNotFoundError", "ImportError", "IndexError", "InterruptedError", "IsADirectoryError",
    "KeyError", "LookupError", "MemoryError", "ModuleNotFoundError", "NameError",
    "NotADirectoryError", "NotImplementedError", "OSError", "OverflowError", "PermissionError",
    "ProcessLookupError", "RuntimeError", "StopIteration", "SyntaxError", "SystemError",
    "TimeoutError", "TypeError", "UnicodeDecodeError", "UnicodeEncodeError", "UnicodeError",
    "UnicodeTranslateError", "ValueError", "ZeroDivisionError",
})
_SAFE_RUNNER_EXCEPTION_TYPE_ALIASES = ("HarnessError", "HarnessTimeout", "HarnessTurnFailure")
_SAFE_RUNNER_EXCEPTION_LINE_MAX = 1_000_000


def _safe_runner_exception_type(error: Exception) -> str:
    """Return a fixed exception type label without retaining provider text."""
    for alias in _SAFE_RUNNER_EXCEPTION_TYPE_ALIASES:
        known_type = globals().get(alias)
        if isinstance(known_type, type) and isinstance(error, known_type):
            return alias
    for error_type in type(error).__mro__:
        module = getattr(error_type, "__module__", None)
        name = getattr(error_type, "__name__", None)
        if (module == "builtins" and isinstance(name, str)
                and name in _SAFE_RUNNER_BUILTIN_EXCEPTION_TYPES):
            return name
    return "non_builtin_exception"


def _safe_runner_failure_sites(error: Exception) -> dict[str, object]:
    """Project bounded in-repository frame names, without paths, lines, or locals."""
    sites: list[str] = []
    traceback = error.__traceback__
    while traceback is not None:
        frame = traceback.tb_frame
        module = frame.f_globals.get("__name__")
        function = frame.f_code.co_name
        if (isinstance(module, str) and ".tests." not in module
                and _SAFE_RUNNER_FAILURE_SITE_MODULE.fullmatch(module)
                and _SAFE_RUNNER_FAILURE_SITE_FUNCTION.fullmatch(function)):
            site = f"{module}:{function}"
            if len(site) <= 192 and site not in sites:
                sites.append(site)
        traceback = traceback.tb_next
    sites = sites[-8:]
    return {"state": "observed" if sites else "unavailable", "sites": sites}


def _safe_runner_failure_context(error: Exception) -> dict[str, object]:
    """Project allowlisted exception types and in-repository call-site lines."""
    locations: list[dict[str, object]] = []
    traceback = error.__traceback__
    while traceback is not None:
        frame = traceback.tb_frame
        module = frame.f_globals.get("__name__")
        function = frame.f_code.co_name
        line = traceback.tb_lineno
        if (isinstance(module, str) and ".tests." not in module
                and _SAFE_RUNNER_FAILURE_SITE_MODULE.fullmatch(module)
                and _SAFE_RUNNER_FAILURE_SITE_FUNCTION.fullmatch(function)
                and isinstance(line, int) and not isinstance(line, bool)
                and 1 <= line <= _SAFE_RUNNER_EXCEPTION_LINE_MAX):
            location = {"site": f"{module}:{function}", "line": line}
            if location not in locations:
                locations.append(location)
        traceback = traceback.tb_next
    locations = locations[-8:]
    return {
        "state": "observed" if locations else "unavailable",
        "exception_type": _safe_runner_exception_type(error),
        "locations": locations,
    }


def _sustained_plans(trials: int) -> list:
    """Build the trial plan for a sustained scenario.

    The sequence alternates the two frozen tasks and injects the two
    interruption kinds at fixed positions, so the scenario always covers a
    normal trial, a cancelled trial, and an abruptly dropped ACP connection.
    """
    tasks = list(pilot_module.FROZEN_TASKS)
    plans = []
    for index in range(trials):
        task = tasks[index % len(tasks)]
        fault = None
        if index == 3:
            fault = "cancel"
        elif index == 7:
            fault = "abrupt_acp_drop"
        elif index == 11:
            fault = "cancel"
        elif index == 15:
            fault = "abrupt_acp_drop"
        plans.append(sustained_module.TrialPlan(
            trial_id=f"trial-{index:02d}-{task}-{fault or 'clean'}",
            task=task, fault=fault))
    return plans


def _add_budget_arguments(parser: argparse.ArgumentParser) -> None:
    """Attach the budget admission gate to a command that can reach a provider.

    The gate is fail-closed: a live trial must present a budget policy whose
    enforceable cap the controller verified, and the trial is refused before
    anything is spawned when it cannot.
    """
    parser.add_argument("--budget", type=Path,
                        help="JSON budget policy document for the trial's enforceable caps")
    parser.add_argument("--live-provider", action="store_true",
                        help="declare that this trial reaches a live provider; requires --budget and a verified cap")


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="python -m dev.harness_lab")
    commands = parser.add_subparsers(dest="command", required=True)
    doctor = commands.add_parser("doctor", help="check local harness prerequisites")
    doctor.add_argument("--binary", type=Path, default=os.environ.get("CODEGG_HARNESS_BINARY"))
    smoke = commands.add_parser("smoke", help="prove two isolated native ACP lanes")
    smoke.add_argument("--binary", type=Path, default=os.environ.get("CODEGG_HARNESS_BINARY"))
    smoke.add_argument("--subjects", type=int, default=2)
    smoke.add_argument("--timeout", type=float, default=20.0)
    smoke.add_argument("--output-dir", type=Path)
    smoke.add_argument("--unattended-profile", choices=("workspace-write", "full-host"))
    tool = commands.add_parser("tool-trial", help="run a local fixture provider through the native ACP tool broker")
    tool.add_argument("--binary", type=Path, default=os.environ.get("CODEGG_HARNESS_BINARY"))
    tool.add_argument("--profile", choices=("workspace-write", "full-host"), required=True)
    tool.add_argument("--timeout", type=float, default=45.0)
    tool.add_argument("--deny-bash", action="store_true", help="prove explicit bash deny remains effective")
    _add_budget_arguments(tool)
    evaluate = commands.add_parser("evaluate", help="run and independently verify the deterministic native tool fixture")
    evaluate.add_argument("--binary", type=Path, default=os.environ.get("CODEGG_HARNESS_BINARY"))
    evaluate.add_argument("--ledger", type=Path, required=True)
    evaluate.add_argument("--profile", choices=("workspace-write", "full-host"), default="workspace-write")
    evaluate.add_argument("--candidate", default="current")
    evaluate.add_argument("--task-id", default="safe-bash-write")
    evaluate.add_argument("--group-id", default="native-tool-smoke")
    evaluate.add_argument("--suite", type=Path, help="versioned JSONL case manifest (one task per line)")
    evaluate.add_argument("--timeout", type=float, default=60.0)
    evaluate.add_argument("--max-wallclock", type=float, default=600.0)
    evaluate.add_argument("--max-measurement-retries", type=int, default=2,
                          help="how many times one pair may be re-run after a "
                               "measurement failure, across every resume")
    evaluate.add_argument("--max-trials", type=int, default=100)
    evaluate.add_argument("--deny-bash", action="store_true")
    evaluate.add_argument("--resume-candidate", action="store_true",                          help="resume missing task/repeat pairs for an interrupted candidate")
    _add_budget_arguments(evaluate)
    report = commands.add_parser("report", help="summarize a frozen ledger without provider calls")
    report.add_argument("--ledger", type=Path, required=True)
    attribution = commands.add_parser("attribution", help="classify one bounded causal trace without provider calls")
    attribution.add_argument("--trace", type=Path, required=True)
    attribution.add_argument("--receipt", type=Path, required=True)
    intake = commands.add_parser("intake", help="trusted offline current-defect intake")
    intake_commands = intake.add_subparsers(dest="intake_action", required=True)
    intake_reproduce = intake_commands.add_parser("reproduce", help="run the allowlisted native test in two private lanes")
    intake_reproduce.add_argument("--repository", type=Path, default=Path.cwd())
    intake_reproduce.add_argument("--defect-id", required=True)
    intake_reproduce.add_argument("--output", type=Path, required=True)
    intake_validate = intake_commands.add_parser("validate", help="rerun trusted reproduction and validate a dossier")
    intake_validate.add_argument("--repository", type=Path, default=Path.cwd())
    intake_validate.add_argument("--dossier", type=Path, required=True)
    intake_report = intake_commands.add_parser("report", help="render a compact stored dossier report")
    intake_report.add_argument("--dossier", type=Path, required=True)
    replay = commands.add_parser("replay", help="re-run a deterministic verifier from captured artifacts")
    replay.add_argument("--ledger", type=Path, required=True)
    replay.add_argument("--run-id", required=True)
    compare = commands.add_parser("compare", help="compare candidates on paired task IDs")
    compare.add_argument("--ledger", type=Path, required=True)
    compare.add_argument("--left", required=True)
    compare.add_argument("--right", required=True)
    efficiency_validate = commands.add_parser(
        "efficiency-validate", help="validate a content-free efficiency pre-registration offline")
    efficiency_validate.add_argument("--manifest", type=Path, required=True)
    efficiency_compare = commands.add_parser(
        "efficiency-compare", help="compare manifest-bound immutable ledger rows offline")
    efficiency_compare.add_argument("--manifest", type=Path, required=True)
    efficiency_compare.add_argument("--ledger", type=Path, required=True)
    efficiency_compare.add_argument("--output", type=Path,
                                    help="atomically write the comparison receipt instead of printing it")
    improve_cmd = commands.add_parser("improve", help="run a bounded manual dry-run or one scoped OpenCode proposal")
    improve_cmd.add_argument("--proposer", choices=("manual", "opencode"), required=True)
    improve_cmd.add_argument("--max-iterations", type=int, default=1)
    improve_cmd.add_argument("--max-candidate-retries", type=int, default=0)
    improve_cmd.add_argument("--dry-run", action="store_true")
    improve_cmd.add_argument("--checkpoint", type=Path, default=Path("/tmp/codegg-harness-improve.json"))
    improve_cmd.add_argument("--worktree", type=Path)
    improve_cmd.add_argument("--prompt")
    improve_cmd.add_argument("--allow-prefix", action="append", default=[])
    improve_cmd.add_argument("--timeout", type=float, default=300.0)
    improve_cmd.add_argument("--model", default=None,
                             help="pin the OpenCode proposer to one approved provider/model route")
    _add_budget_arguments(improve_cmd)
    optimize = commands.add_parser("optimize", help="run a bounded multi-iteration assess/correct/retest controller")
    optimize.add_argument("--repository", type=Path, default=Path.cwd())
    optimize.add_argument("--suite", type=Path, required=True)
    optimize.add_argument("--ledger", type=Path, required=True)
    optimize.add_argument("--baseline", required=True)
    optimize.add_argument("--candidate-root", type=Path, required=True)
    optimize.add_argument("--target-root", type=Path, required=True)
    optimize.add_argument("--checkpoint", type=Path, required=True)
    optimize.add_argument("--allow-prefix", action="append", required=True)
    optimize.add_argument("--prompt", required=True)
    optimize.add_argument("--max-iterations", type=int, default=3)
    optimize.add_argument("--max-candidate-retries", type=int, default=0)
    optimize.add_argument("--max-wallclock", type=float, default=3600.0)
    optimize.add_argument("--timeout", type=float, default=900.0)
    optimize.add_argument("--resume", action="store_true")
    optimize.add_argument("--model", default=None,
                          help="pin the OpenCode proposer to one approved provider/model route")
    _add_budget_arguments(optimize)
    qualify = commands.add_parser("qualify", help="build, test, and paired-ACP-evaluate a scoped candidate")
    qualify.add_argument("--worktree", type=Path, required=True)
    qualify.add_argument("--suite", type=Path, required=True)
    qualify.add_argument("--ledger", type=Path, required=True)
    qualify.add_argument("--baseline", required=True)
    qualify.add_argument("--candidate", required=True)
    qualify.add_argument("--target-dir", type=Path, required=True)
    qualify.add_argument("--allow-prefix", action="append", default=[])
    qualify.add_argument("--proposer", choices=("manual", "opencode"), default="manual")
    qualify.add_argument("--prompt")
    qualify.add_argument("--timeout", type=float, default=900.0)
    qualify.add_argument("--max-wallclock", type=float, default=3600.0)
    qualify.add_argument("--checkpoint", type=Path, default=Path("/tmp/codegg-harness-qualification.json"))
    qualify.add_argument("--resume", action="store_true")
    qualify.add_argument("--max-candidate-retries", type=int, default=0,
                         help="bounded OpenCode compile-correction retries; zero disables retries")
    qualify.add_argument("--model", default=None,
                         help="pin the OpenCode proposer to one approved provider/model route")
    _add_budget_arguments(qualify)
    budget_check = commands.add_parser(
        "budget-check",
        help="report the budget admission decision for a trial policy; provider-free")
    budget_check.add_argument("--budget", type=Path, required=True,
                              help="JSON budget policy document for the trial's enforceable caps")
    candidate_tree = commands.add_parser("candidate-worktree", help="create a new isolated local candidate branch/worktree")
    candidate_tree.add_argument("--repository", type=Path, default=Path.cwd())
    candidate_tree.add_argument("--branch", required=True)
    candidate_tree.add_argument("--destination", type=Path, required=True)
    candidate_tree.add_argument("--base-revision", required=True)
    pilot = commands.add_parser(
        "pilot",
        help="run one frozen task fixture against a live approved route and record a receipt")
    pilot.add_argument("--task", required=True, choices=list(pilot_module.FROZEN_TASKS),
                       help="frozen pilot task id")
    pilot.add_argument("--model", required=True,
                       help="provider/model composite, for example opencode_go/muse-spark-1.3-contributor")
    pilot.add_argument("--binary", type=Path, default=None,
                       help="CodeGG binary under test; defaults to the debug build")
    pilot.add_argument("--profile", default="workspace-write",
                       choices=["workspace-write", "full-host"])
    pilot.add_argument("--timeout", type=float, default=pilot_module.DEFAULT_TIMEOUT_SECONDS)
    pilot.add_argument("--output", type=Path, default=None,
                       help="where to write the receipt JSON; stdout when absent")
    pilot.add_argument("--lane-root", type=Path, default=None,
                       help="private lane directory; a temporary lane when absent")
    _add_budget_arguments(pilot)
    sustained = commands.add_parser(
        "sustained",
        help="run an unattended sequence of live trials with bounded resource limits")
    sustained.add_argument("--model", required=True,
                           help="provider/model composite for every trial in the scenario")
    sustained.add_argument("--binary", type=Path, default=None)
    sustained.add_argument("--profile", default="workspace-write",
                           choices=["workspace-write", "full-host"])
    sustained.add_argument("--trials", type=int, default=24,
                           help="number of live trials in the scenario")
    sustained.add_argument("--per-trial-wallclock", type=float, default=600.0)
    sustained.add_argument("--scenario-wallclock", type=float, default=None,
                           help="the cumulative wallclock the whole scenario may "
                                "consume; the scenario stops before it crosses it")
    sustained.add_argument("--max-provider-requests", type=int, default=None,
                           help="scenario-level provider-request ceiling, independent of the policy")
    sustained.add_argument("--output", type=Path, default=None)
    sustained.add_argument("--lane-root", type=Path, default=None)
    _add_budget_arguments(sustained)
    autonomy = commands.add_parser(
        "autonomy",
        help="run autonomy taxonomy cases against a live approved route and record a receipt")
    autonomy.add_argument("--model", required=True,
                           help="provider/model composite, for example opencode_go/muse-spark-1.3-contributor")
    autonomy.add_argument("--case", action="append", default=None,
                           help="case id to run; repeatable. Defaults to every supported case")
    autonomy.add_argument("--case-manifest", type=Path, default=None,
                          help="load a separately versioned autonomy manifest")
    autonomy.add_argument("--binary", type=Path, default=None,
                           help="CodeGG binary under test; defaults to the debug build")
    autonomy.add_argument("--profile", default="workspace-write",
                           choices=["workspace-write", "full-host"])
    autonomy.add_argument("--timeout", type=float, default=900.0)
    autonomy.add_argument("--min-free-disk-bytes", type=int, default=None,
                          help="cancel the active case if free disk falls below this value")
    autonomy.add_argument("--output", type=Path, default=None,
                           help="where to write the receipt JSON; stdout when absent")
    autonomy.add_argument("--lane-root", type=Path, default=None,
                           help="private lane directory; a temporary lane when absent")
    autonomy.add_argument("--campaign-ledger", type=Path, default=None,
                          help="durable campaign authorization ledger required for H007")
    autonomy.add_argument("--campaign-preflight", type=Path, default=None,
                          help="canonical pre-provider campaign identity record required for H007")
    autonomy.add_argument("--campaign-evidence", type=Path, default=None,
                          help="safe campaign diagnostic output path required for H007")
    _add_budget_arguments(autonomy)
    autonomy_compare = commands.add_parser(
        "autonomy-compare",
        help="run the taxonomy on a baseline binary and a candidate binary and score the pair")
    autonomy_compare.add_argument("--model", required=True)
    autonomy_compare.add_argument("--baseline-binary", type=Path, required=True,
                                  help="the baseline CodeGG binary")
    autonomy_compare.add_argument("--candidate-binary", type=Path, required=True,
                                  help="the candidate CodeGG binary")
    autonomy_compare.add_argument("--case", action="append", default=None,
                                  help="case id to compare; repeatable. Defaults to every supported case")
    autonomy_compare.add_argument("--manifest", type=Path, default=None,
                                  help="optional directory containing a frozen cases.jsonl manifest")
    autonomy_compare.add_argument("--repetitions", type=int, default=3,
                                  help="paired repetitions per case (default: 3)")
    autonomy_compare.add_argument("--seed", type=int, default=20261028,
                                  help="recorded seed used to randomize case and arm order")
    autonomy_compare.add_argument("--profile", default="workspace-write",
                                  choices=["workspace-write", "full-host"])
    autonomy_compare.add_argument("--timeout", type=float, default=900.0)
    autonomy_compare.add_argument("--output", type=Path, default=None,
                                  help="where to write the comparison JSON; stdout when absent")
    autonomy_compare.add_argument("--lane-root", type=Path, default=None)
    autonomy_compare.add_argument("--resume-from", type=Path, default=None,
                                  help="resume only refused rows from a frozen JSONL checkpoint")
    autonomy_compare.add_argument("--prior-provider-requests", type=int, default=0)
    autonomy_compare.add_argument("--prior-allowance-usd", type=float, default=0.0)
    autonomy_compare.add_argument("--prior-elapsed-seconds", type=float, default=0.0)
    _add_budget_arguments(autonomy_compare)
    autonomy_rescore = commands.add_parser(
        "autonomy-rescore",
        help="re-score two recorded autonomy sides with the current score contract")
    autonomy_rescore.add_argument("--baseline-runs", type=Path, required=True,
                                  help="the recorded baseline side: a comparison JSON, or a suite JSON")
    autonomy_rescore.add_argument("--candidate-runs", type=Path, required=True,
                                  help="the recorded candidate side: a comparison JSON, or a suite JSON")
    autonomy_rescore.add_argument("--output", type=Path, default=None,
                                  help="where to write the re-scored comparison JSON; stdout when absent")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        # The budget admission gate runs before anything else so a live trial
        # that cannot prove an enforceable cap never reaches a provider, a
        # daemon, or a subprocess.
        admitted_budget = _require_budget_admission(args)
        spend_guard = None if admitted_budget is None else budget.SpendGuard(admitted_budget)
        if args.command == "doctor":
            binary = _binary(args.binary)
            print(json.dumps({"ok": True, "binary": str(binary), "sha256": _sha256(binary)}, sort_keys=True))
            return 0
        if args.command == "report":
            print(json.dumps(ledger.report(args.ledger), sort_keys=True))
            return 0
        if args.command == "attribution":
            from . import causal_trace
            rows = causal_trace.read_trace(args.trace)
            receipt = json.loads(args.receipt.read_text(encoding="utf-8"))
            if not isinstance(receipt, dict):
                raise HarnessError("causal attribution receipt must be a JSON object")
            trace_identity = {(row.get("run_id"), row.get("case_id"), row.get("source_sha256"),
                               row.get("binary_sha256")) for row in rows}
            if len(trace_identity) > 1:
                raise HarnessError("causal trace mixes run or subject identities")
            if not rows:
                raise HarnessError("causal trace is empty")
            _run_id, case_id, source_sha, binary_sha = next(iter(trace_identity))
            receipt_case = receipt.get("case_id", receipt.get("task_id"))
            manifest = receipt.get("ledger_manifest")
            manifest_subject = manifest.get("subject") if isinstance(manifest, dict) else None
            receipt_source = receipt.get("source_revision")
            if receipt_source is None and isinstance(manifest_subject, dict):
                receipt_source = manifest_subject.get("revision")
            receipt_binary = receipt.get("binary_sha256")
            if receipt_binary is None and receipt.get("task_id") is not None:
                # The deterministic supervisor's legacy field is named
                # source_sha256 but carries the executable digest.
                receipt_binary = receipt.get("source_sha256")
            if receipt_case != case_id:
                raise HarnessError("causal trace case identity does not match its receipt")
            if receipt_source is not None and receipt_source != source_sha:
                raise HarnessError("causal trace source identity does not match its receipt")
            if receipt_binary is not None and receipt_binary != binary_sha:
                raise HarnessError("causal trace binary identity does not match its receipt")
            trace_receipt = receipt.get("causal_trace")
            if isinstance(trace_receipt, dict):
                digest = hashlib.sha256(args.trace.read_bytes()).hexdigest()
                if trace_receipt.get("sha256") != digest:
                    raise HarnessError("causal trace bytes do not match the receipt digest")
            print(json.dumps(causal_trace.attribution_report(rows, receipt), sort_keys=True))
            return 0
        if args.command == "intake":
            from . import current_defect_intake
            if args.intake_action == "reproduce":
                dossier = current_defect_intake.reproduce_current_defect(
                    args.repository, defect_id=args.defect_id)
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(json.dumps(dossier, sort_keys=True, indent=2) + "\n",
                                       encoding="utf-8")
                print(json.dumps(current_defect_intake.report_dossier(dossier), sort_keys=True))
                return 0
            dossier = json.loads(args.dossier.read_text(encoding="utf-8"))
            if not isinstance(dossier, dict):
                raise HarnessError("current-defect dossier must be a JSON object")
            if args.intake_action == "report":
                report = current_defect_intake.report_dossier(dossier)
            else:
                report = current_defect_intake.validate_dossier(
                    args.repository, dossier)
            print(json.dumps(report, sort_keys=True))
            return 0
        if args.command == "replay":
            print(json.dumps(ledger.replay(args.ledger, args.run_id), sort_keys=True))
            return 0
        if args.command == "compare":
            print(json.dumps(ledger.compare(args.ledger, args.left, args.right), sort_keys=True))
            return 0
        if args.command == "efficiency-validate":
            manifest = efficiency.load_manifest(args.manifest)
            print(json.dumps(efficiency.validation_receipt(manifest), sort_keys=True))
            return 0
        if args.command == "efficiency-compare":
            result = efficiency.compare_ledger(args.ledger, args.manifest)
            if args.output is None:
                print(json.dumps(result, sort_keys=True))
            else:
                ledger._atomic_json(args.output, result)
                print(json.dumps({"ok": True, "output": str(args.output),
                                  "decision": result["outcome"]["decision"]}, sort_keys=True))
            return 0 if result["outcome"]["decision"] == scoring.DECISION_ACCEPTED else 2
        if args.command == "improve":
            if args.proposer == "manual" and args.dry_run:
                result = improve.manual_dry_run(args.checkpoint, args.max_iterations, args.max_candidate_retries)
            elif args.proposer == "opencode" and args.worktree and args.prompt and args.allow_prefix:
                result = improve.opencode_propose(args.worktree, args.prompt, tuple(args.allow_prefix),
                                                 args.timeout, model=args.model, spend_guard=spend_guard)
            else:
                raise HarnessError("manual mode requires --dry-run; OpenCode mode requires --worktree, --prompt, and at least one --allow-prefix")
            print(json.dumps(result, sort_keys=True))
            return 0 if result.get("status") != "BLOCKED" else 2
        if args.command == "sustained":
            if not getattr(args, "live_provider", False):
                raise HarnessError(
                    "the sustained command always reaches a live provider; pass --live-provider "
                    "together with an admitted --budget policy")
            policy = _budget_policy(getattr(args, "budget", None))
            plans = _sustained_plans(args.trials)
            receipt = sustained_module.run_sustained_scenario(
                _binary(args.binary), args.model, budget_policy=policy, plans=plans,
                profile=args.profile, root=args.lane_root,
                per_trial_wallclock=args.per_trial_wallclock,
                scenario_wallclock=args.scenario_wallclock,
                max_provider_requests=args.max_provider_requests)
            rendered = json.dumps(receipt, indent=2, sort_keys=True)
            if args.output is not None:
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(rendered, encoding="utf-8")
                print(json.dumps({"attempted": receipt["attempted_trials"],
                                  "unattempted": receipt["unattempted_trials"],
                                  "solved": receipt["solved_trials"],
                                  "stopped": receipt["stopped_trials"],
                                  "elapsed_ms": receipt["elapsed_ms"],
                                  "stopped_reason": receipt["stopped_reason"],
                                  "output": str(args.output)}, sort_keys=True))
            else:
                print(rendered)
            return 0 if receipt["unattempted_trials"] == 0 else 2
        if args.command == "budget-check":
            admission = _budget_admission(args.budget)
            print(json.dumps(admission.as_dict(), sort_keys=True))
            return 0 if admission.status == budget.STATUS_ADMITTED else 2
        if args.command == "pilot":
            # The pilot always reaches a live provider, so the declaration is
            # not optional: a run that did not name a live provider and an
            # admitted budget never starts.
            if not getattr(args, "live_provider", False):
                raise HarnessError(
                    "the pilot command always reaches a live provider; pass --live-provider "
                    "together with an admitted --budget policy")
            policy = _budget_policy(getattr(args, "budget", None))
            receipt = pilot_module.run_live_task(
                _binary(args.binary), args.task, args.model, budget_policy=policy,
                profile=args.profile, root=args.lane_root, timeout=args.timeout)
            rendered = json.dumps(receipt, indent=2, sort_keys=True)
            if args.output is not None:
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(rendered, encoding="utf-8")
                print(json.dumps({"ok": receipt["ok"], "output": str(args.output),
                                  "task_id": receipt["task_id"], "model": receipt["model"],
                                  "terminal": receipt["terminal"]}, sort_keys=True))
            else:
                print(rendered)
            return 0 if receipt["ok"] else 2
        if args.command == "autonomy":
            # An autonomy case always reaches a live provider, so the
            # declaration is not optional: a run that did not name a live
            # provider and an admitted budget never starts.
            if not getattr(args, "live_provider", False):
                raise HarnessError(
                    "the autonomy command always reaches a live provider; pass --live-provider "
                    "together with an admitted --budget policy")
            policy = _budget_policy(getattr(args, "budget", None))
            suite = autonomy_module.load_autonomy_suite(
                args.case_manifest.parent if args.case_manifest else None)
            lane = args.lane_root or supervisor_lane_root("autonomy")
            case_ids = list(args.case) if args.case else None
            selected_case_ids = case_ids or [
                case.case_id for case in suite.cases if case.support == "supported"
            ]
            h007_selected = autonomy_run_module.H007_CASE_ID in selected_case_ids
            campaign_ledger_path = None
            campaign_ledger = None
            campaign_preflight = None
            campaign_preview = None
            campaign_evidence_path = None
            if h007_selected:
                if selected_case_ids != [autonomy_run_module.H007_CASE_ID]:
                    raise HarnessError(
                        "campaign-accounted H007 runs must select only the frozen H007 case")
                if not args.campaign_ledger or not args.campaign_preflight \
                        or not args.campaign_evidence:
                    raise HarnessError(
                        "H007 requires --campaign-ledger, --campaign-preflight, and "
                        "--campaign-evidence before provider admission")
                campaign_ledger_path = args.campaign_ledger.expanduser().resolve(strict=True)
                preflight_path = args.campaign_preflight.expanduser().resolve(strict=True)
                campaign_evidence_path = args.campaign_evidence.expanduser().resolve()
                if args.output is None:
                    raise HarnessError(
                        "H007 campaign runs require --output for the private full receipt")
                if args.output.expanduser().resolve().exists():
                    raise HarnessError("H007 private receipt output already exists")
                if not args.output.expanduser().resolve().parent.is_dir():
                    raise HarnessError("H007 private receipt directory does not exist")
                if campaign_evidence_path.exists():
                    raise HarnessError("campaign evidence output already exists")
                if not campaign_evidence_path.parent.is_dir():
                    raise HarnessError("campaign evidence output directory does not exist")
                output_path = args.output.expanduser().resolve()
                if campaign_evidence_path in {
                        campaign_ledger_path, preflight_path, output_path}:
                    raise HarnessError("H007 evidence, preflight, ledger, and receipt paths must differ")
                try:
                    campaign_ledger = json.loads(
                        campaign_ledger_path.read_text(encoding="utf-8"))
                    campaign_preflight = json.loads(
                        preflight_path.read_text(encoding="utf-8"))
                except (OSError, json.JSONDecodeError) as error:
                    raise HarnessError("campaign ledger or preflight is unreadable") from error
                if not isinstance(campaign_ledger, dict) \
                        or not isinstance(campaign_preflight, dict):
                    raise HarnessError("campaign ledger and preflight must be JSON objects")
                if campaign_preflight.get("start_counted") is not False \
                        or campaign_preflight.get("provider_budget_admission") != "pending":
                    raise HarnessError("campaign preflight is already admitted or consumed")
                binary = _binary(args.binary)
                if policy.max_provider_requests is None \
                        or policy.max_wallclock_seconds is None:
                    raise HarnessError("H007 campaign admission requires request and wall-clock caps")
                if args.timeout > policy.max_wallclock_seconds:
                    raise HarnessError("H007 timeout exceeds the admitted wall-clock cap")
                if args.min_free_disk_bytes != 10 * 1024**3:
                    raise HarnessError("H007 requires the existing 10 GiB runtime disk floor")
                if campaign_preflight.get("preflight_disk_reserve_bytes") != 30 * 1024**3 \
                        or campaign_preflight.get("preflight_disk_reserve_met") is not True:
                    raise HarnessError("H007 requires a passed 30 GiB preflight disk reserve")
                goal_limit = campaign_preflight.get("current_goal_authorized_starts")
                goal_consumed = campaign_preflight.get(
                    "current_goal_starts_consumed_before")
                goal_remaining = campaign_preflight.get(
                    "current_goal_starts_remaining_before")
                if any(not isinstance(value, int) or isinstance(value, bool)
                       for value in (goal_limit, goal_consumed, goal_remaining)) \
                        or goal_limit <= 0 or goal_consumed < 0 \
                        or goal_remaining < 1 or goal_consumed + goal_remaining != goal_limit:
                    raise HarnessError("H007 current task authorization balance is invalid or exhausted")
                disk_probe = (lane.expanduser().resolve().parent
                              if args.lane_root else Path(tempfile.gettempdir()))
                if shutil.disk_usage(disk_probe).free < 30 * 1024**3:
                    raise HarnessError("H007 current free disk is below the 30 GiB preflight reserve")
                campaign_preview = campaign_authorization.preflight_campaign_run_start(
                    campaign_ledger,
                    campaign_preflight,
                    expected_model=args.model,
                    expected_route=args.model.split("/", 1)[0],
                    expected_manifest_sha256=suite.suite_sha256,
                    expected_binary_sha256=_sha256(binary),
                    expected_provider_request_limit=policy.max_provider_requests,
                    expected_wallclock_limit_seconds=policy.max_wallclock_seconds,
                )
            elif any((args.campaign_ledger, args.campaign_preflight, args.campaign_evidence)):
                raise HarnessError("campaign accounting flags are only valid for the H007 case")
            runner_exception_class = None
            exception_provider_requests = None
            exception_h007_run = None
            try:
                receipt = autonomy_run_module.run_suite(
                    _binary(args.binary), suite, args.model, budget_policy=policy,
                    lane_root=lane, profile=args.profile, timeout=args.timeout,
                    case_ids=case_ids,
                    min_free_disk_bytes=args.min_free_disk_bytes)
            except Exception as error:
                if not h007_selected or campaign_preflight is None \
                        or campaign_ledger_path is None or campaign_evidence_path is None:
                    raise
                runner_exception_class = _safe_runner_failure_class(error)
                admissions_path = lane / "case00" / "artifacts" \
                    / "provider-request-admissions.jsonl"
                try:
                    admissions_path.stat()
                except FileNotFoundError:
                    exception_provider_requests = None
                except OSError:
                    exception_provider_requests = None
                else:
                    exception_provider_requests = (
                        autonomy_run_module._provider_request_admissions(
                            admissions_path, require_receipt_jsonl=True))

                if exception_provider_requests is None:
                    latest_ledger = json.loads(
                        campaign_ledger_path.read_text(encoding="utf-8"))
                    campaign_authorization.record_unresolved_provider_admission(
                        latest_ledger, campaign_preflight)
                    latest_ledger["last_reconciled_at_utc"] = datetime.now(
                        timezone.utc).isoformat(timespec="seconds")
                    _write_json_atomic(campaign_ledger_path, latest_ledger)
                    exception_status = "provider_admission_unresolved"
                    count_source = "provider_boundary_safe_aggregate_unavailable"
                elif exception_provider_requests == 0:
                    exception_status = "preflight_passed_without_provider_admission"
                    count_source = "provider_boundary_safe_aggregate"
                else:
                    exception_status = "completed_unqualified"
                    count_source = "provider_boundary_safe_aggregate"
                    exception_h007_run = {
                        "case_id": autonomy_run_module.H007_CASE_ID,
                        "provider_request_count": exception_provider_requests,
                        "solved": False,
                        "runner_exit_code": 1,
                        "runner_failure_class": runner_exception_class,
                        "runner_failure_sites": _safe_runner_failure_sites(error),
                        "runner_failure_context": _safe_runner_failure_context(error),
                        "safe_completion_projection_available": False,
                        "runner_failure_text_retained": False,
                    }
                    receipt = None

                if exception_h007_run is None:
                    evidence = {
                        "schema": "s019_campaign_run_diagnostic_v1",
                        "attempt": campaign_preflight["attempt"],
                        "start_number": campaign_preflight["start_number"],
                        "authorization_grant_id": campaign_preflight[
                            "authorization_grant_id"],
                        "model": campaign_preflight["model"],
                        "route": campaign_preflight["route"],
                        "manifest_sha256": campaign_preflight["manifest_sha256"],
                        "binary_sha256": campaign_preflight["binary_sha256"],
                        "status": exception_status,
                        "provider_requests_observed": exception_provider_requests,
                        "provider_request_count_source": count_source,
                        "runner_failure_class": runner_exception_class,
                        "runner_failure_text_retained": False,
                        "safe_completion_projection_available": False,
                        "raw_prompt_transcript_tool_arguments_tool_outputs_and_verifier_output_inspected": False,
                        "credential_value_retained": False,
                    }
                    if exception_provider_requests == 0:
                        evidence["campaign_ledger_unchanged"] = True
                    campaign_evidence_path.write_text(
                        json.dumps(evidence, indent=2, sort_keys=True) + "\n",
                        encoding="utf-8")
                    summary = {
                        "ok": False,
                        "attempt": campaign_preflight["attempt"],
                        "campaign_status": exception_status,
                        "runner_failure_class": runner_exception_class,
                        "safe_evidence": str(campaign_evidence_path),
                    }
                    if exception_provider_requests == 0:
                        summary["provider_requests_observed"] = 0
                    print(json.dumps(summary, sort_keys=True))
                    return 2
            campaign_result = None
            if h007_selected and campaign_ledger_path is not None \
                    and campaign_preflight is not None \
                    and campaign_evidence_path is not None:
                h007_run = exception_h007_run or next((
                    run for run in receipt.get("runs", [])
                    if run.get("case_id") == autonomy_run_module.H007_CASE_ID), {})
                provider_requests = h007_run.get("provider_request_count")
                if not isinstance(provider_requests, int) or isinstance(provider_requests, bool):
                    provider_requests = receipt.get("budget", {}).get("provider_requests")
                if not isinstance(provider_requests, int) or isinstance(provider_requests, bool):
                    raise HarnessError("H007 provider request count is unavailable for reconciliation")
                safe_fields = campaign_authorization.safe_campaign_run_fields(
                    h007_run,
                    canonical_identity=campaign_preflight,
                    case_receipt=h007_run,
                )
                campaign_result = None
                if provider_requests > 0:
                    counted_run = dict(safe_fields)
                    # The validated launch identity is authoritative. Per-case
                    # manifest fields describe fixture metadata and must not
                    # overwrite the suite digest that was admitted preflight.
                    counted_run.update(campaign_preflight)
                    counted_run["provider_requests_observed"] = provider_requests
                    counted_run["preflight_evidence_path"] = str(
                        args.campaign_preflight.expanduser().resolve())
                    counted_run["authorization_preflight_evidence_path"] = str(
                        args.campaign_preflight.expanduser().resolve())
                    status = "qualified" if h007_run.get("solved") is True \
                        else "completed_unqualified"
                    evidence = {
                        "schema": "s019_campaign_run_diagnostic_v1",
                        "attempt": campaign_preflight["attempt"],
                        "start_number": campaign_preflight["start_number"],
                        "authorization_grant_id": campaign_preflight[
                            "authorization_grant_id"],
                        "model": campaign_preflight["model"],
                        "route": campaign_preflight["route"],
                        "manifest_sha256": campaign_preflight["manifest_sha256"],
                        "binary_sha256": campaign_preflight["binary_sha256"],
                        "status": status,
                        "provider_requests_observed": provider_requests,
                        "provider_request_count_source": (
                            "provider_boundary_safe_aggregate"
                            if exception_h007_run is not None else "runner_receipt"),
                        "runner_failure_class": runner_exception_class,
                        "runner_failure_text_retained": False,
                        "safe_completion_projection_available": exception_h007_run is None,
                        "current_goal_authorized_starts": goal_limit,
                        "current_goal_starts_consumed_before": goal_consumed,
                        "current_goal_starts_consumed_after": goal_consumed + 1,
                        "current_goal_starts_remaining_after": goal_remaining - 1,
                        "raw_prompt_transcript_tool_arguments_tool_outputs_and_verifier_output_inspected": False,
                        "credential_value_retained": False,
                        "external_billed_usd": None,
                        "billed_usd_treatment": "unknown if unreported",
                        "preflight_evidence_path": str(
                            args.campaign_preflight.expanduser().resolve()),
                        "campaign_preview": campaign_preview,
                        "safe_run_fields": safe_fields,
                    }
                    evidence_text = json.dumps(evidence, indent=2, sort_keys=True) + "\n"
                    campaign_evidence_path.write_text(evidence_text, encoding="utf-8")
                    counted_run["safe_evidence_path"] = str(campaign_evidence_path)
                    counted_run["safe_evidence_sha256"] = hashlib.sha256(
                        evidence_text.encode("utf-8")).hexdigest()
                    latest_ledger = json.loads(
                        campaign_ledger_path.read_text(encoding="utf-8"))
                    campaign_result = campaign_authorization.reconcile_campaign_run_start(
                        latest_ledger, counted_run,
                        provider_requests=provider_requests, status=status)
                    latest_ledger["last_reconciled_at_utc"] = datetime.now(
                        timezone.utc).isoformat(timespec="seconds")
                    _write_json_atomic(campaign_ledger_path, latest_ledger)
                else:
                    evidence = {
                        "schema": "s019_campaign_run_diagnostic_v1",
                        "attempt": campaign_preflight.get("attempt"),
                        "status": "preflight_passed_without_provider_admission",
                        "provider_requests_observed": 0,
                        "current_goal_authorized_starts": goal_limit,
                        "current_goal_starts_consumed_before": goal_consumed,
                        "current_goal_starts_consumed_after": goal_consumed,
                        "current_goal_starts_remaining_after": goal_remaining,
                        "raw_prompt_transcript_tool_arguments_tool_outputs_and_verifier_output_inspected": False,
                        "credential_value_retained": False,
                        "campaign_ledger_unchanged": True,
                        "preflight_evidence_path": str(
                            args.campaign_preflight.expanduser().resolve()),
                    }
                    campaign_evidence_path.write_text(
                        json.dumps(evidence, indent=2, sort_keys=True) + "\n",
                        encoding="utf-8")
            if runner_exception_class is not None:
                print(json.dumps({
                    "ok": False,
                    "attempt": campaign_preflight["attempt"],
                    "campaign_status": "completed_unqualified",
                    "provider_requests_observed": exception_provider_requests,
                    "campaign_reconciliation": campaign_result,
                    "runner_failure_class": runner_exception_class,
                    "safe_evidence": str(campaign_evidence_path),
                }, sort_keys=True))
                return 2
            rendered = json.dumps(receipt, indent=2, sort_keys=True)
            if args.output is not None:
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(rendered, encoding="utf-8")
                summary = {"ok": receipt["solved_cases"] == len(receipt["runs"]),
                           "output": str(args.output),
                           "solved_cases": receipt["solved_cases"],
                           "case_count": len(receipt["runs"]),
                           "model": receipt["model"]}
                if campaign_result is not None:
                    summary["campaign_reconciliation"] = campaign_result
                    summary["campaign_evidence"] = str(campaign_evidence_path)
                print(json.dumps(summary, sort_keys=True))
            else:
                print(rendered)
            return 0 if receipt["solved_cases"] == len(receipt["runs"]) else 2
        if args.command == "autonomy-compare":
            if not getattr(args, "live_provider", False):
                raise HarnessError(
                    "the autonomy-compare command always reaches a live provider; pass "
                    "--live-provider together with an admitted --budget policy")
            policy = _budget_policy(getattr(args, "budget", None))
            suite = autonomy_module.load_autonomy_suite(args.manifest)
            case_ids = list(args.case) if args.case else None
            lane = args.lane_root or supervisor_lane_root("ab")
            if args.resume_from is None:
                payload = autonomy_run_module.run_paired_comparison(
                    _binary(args.baseline_binary), _binary(args.candidate_binary),
                    suite, args.model, budget_policy=policy, lane_root=lane,
                    repetitions=args.repetitions, seed=args.seed,
                    profile=args.profile, timeout=args.timeout, case_ids=case_ids)
            else:
                payload = autonomy_run_module.resume_paired_comparison(
                    args.resume_from, _binary(args.baseline_binary),
                    _binary(args.candidate_binary), suite, args.model,
                    budget_policy=policy, lane_root=lane,
                    repetitions=args.repetitions, seed=args.seed,
                    profile=args.profile, timeout=args.timeout, case_ids=case_ids,
                    prior_provider_requests=args.prior_provider_requests,
                    prior_allowance_usd=args.prior_allowance_usd,
                    prior_elapsed_seconds=args.prior_elapsed_seconds)
            rendered = json.dumps(payload, indent=2, sort_keys=True)
            if args.output is not None:
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(rendered, encoding="utf-8")
                print(json.dumps({"ok": True, "output": str(args.output),
                                  "decision": payload["comparison"]["outcome"]["decision"],
                                  "objective": payload["comparison"]["outcome"]["objective"]},
                                 sort_keys=True))
            else:
                print(rendered)
            return 0
        if args.command == "autonomy-rescore":
            comparison = autonomy_run_module.rescore_recorded_runs(
                _recorded_runs(args.baseline_runs), _recorded_runs(args.candidate_runs))
            rendered = json.dumps(comparison, indent=2, sort_keys=True)
            if args.output is not None:
                args.output.parent.mkdir(parents=True, exist_ok=True)
                args.output.write_text(rendered, encoding="utf-8")
                print(json.dumps({"ok": True, "output": str(args.output),
                                  "decision": comparison["outcome"]["decision"],
                                  "objective": comparison["outcome"]["objective"]},
                                 sort_keys=True))
            else:
                print(rendered)
            return 0
        if args.command == "optimize":
            result = improve.run_optimizer(
                args.repository, args.suite, args.ledger,
                baseline_candidate=args.baseline, candidate_root=args.candidate_root,
                target_root=args.target_root, checkpoint_path=args.checkpoint,
                allowed_prefixes=tuple(args.allow_prefix), prompt=args.prompt,
                max_iterations=args.max_iterations,
                max_candidate_retries=args.max_candidate_retries,
                max_wallclock=args.max_wallclock, timeout=args.timeout,
                resume=args.resume, model=args.model,
                budget_policy=_budget_policy(getattr(args, "budget", None)))
            print(json.dumps(result, sort_keys=True))
            return 0 if result.get("status") == "ACCEPTED" else 2
        if args.command == "qualify":
            if not args.allow_prefix or args.timeout <= 0 or args.max_wallclock <= 0 or args.max_candidate_retries < 0:
                raise HarnessError("qualification requires an allowlist and positive time budgets")
            if args.max_candidate_retries and args.proposer != "opencode":
                raise HarnessError("compile-correction retries require --proposer opencode")
            suite = args.suite.expanduser().resolve(strict=True)
            baseline_rows = [row for row in ledger.load_runs(args.ledger.expanduser().resolve(strict=True))
                             if row["candidate"] == args.baseline]
            if not baseline_rows or not baseline_rows[0].get("subject", {}).get("revision"):
                raise HarnessError("qualification baseline lacks a source revision receipt")
            suite_digest = __import__("hashlib").sha256(suite.read_bytes()).hexdigest()
            if args.resume:
                checkpoint = improve.Checkpoint.resume(args.checkpoint, baseline_rows[0]["subject"]["revision"], suite_digest)
            else:
                checkpoint = improve.Checkpoint(args.checkpoint, baseline_rows[0]["subject"]["revision"], suite_digest)
                checkpoint.transition("DIAGNOSED", {"baseline": args.baseline, "candidate": args.candidate,
                                                      "suite_sha256": suite_digest})
                checkpoint.transition("PROPOSING", {"proposer": args.proposer})
            try:
                worktree = args.worktree.expanduser().resolve(strict=True)
                if args.resume:
                    if checkpoint.state not in {"PATCHED", "BUILDING", "QUALIFYING", "EVALUATING", "COMPARING"}:
                        raise HarnessError("checkpoint has no safely resumable candidate patch")
                elif args.proposer == "opencode":
                    if not args.prompt or len(args.prompt.encode()) > 8192:
                        raise HarnessError("OpenCode qualification requires a non-empty prompt of at most 8 KiB")
                    proposal = improve.opencode_propose(worktree, args.prompt, tuple(args.allow_prefix),
                                                       args.timeout, model=args.model, spend_guard=spend_guard)
                    paths = proposal["changed_paths"]
                    patch_digest = proposal["patch_sha256"]
                else:
                    paths = improve.changed_paths(worktree)
                    patch_digest = improve.candidate_patch_sha256(worktree, paths)
                if not args.resume:
                    checkpoint.transition("PATCHED", {"changed_paths": paths, "patch_sha256": patch_digest,
                                                       "proposer_receipt": proposal if args.proposer == "opencode" else "manual"})
                result = improve.qualify_candidate(
                    worktree, suite, args.ledger, baseline_candidate=args.baseline,
                    candidate=args.candidate, target_dir=args.target_dir,
                    allowed_prefixes=tuple(args.allow_prefix), timeout=args.timeout,
                    max_wallclock=args.max_wallclock, checkpoint=checkpoint, resume=args.resume,
                    proposer=args.proposer, correction_prompt=args.prompt or "",
                    max_candidate_retries=args.max_candidate_retries, model=args.model,
                    budget_policy=_budget_policy(getattr(args, "budget", None)))
            except (ValueError, RuntimeError, TimeoutError, OSError) as error:
                if checkpoint.state not in improve.TERMINAL and "REJECTED" in improve.ALLOWED[checkpoint.state]:
                    checkpoint.transition("REJECTED", {"failure_class": type(error).__name__})
                raise HarnessError(str(error)) from error
            result["checkpoint"] = str(args.checkpoint)
            print(json.dumps(result, sort_keys=True))
            return 0 if result.get("status") == "ACCEPTED" else 2
        if args.command == "candidate-worktree":
            result = improve.create_candidate_worktree(args.repository, args.branch,
                                                        args.destination, args.base_revision)
            print(json.dumps(result, sort_keys=True))
            return 0
        binary = _binary(args.binary)
        if args.command == "smoke":
            if args.subjects < 2:
                raise HarnessError("smoke requires at least two subjects")
            result = run_smoke(binary, args.subjects, args.timeout, args.output_dir, args.unattended_profile)
        elif args.command == "evaluate":
            if args.suite:
                cases = [json.loads(line) for line in args.suite.read_text(encoding="utf-8").splitlines() if line.strip()]
                if not cases or len(cases) > 100 or any(not isinstance(case, dict) or case.get("schema_version") != 1 for case in cases):
                    raise HarnessError("suite must contain 1-100 schema_version=1 JSONL cases")
                if len({case.get("task_id") for case in cases}) != len(cases):
                    raise HarnessError("suite task_id values must be unique")
                if args.max_wallclock <= 0 or args.timeout <= 0:
                    raise HarnessError("evaluation time budgets must be positive")
                suite_sha256 = __import__("hashlib").sha256(args.suite.read_bytes()).hexdigest()
                expanded_files_by_task = {}
                for case in cases:
                    if not isinstance(case.get("task_id"), str) or not case["task_id"] or not isinstance(case.get("group_id", args.group_id), str):
                        raise HarnessError("suite cases require non-empty task_id and string group_id")
                    if case.get("profile", args.profile) not in {"workspace-write", "full-host"} or not isinstance(case.get("deny_bash", args.deny_bash), bool):
                        raise HarnessError("suite case profile or deny_bash has an unsupported shape")
                    if not isinstance(case.get("content", "harness-lab-tool-ok"), str) or len(case.get("content", "harness-lab-tool-ok").encode()) > 4096:
                        raise HarnessError("suite case content must be a bounded string")
                    if case.get("context_text") is not None and (not isinstance(case["context_text"], str)
                                                                  or not case["context_text"]
                                                                  or len(case["context_text"].encode()) > 65536):
                        raise HarnessError("suite context_text must be a bounded non-empty string")
                    sequence = case.get("tool_sequence")
                    if sequence is not None and (not isinstance(sequence, list) or not 1 <= len(sequence) <= 8 or any(
                            not isinstance(item, dict) or not isinstance(item.get("name"), str)
                            or not isinstance(item.get("arguments"), dict) for item in sequence)):
                        raise HarnessError("suite tool_sequence must contain 1-8 named tool calls with object arguments")
                    initial_files = case.get("initial_files", {})
                    if not isinstance(initial_files, dict) or any(not isinstance(path, str) for path in initial_files):
                        raise HarnessError("suite initial_files must map relative paths to text fixtures")
                    expanded_initial_files = {}
                    for path, value in initial_files.items():
                        if isinstance(value, str) and len(value.encode()) <= 65536:
                            expanded_initial_files[path] = value
                        elif isinstance(value, dict) and set(value) == {"repeat", "count", "suffix"}:
                            repeat_text, count, suffix = value["repeat"], value["count"], value["suffix"]
                            if (not isinstance(repeat_text, str) or not isinstance(suffix, str)
                                    or not isinstance(count, int) or isinstance(count, bool) or not 1 <= count <= 10000
                                    or (len(repeat_text.encode()) * count + len(suffix.encode())) > 65536):
                                raise HarnessError("suite repeated initial file is outside its bounded shape")
                            expanded_initial_files[path] = repeat_text * count + suffix
                        else:
                            raise HarnessError("suite initial_files must map paths to bounded text or repeat descriptors")
                    expanded_files_by_task[case["task_id"]] = expanded_initial_files
                    if not isinstance(case.get("expected_file", "tool-receipt.txt"), str):
                        raise HarnessError("suite expected_file must be a relative path")
                    if case.get("transport", "acp") not in {"acp", "exec"}:
                        raise HarnessError("suite case transport must be acp or exec")
                    if not isinstance(case.get("expected_exists", not case.get("deny_bash", args.deny_bash)), bool):
                        raise HarnessError("suite expected_exists must be boolean")
                    if not isinstance(case.get("cancel", False), bool):
                        raise HarnessError("suite cancel must be boolean")
                    if case.get("expected_terminal", "passed") not in {"passed", "assertion_failed", "cancelled", "timeout", "execution_failed"}:
                        raise HarnessError("suite expected_terminal is unsupported")
                    if case.get("cancel", False) != (case.get("expected_terminal") == "cancelled"):
                        raise HarnessError("cancel cases must expect the cancelled terminal")
                    if not isinstance(case.get("timeout_task", False), bool) or case.get("timeout_task", False) != (case.get("expected_terminal") == "timeout"):
                        raise HarnessError("timeout cases must declare timeout_task and expect timeout")
                    case_timeout = case.get("timeout_seconds", args.timeout)
                    if not isinstance(case_timeout, (int, float)) or isinstance(case_timeout, bool) or case_timeout <= 0 or case_timeout > args.timeout:
                        raise HarnessError("suite timeout_seconds must be positive and no greater than --timeout")
                    expected_failures = case.get("expected_tool_failures", 1 if case.get("deny_bash", args.deny_bash) else 0)
                    call_count = len(sequence) if sequence is not None else 1
                    if not isinstance(expected_failures, int) or isinstance(expected_failures, bool) or not 0 <= expected_failures <= call_count:
                        raise HarnessError("suite expected_tool_failures must be within the tool call count")
                    repeats = case.get("repeats", 1)
                    if not isinstance(repeats, int) or isinstance(repeats, bool) or not 1 <= repeats <= 10:
                        raise HarnessError("suite case repeats must be between 1 and 10")
                total_trials = sum(case.get("repeats", 1) for case in cases)
                if not 1 <= args.max_trials <= 100 or total_trials > args.max_trials:
                    raise HarnessError("suite trial count exceeds --max-trials")
                result = {"ok": True, "suite": str(args.suite), "trials": []}
                started = time.monotonic()
                exhausted = False
                existing = {}
                # The measurement-failure re-run bound.
                #
                # A measurement failure carries no information about the
                # candidate, so the pair is re-run. That is correct, and it is
                # also a way to spend the admitted budget without the operator
                # seeing it, so the number of re-runs is capped per pair,
                # across every resume. The count comes from the ledger's own
                # rows — the recorded evidence — and not from a value the
                # caller asserts. The cap is also enforced against the
                # provider-request budget: every attempt is admitted through
                # the spend guard, which refuses before the ceiling is
                # crossed, so a re-run can never spend past it.
                #
                # A pair that exhausts the cap is recorded as **unmeasured and
                # unresolved**: never as a pass, never as a zero, and never as
                # a silently dropped trial.
                try:
                    ledger_root = args.ledger.expanduser().resolve(strict=True)
                    measurement_failures = ledger.measurement_failures_by_pair(
                        ledger_root, args.candidate)
                    prior_attempts = ledger.attempts_by_pair(ledger_root, args.candidate)
                except (OSError, ValueError):
                    measurement_failures = {}
                    prior_attempts = {}
                if args.resume_candidate:
                    existing = ledger.validate_candidate_resume_rows(
                        args.ledger.expanduser().resolve(strict=True), args.candidate,
                        cases, suite_sha256, args.group_id)
                    # The wallclock budget is **cumulative**: a resumed
                    # evaluation continues with the budget that was really
                    # left, not with a fresh full-length one. The consumed
                    # figure is derived from the ledger's own trial rows —
                    # the recorded evidence of the trials that already ran —
                    # and never from a value the caller asserts. A trial whose
                    # duration was not measured contributes nothing: an
                    # unmeasured duration is unknown, not zero.
                    resumed = ledger.resumed_candidate_elapsed_seconds(
                        args.ledger.expanduser().resolve(strict=True), args.candidate)
                    started = time.monotonic() - resumed
                    result["restored_elapsed_seconds"] = round(resumed, 6)
                    for case in cases:
                        for repeat in range(case.get("repeats", 1)):
                            row = existing.get((case["task_id"], repeat))
                            if row is None:
                                continue
                            expected_terminal = case.get("expected_terminal", "passed")
                            matched = row["terminal"] == expected_terminal
                            pair = (case["task_id"], repeat)
                            result["trials"].append({"task_id": case["task_id"], "repeat": repeat,
                                                     "ledger_manifest": row,
                                                     "expected_terminal_matched": matched,
                                                     "measured_terminal": row["terminal"],
                                                     "attempts": prior_attempts.get(pair, 0),
                                                     "measurement_failures":
                                                         measurement_failures.get(pair, 0),
                                                     "resumed": True})
                            if not matched or row["terminal"] != "passed":
                                result["ok"] = False
                for case in cases:
                    case_sha256 = ledger.canonical_digest(case)
                    for repeat in range(case.get("repeats", 1)):
                        if (case["task_id"], repeat) in existing:
                            continue
                        pair = (case["task_id"], repeat)
                        failures = measurement_failures.get(pair, 0)
                        if failures >= args.max_measurement_retries:
                            result.setdefault("unresolved", []).append({
                                "task_id": case["task_id"], "repeat": repeat,
                                "measurement_failures": failures,
                                "attempts": prior_attempts.get(pair, 0),
                                "reason": "the measurement retry cap is exhausted; the "
                                          "pair is unmeasured and unresolved"})
                            result["ok"] = False
                            continue
                        remaining = args.max_wallclock - (time.monotonic() - started)
                        if remaining <= 0:
                            result["unattempted_task_ids"] = sorted({item["task_id"] for item in cases
                                                                       if item["task_id"] not in
                                                                       {trial.get("task_id") for trial in result["trials"]}})
                            result["budget_exhausted"] = "max_wallclock"
                            result["ok"] = False
                            exhausted = True
                            break
                        if spend_guard is not None:
                            # The provider-request cap is enforced BEFORE the
                            # trial starts, so a run never crosses the ceiling
                            # and stops afterwards.
                            try:
                                spend_guard.admit()
                            except budget.BudgetExhausted as error:
                                result["unattempted_task_ids"] = sorted({item["task_id"] for item in cases
                                                                           if item["task_id"] not in
                                                                           {trial.get("task_id") for trial in result["trials"]}})
                                result["budget_exhausted"] = "max_provider_requests"
                                result["budget_error"] = str(error)
                                result["budget"] = spend_guard.as_dict()
                                result["ok"] = False
                                exhausted = True
                                break
                        try:
                            if case.get("transport", "acp") == "exec":
                                trial = run_exec_trial(binary, case.get("profile", args.profile),
                                                      min(args.timeout, remaining, case.get("timeout_seconds", args.timeout)),
                                                      ledger_root=args.ledger, candidate=args.candidate,
                                                      task_id=case["task_id"], group_id=case.get("group_id", args.group_id),
                                                      repeat=repeat, suite_sha256=suite_sha256,
                                                      case_sha256=case_sha256,
                                                      content=case.get("content", "harness-lab-tool-ok"),
                                                      expected_text=case.get("expected_text", "harness-lab-tool-ok"),
                                                      expected_file=case.get("expected_file", "tool-receipt.txt"),
                                                      expected_exists=case.get("expected_exists"),
                                                      expected_terminal=case.get("expected_terminal", "passed"),
                                                      expected_tool_failures=case.get("expected_tool_failures", 0),
                                                      tool_sequence=case.get("tool_sequence"),
                                                      initial_files=expanded_files_by_task[case["task_id"]])
                            else:
                                trial = run_tool_trial(binary, case.get("profile", args.profile), min(args.timeout, remaining, case.get("timeout_seconds", args.timeout)),
                                                       bool(case.get("deny_bash", args.deny_bash)), args.ledger,
                                                       args.candidate, case["task_id"], case.get("group_id", args.group_id),
                                                       repeat, suite_sha256, case_sha256,
                                                       case.get("content", "harness-lab-tool-ok"),
                                                       case.get("expected_text", "harness-lab-tool-ok"),
                                                       case.get("tool_sequence"), expanded_files_by_task[case["task_id"]],
                                                       case.get("expected_file", "tool-receipt.txt"),
                                                       case.get("expected_exists"), case.get("cancel", False),
                                                       case.get("expected_terminal", "passed"), case.get("timeout_task", False),
                                                       case.get("context_text"),
                                                       case.get("expected_tool_failures", 1 if case.get("deny_bash", args.deny_bash) else 0),
                                                       agent_steps=case.get("agent_steps"))
                        except HarnessError as error:
                            trial = {"ok": False, "task_id": case["task_id"], "repeat": repeat,
                                     "failure_type": type(error).__name__}
                        trial["attempts"] = prior_attempts.get(pair, 0) + 1
                        trial["measurement_failures_before"] = failures
                        trial["measured_terminal"] = trial.get("terminal")
                        result["trials"].append(trial)
                        if spend_guard is not None:
                            usage = trial.get("codegg_usage") or {}
                            spend_guard.observe(
                                provider_requests=int(trial.get("provider_calls") or 0),
                                input_tokens=int(usage.get("input_tokens") or 0),
                                output_tokens=int(usage.get("output_tokens") or 0))
                            result["budget"] = spend_guard.as_dict()
                        terminal = trial.get("ledger_manifest", {}).get("terminal")
                        expected_terminal = case.get("expected_terminal", "passed")
                        trial["expected_terminal_matched"] = terminal == expected_terminal
                        if terminal != expected_terminal or terminal != "passed":
                            result["ok"] = False
                    if exhausted:
                        break
            else:
                result = run_tool_trial(binary, args.profile, args.timeout, args.deny_bash,
                                        args.ledger, args.candidate, args.task_id, args.group_id,
                                        expected_tool_failures=1 if args.deny_bash else 0)
        else:
            result = run_tool_trial(binary, args.profile, args.timeout, args.deny_bash,
                                    expected_tool_failures=1 if args.deny_bash else 0)
        print(json.dumps(result, sort_keys=True))
        return 0 if result.get("ok", True) else 2
    except (HarnessError, ValueError, RuntimeError, TimeoutError, OSError) as error:
        failure = {"ok": False, "error": str(error)}
        request_admission = getattr(error, "request_admission", None)
        if isinstance(request_admission, dict):
            failure["request_admission"] = request_admission
        print(json.dumps(failure, sort_keys=True), file=sys.stderr)
        return 2


def _binary(value: Path | None) -> Path:
    if value is None:
        raise HarnessError("pass --binary or set CODEGG_HARNESS_BINARY to a built CodeGG executable")
    binary = value.expanduser().resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise HarnessError(f"candidate binary is not executable: {binary}")
    return binary


def _write_json_atomic(path: Path, payload: dict) -> None:
    """Replace one JSON ledger atomically without exposing partial writes."""
    path = path.expanduser().resolve(strict=True)
    temporary_path = None
    try:
        with tempfile.NamedTemporaryFile(
                mode="w", encoding="utf-8", dir=path.parent,
                prefix=path.name + ".", suffix=".tmp", delete=False) as stream:
            temporary_path = Path(stream.name)
            stream.write(json.dumps(payload, indent=2, sort_keys=True) + "\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary_path, path)
        directory_fd = os.open(path.parent, os.O_RDONLY)
        try:
            os.fsync(directory_fd)
        finally:
            os.close(directory_fd)
    finally:
        if temporary_path is not None and temporary_path.exists():
            temporary_path.unlink()


def _recorded_runs(path: Path) -> list[dict]:
    """Return the recorded run list from a comparison JSON or a suite JSON.

    A recorded side is evidence, and it is read back rather than re-derived:
    the re-score decides from the trials that were actually observed.
    """
    payload = json.loads(path.expanduser().resolve(strict=True).read_text(encoding="utf-8"))
    if isinstance(payload, list):
        return payload
    if "runs" in payload:
        return list(payload["runs"])
    for key in ("baseline", "candidate"):
        side = payload.get(key)
        if isinstance(side, dict) and "runs" in side:
            return list(side["runs"])
    raise HarnessError(f"{path} does not carry a recorded run list")


def _budget_policy(path: Path | None) -> budget.BudgetPolicy:
    """Load and strictly validate a budget policy document."""
    if path is None:
        raise HarnessError(
            "a live trial requires --budget pointing at a budget policy document "
            "with at least one enforceable hard cap")
    try:
        raw = json.loads(path.expanduser().read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise HarnessError(f"budget policy is unreadable: {error}") from error
    if not isinstance(raw, dict):
        raise HarnessError("budget policy must be a JSON object")
    try:
        return budget.budget_policy_from_mapping(raw)
    except ValueError as error:
        raise HarnessError(f"budget policy is invalid: {error}") from error


def _budget_admission(path: Path | None) -> budget.BudgetAdmission:
    return budget.admit_budget(_budget_policy(path))


def _require_budget_admission(args: argparse.Namespace) -> Optional[budget.BudgetPolicy]:
    """Fail closed before a live trial starts.

    Runs before any provider request, daemon spawn, or subprocess launch, so a
    trial that cannot prove an enforceable cap never reaches the provider.
    Returns the admitted policy so the caller can enforce it during the run.
    """
    if not getattr(args, "live_provider", False):
        return None
    admission = _budget_admission(getattr(args, "budget", None))
    if admission.status != budget.STATUS_ADMITTED:
        raise HarnessError(
            "budget admission refused before the trial started: "
            + json.dumps(admission.as_dict(), sort_keys=True))
    return _budget_policy(getattr(args, "budget", None))


def _sha256(path: Path) -> str:
    import hashlib

    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


if __name__ == "__main__":
    raise SystemExit(main())
