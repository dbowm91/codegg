#!/usr/bin/env python3
"""Static guard: M007 policy user-surface ownership.

M007 exposes approval/sandbox selection without moving security truth
into frontends. This guard pins three boundaries:

1. The TUI never forges effective state. Only
   `crates/codegg-tui/src/commands/policy.rs` (the daemon-DTO cache) may build the
   cached policy view or issue `RuntimePolicySet`; no TUI file may touch
   `RuntimePreferenceStore`, capture an `ExecutionPolicySnapshot`, route
   escalations, or mutate loop approval/sandbox services.
2. `src/policy_surface.rs` stays frontend-neutral: presentation logic
   only (warning matrix, rendering, CLI resolution). It must not import
   daemon/TUI/server/agent/plugin/scheduler authority or perform I/O.
3. Capability scopes stay signed: `compute_signature` must cover the
   scope, and `verify_signature` must keep the legacy fallback for
   unscoped rows (so pre-M007 grants stay readable but scoped rows never
   verify against a scope-free signature).

Run:
  python3 scripts/check_policy_surface.py

Exit code 0 on success, 1 on failure.
"""

from __future__ import annotations

import contextlib
import io
import re
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# The TUI is its own crate. This named the pre-split `src/tui/` tree, which no
# longer exists: `Path.rglob` over a missing directory yields nothing, so every
# rule below passed by finding no file to read.
TUI = ROOT / "crates" / "codegg-tui" / "src"
POLICY_SURFACE = ROOT / "src" / "policy_surface.rs"
PERMISSION_MOD = ROOT / "src" / "permission" / "mod.rs"
TOOL_BATCH = ROOT / "src" / "agent" / "tool_batch.rs"

# Only this TUI file may translate daemon policy DTOs into the cached
# view or issue RuntimePolicySet (via CoreRequest through CoreClient).
POLICY_OWNER = "crates/codegg-tui/src/commands/policy.rs"

TUI_FORBIDDEN = [
    (re.compile(r"RuntimePreferenceStore"), "preference-store access"),
    (re.compile(r"ExecutionPolicySnapshot::capture"), "policy-snapshot capture"),
    (re.compile(r"route_escalation"), "approval routing"),
    (re.compile(r"request_human_approval"), "human-approval wait"),
    (re.compile(r"set_approval_mode"), "approval-mode mutation"),
    (re.compile(r"set_sandbox_profile"), "sandbox-profile mutation"),
    (re.compile(r"set_policy\s*\("), "policy-store write"),
    (re.compile(r"add_decision"), "permission-store write"),
]

SURFACE_FORBIDDEN = [
    (re.compile(r"crate::tui"), "TUI import"),
    (re.compile(r"crate::server"), "server import"),
    (re.compile(r"crate::agent"), "agent import"),
    (re.compile(r"crate::core::"), "core import"),
    (re.compile(r"crate::plugin"), "plugin import"),
    (re.compile(r"crate::scheduler"), "scheduler import"),
    (re.compile(r"crate::permission::"), "permission-checker import"),
    (re.compile(r"use tokio"), "tokio import"),
    (re.compile(r"std::fs"), "filesystem import"),
    (re.compile(r"std::env"), "environment import"),
    (re.compile(r"std::process"), "process import"),
    (re.compile(r"CoreRequest"), "protocol request construction"),
    (re.compile(r"CoreResponse"), "protocol response handling"),
]


def is_test_code(rel: str, line: str) -> bool:
    return (
        rel.startswith("tests/")
        or rel.endswith("_test.rs")
        or "#[cfg(test)]" in line
    )


def check_tui() -> list[str]:
    errors: list[str] = []
    for path in sorted(TUI.rglob("*.rs")):
        rel = str(path.relative_to(ROOT))
        if rel == POLICY_OWNER:
            continue
        try:
            lines = path.read_text().splitlines()
        except OSError as exc:
            return [f"cannot read {rel}: {exc}"]
        in_test = False
        for idx, line in enumerate(lines):
            stripped = line.strip()
            if stripped.startswith("//"):
                continue
            if "#[cfg(test)]" in line:
                in_test = True
            if in_test or "tests::" in rel:
                continue
            for pattern, label in TUI_FORBIDDEN:
                if pattern.search(line):
                    errors.append(f"  {rel}:{idx + 1}: {label}: {stripped}")
                    break
    return errors


def check_surface() -> list[str]:
    errors: list[str] = []
    try:
        lines = POLICY_SURFACE.read_text().splitlines()
    except OSError as exc:
        return [f"cannot read policy_surface.rs: {exc}"]
    in_test = False
    for idx, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("//"):
            continue
        if "#[cfg(test)]" in line:
            in_test = True
        if in_test:
            continue
        for pattern, label in SURFACE_FORBIDDEN:
            if pattern.search(line):
                errors.append(f"  src/policy_surface.rs:{idx + 1}: {label}: {stripped}")
                break
    text = "\n".join(lines)
    for required in [
        "pub fn warning_for",
        "pub fn format_policy_line",
        "pub fn format_policy_detail",
        "pub fn format_restore_summary",
        "pub fn resolve_cli_policy",
        "confirmations_required",
    ]:
        if required not in text:
            errors.append(f"  src/policy_surface.rs: missing required item {required}")
    return errors


def check_scope_signing() -> list[str]:
    errors: list[str] = []
    try:
        text = PERMISSION_MOD.read_text()
    except OSError as exc:
        return [f"cannot read permission/mod.rs: {exc}"]
    if "scope: Option<&str>" not in text:
        errors.append("permission/mod.rs: compute_signature must take the scope")
    if "mac.update(s.as_bytes())" not in text:
        errors.append("permission/mod.rs: scope must enter the HMAC material")
    if "compute_legacy_signature" not in text:
        errors.append("permission/mod.rs: legacy-signature fallback missing")
    if "decision.scope.is_none()" not in text:
        errors.append("permission/mod.rs: legacy fallback must be unscoped-rows only")
    return errors


def check_wiring() -> list[str]:
    errors: list[str] = []
    try:
        owner = (ROOT / POLICY_OWNER).read_text()
    except OSError as exc:
        return [f"cannot read {POLICY_OWNER}: {exc}"]
    for required in [
        "RuntimePolicySet",
        "ApprovalPreferenceGet",
        "ExecutionPolicyGet",
        "expected_revision",
        "pending_policy_confirm",
    ]:
        if required not in owner:
            errors.append(f"  {POLICY_OWNER}: missing required wiring {required}")
    try:
        batch = TOOL_BATCH.read_text()
    except OSError as exc:
        return [f"cannot read tool_batch.rs: {exc}"]
    if "decision_scopes_for_tool_call" not in batch:
        errors.append("tool_batch.rs: Always-choice persist must derive the capability scope")
    if "always_allow_scoped" not in batch or "always_deny_scoped" not in batch:
        errors.append("tool_batch.rs: Always-choice persist must use the scoped store variants")
    return errors


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths, so a self-test can point every one of them
# at a synthetic tree instead of re-reading the repository.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "TUI": "crates/codegg-tui/src",
    "POLICY_SURFACE": "src/policy_surface.rs",
    "PERMISSION_MOD": "src/permission/mod.rs",
    "TOOL_BATCH": "src/agent/tool_batch.rs",
}

_SELF_TEST_SOURCES = (
    "src/policy_surface.rs",
    "src/permission/mod.rs",
    "src/agent/tool_batch.rs",
    "crates/codegg-tui/src/commands/policy.rs",
    "crates/codegg-tui/src/app/mod.rs",
)

_CLEAN_RESULT = "check_policy_surface: ok"


def _run_at(root: Path) -> tuple[int, str]:
    """Run the guard's own main() against root, with its output captured."""
    saved = {name: globals()[name] for name in _SELF_TEST_PATHS}
    saved_argv = sys.argv
    buffer = io.StringIO()
    try:
        for name, rel in _SELF_TEST_PATHS.items():
            globals()[name] = root if rel == "" else root / rel
        sys.argv = [saved_argv[0]]
        with contextlib.redirect_stdout(buffer), contextlib.redirect_stderr(buffer):
            try:
                code = main()
            except SystemExit as exit_request:
                code = exit_request.code if isinstance(exit_request.code, int) else 1
    finally:
        globals().update(saved)
        sys.argv = saved_argv
    return code, buffer.getvalue()


def _synthetic_tree(real_root: Path, base: Path) -> Path:
    """A copy of every file this guard reads, inside a temporary directory."""
    tree = base / "tree"
    for rel in _SELF_TEST_SOURCES:
        source = real_root / rel
        if not source.is_file() or source.stat().st_size == 0:
            raise AssertionError(f"self-test source is missing or empty: {rel}")
        target = tree / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
    return tree


def _self_test() -> int:
    real_root = ROOT
    failures: list[str] = []

    def case(name: str, mutate, expect_code: int, needle: str) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tree = _synthetic_tree(real_root, Path(tmp))
            mutate(tree)
            code, output = _run_at(tree)
        if code != expect_code or needle not in output:
            failures.append(
                f"{name}: expected exit {expect_code} and {needle!r}; "
                f"got exit {code} and {output.strip()!r}"
            )

    def edit(tree: Path, rel: str, mutate_text) -> None:
        path = tree / rel
        original = path.read_text(encoding="utf-8")
        patched = mutate_text(original)
        if patched == original:
            raise AssertionError(f"self-test mutation did not change {rel}")
        path.write_text(patched, encoding="utf-8")

    def inject_production(text: str, line: str) -> str:
        marker = "#[cfg(test)]"
        index = text.find(marker)
        if index == -1:
            return text + "\n" + line + "\n"
        return text[:index] + line + "\n" + text[index:]

    def unchanged(tree: Path) -> None:
        return None

    def tui_forges_the_policy_view(tree: Path) -> None:
        # A frontend that reaches the preference store is a second authority
        # over the state the daemon owns.
        edit(
            tree,
            "crates/codegg-tui/src/app/mod.rs",
            lambda text: inject_production(text, "fn forged(store: &RuntimePreferenceStore) {}"),
        )

    def surface_imports_daemon_authority(tree: Path) -> None:
        edit(
            tree,
            "src/policy_surface.rs",
            lambda text: inject_production(text, "use crate::server::routes;"),
        )

    def surface_loses_a_required_item(tree: Path) -> None:
        edit(
            tree,
            "src/policy_surface.rs",
            lambda text: text.replace("pub fn warning_for", "pub fn warnings_for"),
        )

    def scope_leaves_the_signature(tree: Path) -> None:
        edit(
            tree,
            "src/permission/mod.rs",
            lambda text: text.replace("scope: Option<&str>", "scope: Option<ScopeRef>"),
        )

    def owner_loses_its_wiring(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/commands/policy.rs",
            lambda text: text.replace("pending_policy_confirm", "pending_policy_review"),
        )

    def always_choice_forgets_the_scope(tree: Path) -> None:
        edit(
            tree,
            "src/agent/tool_batch.rs",
            lambda text: text.replace("always_allow_scoped", "always_allow"),
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case(
        "the TUI forges the policy view",
        tui_forges_the_policy_view,
        1,
        "preference-store access",
    )
    case(
        "the presentation surface imports daemon authority",
        surface_imports_daemon_authority,
        1,
        "server import",
    )
    case(
        "the presentation surface loses a required item",
        surface_loses_a_required_item,
        1,
        "missing required item pub fn warning_for",
    )
    case("scope leaves the signature", scope_leaves_the_signature, 1, "must take the scope")
    case(
        "the policy owner loses its wiring",
        owner_loses_its_wiring,
        1,
        "missing required wiring pending_policy_confirm",
    )
    case(
        "an Always choice forgets the capability scope",
        always_choice_forgets_the_scope,
        1,
        "must use the scoped store variants",
    )

    # Anti-vacuity: the TUI half of this guard walked a directory that no
    # longer exists, so it accepted every frontend violation by reading no
    # file. This case pins the scan root to a directory that exists and holds
    # at least one non-owner file.
    tui_root = real_root / "crates" / "codegg-tui" / "src"
    if not tui_root.is_dir():
        failures.append(
            "anti-vacuity: the TUI scan root does not exist, so the frontend "
            "rules would check nothing"
        )
    else:
        scanned = [
            path
            for path in tui_root.rglob("*.rs")
            if str(path.relative_to(real_root)) != POLICY_OWNER
        ]
        if not scanned:
            failures.append(
                "anti-vacuity: the TUI scan root holds no file outside the policy "
                "owner, so the frontend rules would check nothing"
            )

    if failures:
        for failure in failures:
            print(f"policy-surface self-test failed: {failure}")
        return 1
    print("policy-surface self-test ok (7 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    errors: list[str] = []
    errors.extend(check_tui())
    errors.extend(check_surface())
    errors.extend(check_scope_signing())
    errors.extend(check_wiring())
    if errors:
        print("check_policy_surface: FAILED")
        for error in errors:
            print(f" - {error}")
        return 1
    print("check_policy_surface: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
