#!/usr/bin/env python3
"""Static guard for daemon authorization matrix invariants (identity M003).

Checks that every native ``CoreRequest`` variant is classified in the
centralized authorization service, that handlers do not hand-roll role
interpretation, and that the attribution migration stays additive.

Exit code 0 if all checks pass, 1 if any fail.
"""

from __future__ import annotations

import contextlib
import io
import re
import shutil
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
AUTHZ_POLICY_MODULE = REPO_ROOT / "crates" / "codegg-core" / "src" / "authorization" / "policy.rs"
AUTHZ_AUTHORITY_MODULE = REPO_ROOT / "crates" / "codegg-core" / "src" / "authorization" / "authority.rs"
PROTOCOL_CORE = REPO_ROOT / "crates" / "codegg-protocol" / "src" / "core.rs"
SCHEMA_MODULE = REPO_ROOT / "crates" / "codegg-core" / "src" / "session" / "schema.rs"
DAEMON_MODULE = REPO_ROOT / "src" / "core" / "daemon.rs"
AUTHZ_DOC = REPO_ROOT / "architecture" / "authorization.md"


def _read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def _request_variants() -> set[str]:
    """Variant names of the native ``CoreRequest`` enum."""
    source = _read(PROTOCOL_CORE)
    match = re.search(r"pub enum CoreRequest \{(.*?)\n\}", source, re.DOTALL)
    if not match:
        print("  FAIL: CoreRequest enum not found")
        return set()
    body = match.group(1)
    return set(re.findall(r"^\s{4}(\w+)(?:\s*\{|\s*,|\s*$)", body, re.MULTILINE))


def check_matrix_covers_every_request() -> bool:
    """Every CoreRequest variant has a match arm in operation_descriptor."""
    variants = _request_variants()
    if not variants:
        return False
    source = _read(AUTHZ_POLICY_MODULE)
    match = re.search(r"pub fn operation_descriptor\(.*?\{", source, re.DOTALL)
    if not match:
        print("  FAIL: operation_descriptor not found")
        return False
    # operation_descriptor ends where operation_capability_matrix begins.
    tail = source[match.end():]
    end = tail.find("pub fn operation_capability_matrix")
    body = tail[:end] if end != -1 else tail
    if re.search(r"\b_\s*=>", body):
        print("  FAIL: operation_descriptor must be exhaustive (no wildcard arm)")
        return False
    missing = sorted(v for v in variants if f"R::{v}" not in body)
    if missing:
        print(f"  FAIL: unclassified CoreRequest variants: {', '.join(missing)}")
        return False
    return True


def check_no_role_checks_in_daemon_dispatch() -> bool:
    """Daemon dispatch must ask for capabilities, not match on roles."""
    source = _read(DAEMON_MODULE)
    for pattern in ("ProjectRole::", "role_capabilities", "match role"):
        if pattern in source:
            print(f"  FAIL: daemon dispatch contains role interpretation ({pattern})")
            return False
    if "operation_descriptor" not in source or "authorize_request" not in source:
        print("  FAIL: daemon dispatch does not consult the authorization service")
        return False
    return True


def check_denials_carry_no_project_signal() -> bool:
    """denial_as_not_found must not embed project ids or secrets."""
    source = _read(AUTHZ_AUTHORITY_MODULE)
    match = re.search(r"pub fn denial_as_not_found\(\)(.*?)\n\}", source, re.DOTALL)
    if not match:
        print("  FAIL: denial_as_not_found not found")
        return False
    body = match.group(1)
    for forbidden in ("project_id", "principal", "secret", "token", "bearer"):
        if forbidden in body.lower():
            print(f"  FAIL: denial_as_not_found mentions {forbidden}")
            return False
    return True


def check_attribution_migration_additive() -> bool:
    """v53 creates origin_attribution additively with first-write-wins shape."""
    source = _read(SCHEMA_MODULE)
    if "migrate_v53" not in source:
        print("  FAIL: migrate_v53 not found")
        return False
    if "CREATE TABLE IF NOT EXISTS origin_attribution" not in source:
        print("  FAIL: origin_attribution table creation not found")
        return False
    if "PRIMARY KEY (scope_kind, scope_id)" not in source:
        print("  FAIL: origin_attribution immutability key not found")
        return False
    return True


def check_authorization_doc_exists() -> bool:
    """The operation-to-capability matrix doc must exist and name the service."""
    if not AUTHZ_DOC.is_file():
        print("  FAIL: architecture/authorization.md missing")
        return False
    source = _read(AUTHZ_DOC)
    for required in ("AuthorizationService", "LocalOwner", "visible_projects", "narrow"):
        if required not in source:
            print(f"  FAIL: authorization doc missing {required}")
            return False
    return True


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths, so a self-test can point every one of them
# at a synthetic tree instead of re-reading the repository.
_SELF_TEST_PATHS = {
    "REPO_ROOT": "",
    "AUTHZ_POLICY_MODULE": "crates/codegg-core/src/authorization/policy.rs",
    "AUTHZ_AUTHORITY_MODULE": "crates/codegg-core/src/authorization/authority.rs",
    "PROTOCOL_CORE": "crates/codegg-protocol/src/core.rs",
    "SCHEMA_MODULE": "crates/codegg-core/src/session/schema.rs",
    "DAEMON_MODULE": "src/core/daemon.rs",
    "AUTHZ_DOC": "architecture/authorization.md",
}

_SELF_TEST_SOURCES = (
    "crates/codegg-core/src/authorization/policy.rs",
    "crates/codegg-core/src/authorization/authority.rs",
    "crates/codegg-protocol/src/core.rs",
    "crates/codegg-core/src/session/schema.rs",
    "src/core/daemon.rs",
    "architecture/authorization.md",
)

_CLEAN_RESULT = "All authorization matrix invariants verified."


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
    real_root = REPO_ROOT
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

    def unchanged(tree: Path) -> None:
        return None

    def insert_after(text: str, marker: str, inserted: str) -> str:
        start = text.find(marker)
        if start == -1:
            raise AssertionError(f"self-test could not locate {marker!r}")
        brace = text.find("{", start)
        if brace == -1:
            raise AssertionError(f"self-test could not find the body of {marker!r}")
        return text[: brace + 1] + inserted + text[brace + 1 :]

    def unclassified_variant(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-protocol/src/core.rs",
            lambda text: text.replace(
                "pub enum CoreRequest {",
                "pub enum CoreRequest {\n    InjectedVariant,",
                1,
            ),
        )

    def wildcard_arm(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/authorization/policy.rs",
            lambda text: insert_after(
                text, "pub fn operation_descriptor", "\n        _ => unreachable!(),"
            ),
        )

    def role_interpretation(tree: Path) -> None:
        edit(
            tree,
            "src/core/daemon.rs",
            lambda text: text + "\nfn injected(role: Role) { let _ = ProjectRole::Owner; }\n",
        )

    def denial_carries_a_principal(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/authorization/authority.rs",
            lambda text: insert_after(
                text, "pub fn denial_as_not_found()", "\n        let _ = principal;"
            ),
        )

    def migration_withdrawn(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/session/schema.rs",
            lambda text: text.replace("migrate_v53", "withdraw_v53"),
        )

    def doc_loses_the_visibility_rule(tree: Path) -> None:
        edit(
            tree,
            "architecture/authorization.md",
            lambda text: text.replace("visible_projects", "project visibility"),
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    # A CoreRequest the matrix does not classify is an unauthorized operation.
    case(
        "unclassified CoreRequest variant",
        unclassified_variant,
        1,
        "unclassified CoreRequest variants: InjectedVariant",
    )
    # A wildcard arm makes the exhaustiveness claim vacuous.
    case(
        "wildcard arm in operation_descriptor",
        wildcard_arm,
        1,
        "must be exhaustive (no wildcard arm)",
    )
    case(
        "role interpretation in daemon dispatch",
        role_interpretation,
        1,
        "daemon dispatch contains role interpretation",
    )
    # A denial that names the principal is an existence oracle.
    case(
        "denial names a principal",
        denial_carries_a_principal,
        1,
        "denial_as_not_found mentions principal",
    )
    case("attribution migration withdrawn", migration_withdrawn, 1, "migrate_v53 not found")
    case(
        "authorization doc loses the visibility rule",
        doc_loses_the_visibility_rule,
        1,
        "authorization doc missing visible_projects",
    )

    # Anti-vacuity: every rule reads one of a fixed list of files, and the
    # matrix rule additionally needs a non-empty CoreRequest inventory. A
    # relocated enum would otherwise classify nothing and pass.
    protocol_text = (real_root / "crates/codegg-protocol/src/core.rs").read_text(
        encoding="utf-8"
    )
    if "pub enum CoreRequest {" not in protocol_text:
        failures.append(
            "anti-vacuity: the CoreRequest enum is not where the guard looks, so "
            "the matrix would cover zero requests"
        )

    if failures:
        for failure in failures:
            print(f"authorization-matrix self-test failed: {failure}")
        return 1
    print("authorization-matrix self-test ok (7 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    verbose = "--verbose" in sys.argv or "-v" in sys.argv
    checks: list[tuple[str, callable]] = [
        ("operation matrix covers every CoreRequest", check_matrix_covers_every_request),
        ("daemon dispatch asks capabilities, not roles", check_no_role_checks_in_daemon_dispatch),
        ("denials carry no project/existence signal", check_denials_carry_no_project_signal),
        ("attribution migration is additive", check_attribution_migration_additive),
        ("authorization architecture doc exists", check_authorization_doc_exists),
    ]

    results: list[tuple[str, bool]] = []
    for name, check_fn in checks:
        if verbose:
            print(f"CHECK: {name} ... ", end="", flush=True)
        try:
            passed = bool(check_fn())
        except Exception as exc:  # noqa: BLE001 - guard must fail loudly
            print(f"  FAIL: exception: {exc}")
            passed = False
        results.append((name, passed))
        if verbose:
            print("PASS" if passed else "FAIL")

    failed = [name for name, passed in results if not passed]
    if verbose:
        print()
        for name, passed in results:
            print(f"  [{'PASS' if passed else 'FAIL'}] {name}")
        print(f"\n{len(results) - len(failed)}/{len(results)} checks passed.")
    else:
        for name in failed:
            print(f"FAIL: {name}")

    if failed:
        print("Authorization matrix invariants violated.")
        return 1
    print("All authorization matrix invariants verified.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
