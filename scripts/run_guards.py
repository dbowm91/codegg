#!/usr/bin/env python3
"""Run the recorded guard suite by tier.

`scripts/verify.sh` records every guard once, inside `run_guards()`, and
pipes the list here. Each line is `<tier> <command>`:

  plain      Contract guards. Read-only, mutually independent, and safe to
             run concurrently. This is the tier an iteration loop pays for.
  self-test  Guard-of-the-guard evidence: each injects a defect into a
             mirror of the tree and proves the guard rejects it. Serial,
             because the injection is the point.

A trailing `# local-only` marks a guard the hosted workflow does not run.

```
scripts/verify.sh quick                 # plain tier, concurrent
scripts/verify.sh full                  # every tier
scripts/verify.sh guards plain --ci     # the hosted subset, locally
```

Exit status is 0 only when every selected guard passed.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import os
import subprocess
import sys
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

TIERS = ("plain", "self-test")
LOCAL_ONLY = "# local-only"


def _parse(manifest: str) -> list[tuple[str, str, bool]]:
    guards: list[tuple[str, str, bool]] = []
    for number, raw in enumerate(manifest.splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        tier, _, rest = line.partition(" ")
        if tier not in TIERS:
            raise SystemExit(f"guard manifest line {number}: unknown tier {tier!r}")
        local_only = rest.endswith(LOCAL_ONLY)
        command = rest[: -len(LOCAL_ONLY)].rstrip() if local_only else rest
        guards.append((tier, command, local_only))
    return guards


def _label(command: str) -> str:
    """The most specific token that names the guard, for a one-line report."""
    named = [word for word in command.split() if word.startswith("scripts/")]
    return named[-1] if named else command


def _execute(guard: tuple[str, str, bool]) -> tuple[str, int, str, float]:
    _, command, _ = guard
    started = time.monotonic()
    completed = subprocess.run(
        command,
        shell=True,
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        errors="replace",
    )
    return (
        command,
        completed.returncode,
        completed.stdout + completed.stderr,
        time.monotonic() - started,
    )



def _report(command: str, code: int, output: str, seconds: float, verbose: bool) -> bool:
    ok = code == 0
    print(f"  {'ok  ' if ok else 'FAIL'} {seconds:6.2f}s  {_label(command)}", flush=True)
    if verbose or not ok:
        for line in output.splitlines():
            if line.strip():
                print(f"       {line}", flush=True)
    return ok


def _default_jobs() -> int:
    """Concurrent plain guards: bounded by the machine, not a memory budget.

    Guards are short-lived Python scans, so past eight the launch overhead
    dominates and the slowest guard, not the count, is the critical path.
    """
    return min(8, os.cpu_count() or 4)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tier", choices=TIERS + ("all",), default="all")
    parser.add_argument(
        "--jobs",
        type=int,
        default=_default_jobs(),
        help="concurrent plain guards (self-tests always run serially)",
    )
    parser.add_argument("--ci", action="store_true", help="only the hosted subset")
    parser.add_argument("--verbose", action="store_true", help="show passing output")
    parser.add_argument("--list", action="store_true", help="print the selection")
    arguments = parser.parse_args(argv)

    recorded = _parse(sys.stdin.read())
    selected = [
        guard
        for guard in recorded
        if (arguments.tier == "all" or guard[0] == arguments.tier)
        and (not arguments.ci or not guard[2])
    ]
    if arguments.list:
        for tier, command, local_only in selected:
            print(f"{tier}\t{'local' if local_only else 'ci'}\t{command}")
        return 0

    plain = [guard for guard in selected if guard[0] == "plain"]
    self_tests = [guard for guard in selected if guard[0] == "self-test"]
    jobs = max(1, arguments.jobs)
    print(
        f"==> guards: tier={arguments.tier} plain={len(plain)} "
        f"self-test={len(self_tests)} jobs={jobs}",
        flush=True,
    )

    started = time.monotonic()
    failures = 0
    if plain:
        with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
            for command, code, output, seconds in pool.map(_execute, plain):
                if not _report(command, code, output, seconds, arguments.verbose):
                    failures += 1
    for guard in self_tests:
        command, code, output, seconds = _execute(guard)
        if not _report(command, code, output, seconds, arguments.verbose):
            failures += 1

    elapsed = time.monotonic() - started
    print(
        f"==> guards: {len(selected) - failures} passed, {failures} failed "
        f"in {elapsed:.1f}s",
        flush=True,
    )
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
