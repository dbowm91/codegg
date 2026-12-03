#!/usr/bin/env python3
"""Guard that OpenSSH accept-new is reachable only from confirmed trust."""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Match only the SSH option or typed SSH policy reference. Generic prose such as
# "accept new work" is not a host-key policy and must not enter this guard.
ACCEPT_NEW_OPTION = re.compile(r"StrictHostKeyChecking\s*=\s*accept-new", re.IGNORECASE)
ACCEPT_NEW_POLICY = re.compile(r"\bHostKeyPolicy\s*::\s*AcceptNew\b")
PERMISSIVE_NO = re.compile(r"StrictHostKeyChecking\s*=\s*no", re.IGNORECASE)
LAUNCHER = "src/remote/launcher.rs"
TRUST = "src/remote/trust.rs"


TEST_MODULE = re.compile(r"(?m)^[ \t]*#\[cfg\(test\)\][ \t]*\n[ \t]*mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{")


def production_text(text: str) -> str:
    # Preserve production items with individual cfg(test) methods; exclude
    # only the module-level unit-test body at the end of a source file.
    return TEST_MODULE.split(text, maxsplit=1)[0]


def check_sources(sources: dict[str, str]) -> list[str]:
    problems: list[str] = []
    ssh_policy_hits: list[tuple[str, str]] = []
    for path, source in sources.items():
        text = production_text(source)
        for pattern in (ACCEPT_NEW_OPTION, ACCEPT_NEW_POLICY):
            ssh_policy_hits.extend((path, match.group(0)) for match in pattern.finditer(text))
        if PERMISSIVE_NO.search(text):
            problems.append(f"{path} sets StrictHostKeyChecking=no")
    foreign = sorted({path for path, _ in ssh_policy_hits if path != LAUNCHER})
    if foreign:
        problems.append("accept-new SSH policy outside the remote launcher: " + ", ".join(foreign))
    launcher = production_text(sources.get(LAUNCHER, ""))
    trust = production_text(sources.get(TRUST, ""))
    if not launcher:
        problems.append(f"missing trust-policy owner {LAUNCHER}")
    if not re.search(r"enum\s+HostKeyPolicy\s*\{\s*Strict\s*,\s*AcceptNew\s*,?\s*\}", launcher):
        problems.append("the launcher must declare the closed Strict/AcceptNew host-key policy")
    if len(ACCEPT_NEW_OPTION.findall(launcher)) != 1:
        problems.append("the launcher must contain exactly one StrictHostKeyChecking=accept-new option")
    if len(ACCEPT_NEW_POLICY.findall(launcher)) != 2:
        problems.append("AcceptNew must occur only in the trust selection and its strict-policy mapping")
    if not re.search(r"self\.run_ssh\(\s*host,\s*&\[\],\s*HostKeyPolicy::AcceptNew,\s*&\[\"true\"\]\s*\)\s*\.await", launcher):
        problems.append("only the explicit trust operation may select HostKeyPolicy::AcceptNew")
    if 'HostKeyPolicy::AcceptNew => "StrictHostKeyChecking=accept-new"' not in launcher:
        problems.append("AcceptNew must map to the single accept-new SSH option")
    if trust.count("launcher.trust_connection(host).await?") != 1:
        problems.append("the trust verb must be the sole caller of the accept-new launcher operation")
    confirmed = trust.find('if answer.trim() != "yes"')
    trust_call = trust.find("launcher.trust_connection(host).await?")
    if confirmed < 0 or trust_call < 0 or confirmed >= trust_call:
        problems.append("the accept-new call must follow the exact interactive confirmation")
    if "io::stdin().is_terminal()" not in trust or "io::stdout().is_terminal()" not in trust:
        problems.append("the trust verb must refuse without a terminal")
    return problems


def load_sources() -> dict[str, str]:
    sources: dict[str, str] = {}
    for directory in (ROOT / "src", ROOT / "crates"):
        if not directory.exists():
            continue
        for path in directory.rglob("*.rs"):
            try:
                sources[path.relative_to(ROOT).as_posix()] = path.read_text(encoding="utf-8")
            except (OSError, UnicodeError) as error:
                raise SystemExit(f"cannot inspect {path}: {error}")
    return sources


def self_test() -> int:
    valid = {
        LAUNCHER: 'enum HostKeyPolicy { Strict, AcceptNew }\nfn trust_connection() { self.run_ssh(host, &[], HostKeyPolicy::AcceptNew, &["true"]).await }\nfn pins() { HostKeyPolicy::AcceptNew => "StrictHostKeyChecking=accept-new" }',
        TRUST: 'async fn trust_interactively() { if !io::stdin().is_terminal() || !io::stdout().is_terminal() { return; } if answer.trim() != "yes" { return; } launcher.trust_connection(host).await?; }',
        "src/scheduler/eggwork.rs": 'const NOTICE: &str = "accept new work after admission";',
    }
    if check_sources(valid):
        print("self-test failed: valid trust policy or ordinary prose was rejected", file=sys.stderr)
        return 1
    injected = dict(valid)
    injected["src/remote/probe.rs"] = 'fn probe() { let option = "StrictHostKeyChecking=accept-new"; }'
    if not any("outside the remote launcher" in problem for problem in check_sources(injected)):
        print("self-test failed: non-trust SSH accept-new injection was not rejected", file=sys.stderr)
        return 1
    injected_policy = dict(valid)
    injected_policy["src/remote/probe.rs"] = 'fn probe() { let policy = HostKeyPolicy::AcceptNew; }'
    if not any("outside the remote launcher" in problem for problem in check_sources(injected_policy)):
        print("self-test failed: non-trust typed policy injection was not rejected", file=sys.stderr)
        return 1
    reordered = dict(valid)
    reordered[TRUST] = 'async fn trust_interactively() { launcher.trust_connection(host).await?; if answer.trim() != "yes" { return; } }'
    if not any("follow the exact interactive confirmation" in problem for problem in check_sources(reordered)):
        print("self-test failed: pre-confirmation trust injection was not rejected", file=sys.stderr)
        return 1
    print("self-test passed: ordinary prose is ignored; non-trust and pre-confirmation SSH paths are rejected")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    problems = check_sources(load_sources())
    if problems:
        print("remote trust policy violations:", file=sys.stderr)
        for problem in problems:
            print(f"- {problem}", file=sys.stderr)
        return 1
    print("remote trust policy check passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
