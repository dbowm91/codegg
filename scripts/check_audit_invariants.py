#!/usr/bin/env python3
"""Static guard for append-only audit foundation invariants (identity M004).

Checks that the coordinator-owned audit store stays append-only, that the
migration is additive and restart-safe, that metadata bounds and the secret
deny-list exist, that audit reads are authorized, and that the operator
documentation exists.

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
AUDIT_MODULE = REPO_ROOT / "crates" / "codegg-core" / "src" / "audit.rs"
SCHEMA_MODULE = REPO_ROOT / "crates" / "codegg-core" / "src" / "session" / "schema.rs"
AUTHZ_MODULE = REPO_ROOT / "crates" / "codegg-core" / "src" / "authorization.rs"
# Canonical descriptor source (team-collaboration post-closure M001 moved
# `operation_descriptor` from `authorization.rs` to `authorization/policy.rs`).
AUTHZ_POLICY_MODULE = (
    REPO_ROOT / "crates" / "codegg-core" / "src" / "authorization" / "policy.rs"
)
DAEMON_MODULE = REPO_ROOT / "src" / "core" / "daemon.rs"
PROTOCOL_CORE = REPO_ROOT / "crates" / "codegg-protocol" / "src" / "core.rs"
AUDIT_DOC = REPO_ROOT / "architecture" / "audit.md"


def _read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def check_migration_additive() -> bool:
    """v54 creates audit_event/audit_body additively with sequence authority."""
    source = _read(SCHEMA_MODULE)
    if "migrate_v54" not in source:
        print("  FAIL: migrate_v54 not found")
        return False
    for required in (
        "CREATE TABLE IF NOT EXISTS audit_event",
        "CREATE TABLE IF NOT EXISTS audit_body",
        "seq INTEGER PRIMARY KEY AUTOINCREMENT",
        "event_id TEXT NOT NULL UNIQUE",
        "ON CONFLICT(event_id) DO NOTHING",
    ):
        if required not in source and required not in _read(AUDIT_MODULE):
            print(f"  FAIL: audit migration/store missing {required!r}")
            return False
    if "CREATE TABLE IF NOT EXISTS audit_event" not in source:
        print("  FAIL: audit_event table creation not found")
        return False
    if "CREATE TABLE IF NOT EXISTS audit_body" not in source:
        print("  FAIL: audit_body table creation not found")
        return False
    return True


def check_structural_rows_have_no_update_or_delete() -> bool:
    """Production code must never UPDATE or DELETE audit_event rows."""
    source = _read(AUDIT_MODULE)
    for statement in re.findall(r"(?i)\b(UPDATE|DELETE)\s+.*audit_event\b", source):
        print(f"  FAIL: audit_event has a mutating statement ({statement})")
        return False
    # Retention may delete from audit_body only; structural deletes are banned.
    if re.search(r"(?i)DELETE\s+FROM\s+audit_event", source):
        print("  FAIL: audit_event structural delete found")
        return False
    if "DELETE FROM audit_body" not in source:
        print("  FAIL: retention expiry must delete only from audit_body")
        return False
    return True


def check_bounded_metadata_and_redaction() -> bool:
    """Bounded metadata constants and the secret deny-list must exist."""
    source = _read(AUDIT_MODULE)
    for required in (
        "MAX_METADATA_ENTRIES",
        "MAX_METADATA_VALUE_LENGTH",
        "MAX_METADATA_TOTAL_BYTES",
        "MAX_BODY_BYTES",
        "MAX_QUERY_LIMIT",
        "MAX_EXPORT_EVENTS",
        "SECRET_KEY_SUBSTRINGS",
        "SECRET_VALUE_SUBSTRINGS",
        "SecretDetected",
    ):
        if required not in source:
            print(f"  FAIL: audit module missing {required}")
            return False
    return True


def check_query_is_authorized() -> bool:
    """Audit reads must require audit.read at the daemon gate."""
    authz = _read(AUTHZ_MODULE)
    # Canonical operation inventory lives in authorization/policy.rs since
    # team-collaboration post-closure M001; accept either location so the
    # guard fails only when the mapping is truly absent.
    policy = _read(AUTHZ_POLICY_MODULE) if AUTHZ_POLICY_MODULE.is_file() else ""
    combined = authz + "\n" + policy
    for operation in ('"audit_query"', '"audit_export"'):
        if operation not in combined:
            print(f"  FAIL: authorization matrix missing {operation}")
            return False
    if "Capability::AuditRead" not in _read(AUDIT_MODULE) and "audit.read" not in combined:
        print("  FAIL: authorization matrix missing audit.read")
        return False
    if '"audit_query"' not in combined or "AuditRead" not in combined:
        print("  FAIL: authorization matrix missing audit.read grant")
        return False
    daemon = _read(DAEMON_MODULE)
    # Daemon dispatch split across daemon.rs plus daemon_ops/daemon_family
    # modules; consult all of them so the guard tracks the move.
    daemon_ops = REPO_ROOT / "src" / "core" / "daemon_ops.rs"
    daemon_family = REPO_ROOT / "src" / "core" / "daemon_family.rs"
    daemon_combined = daemon
    for extra in (daemon_ops, daemon_family):
        if extra.is_file():
            daemon_combined += "\n" + _read(extra)
    for variant in ("AuditQuery", "AuditExport", "AuditCapabilities"):
        if f"CoreRequest::{variant}" not in daemon_combined:
            print(f"  FAIL: daemon dispatch missing CoreRequest::{variant}")
            return False
    if "authorize_request" not in daemon_combined and "authorize_request" not in daemon:
        print("  FAIL: daemon dispatch does not consult the authorization service")
        return False
    protocol = _read(PROTOCOL_CORE)
    for dto in ("AuditQueryRequestDto", "AuditExportRequestDto", "AuditEventDto"):
        if dto not in protocol:
            print(f"  FAIL: protocol missing {dto}")
            return False
    audit = _read(AUDIT_MODULE)
    if "AuditDecisionProvenance" not in audit or "AuthenticatedPrincipal" not in audit:
        print("  FAIL: audit builder must take transport-bound principal + provenance")
        return False
    if "audit_provenance" not in authz:
        print("  FAIL: authorization bridge audit_provenance not found")
        return False
    return True


def check_coordinator_sequence_and_idempotency() -> bool:
    """Sequence authority and idempotency wording must be pinned in code."""
    source = _read(AUDIT_MODULE)
    for required in ("AUTOINCREMENT", "ON CONFLICT(event_id) DO NOTHING", "max_seq"):
        if required not in source and required not in _read(SCHEMA_MODULE):
            print(f"  FAIL: sequence/idempotency marker missing: {required}")
            return False
    return True


def check_audit_doc_exists() -> bool:
    """Operator retention/failure documentation must exist."""
    if not AUDIT_DOC.is_file():
        print("  FAIL: architecture/audit.md missing")
        return False
    source = _read(AUDIT_DOC)
    for required in ("append-only", "retention", "backpressure", "audit.read", "redact"):
        if required.lower() not in source.lower():
            print(f"  FAIL: audit doc missing {required}")
            return False
    return True


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths, so a self-test can point every one of them
# at a synthetic tree instead of re-reading the repository.
_SELF_TEST_PATHS = {
    "REPO_ROOT": "",
    "AUDIT_MODULE": "crates/codegg-core/src/audit.rs",
    "SCHEMA_MODULE": "crates/codegg-core/src/session/schema.rs",
    "AUTHZ_MODULE": "crates/codegg-core/src/authorization.rs",
    "AUTHZ_POLICY_MODULE": "crates/codegg-core/src/authorization/policy.rs",
    "DAEMON_MODULE": "src/core/daemon.rs",
    "PROTOCOL_CORE": "crates/codegg-protocol/src/core.rs",
    "AUDIT_DOC": "architecture/audit.md",
}

_SELF_TEST_SOURCES = (
    "crates/codegg-core/src/audit.rs",
    "crates/codegg-core/src/session/schema.rs",
    "crates/codegg-core/src/authorization.rs",
    "crates/codegg-core/src/authorization/policy.rs",
    "src/core/daemon.rs",
    "src/core/daemon_ops.rs",
    "src/core/daemon_family.rs",
    "crates/codegg-protocol/src/core.rs",
    "architecture/audit.md",
)

_CLEAN_RESULT = "All audit foundation invariants verified."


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

    def rename(text: str, old: str, new: str) -> str:
        if old not in text:
            raise AssertionError(f"self-test could not locate {old!r}")
        return text.replace(old, new)

    # The migration is additive or it is not: a renamed or dropped migration
    # leaves the tables uncreated on an upgraded store.
    case(
        "migration removed",
        lambda tree: edit(
            tree,
            "crates/codegg-core/src/session/schema.rs",
            lambda text: rename(text, "migrate_v54", "withdraw_v54"),
        ),
        1,
        "migrate_v54 not found",
    )
    # ... and a row mutation in the store defeats append-only.
    case(
        "structural delete added",
        lambda tree: edit(
            tree,
            "crates/codegg-core/src/audit.rs",
            lambda text: text + '\nconst INJECTED: &str = "DELETE FROM audit_event";\n',
        ),
        1,
        "audit_event has a mutating statement",
    )
    case(
        "metadata bound removed",
        lambda tree: edit(
            tree,
            "crates/codegg-core/src/audit.rs",
            lambda text: rename(text, "MAX_BODY_BYTES", "BODY_BYTES"),
        ),
        1,
        "audit module missing MAX_BODY_BYTES",
    )
    # The authorization matrix must name the read capability, and the daemon
    # must dispatch the request: both halves are checked end to end.
    def drop_daemon_dispatch(tree: Path) -> None:
        # The dispatch is split across daemon.rs, daemon_ops.rs and
        # daemon_family.rs, and the guard reads all three. A defect that
        # survives in any of them is not a defect, so every copy is renamed.
        touched = 0
        for rel in ("src/core/daemon.rs", "src/core/daemon_ops.rs", "src/core/daemon_family.rs"):
            path = tree / rel
            text = path.read_text(encoding="utf-8")
            if "CoreRequest::AuditQuery" not in text:
                continue
            path.write_text(
                text.replace("CoreRequest::AuditQuery", "CoreRequest::AuditRead"),
                encoding="utf-8",
            )
            touched += 1
        if touched == 0:
            raise AssertionError("self-test could not locate CoreRequest::AuditQuery")

    case(
        "daemon dispatch arm removed",
        drop_daemon_dispatch,
        1,
        "daemon dispatch missing CoreRequest::AuditQuery",
    )
    case(
        "operator documentation loses a bound",
        lambda tree: edit(
            tree,
            "architecture/audit.md",
            lambda text: rename(text, "backpressure", "flow control"),
        ),
        1,
        "audit doc missing",
    )

    # Anti-vacuity: every rule reads one of a fixed list of files. A relocated
    # file would make its rule read nothing, so each entry is asserted to exist
    # and carry content in the fixture.
    for rel in _SELF_TEST_SOURCES:
        source = real_root / rel
        if not source.is_file() or source.stat().st_size == 0:
            failures.append(f"anti-vacuity: a file this guard reads is missing or empty: {rel}")

    if failures:
        for failure in failures:
            print(f"audit-invariants self-test failed: {failure}")
        return 1
    print("audit-invariants self-test ok (6 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    verbose = "--verbose" in sys.argv or "-v" in sys.argv
    checks: list[tuple[str, object]] = [
        ("audit migration is additive with sequence authority", check_migration_additive),
        ("structural rows have no UPDATE/DELETE path", check_structural_rows_have_no_update_or_delete),
        ("bounded metadata and secret redaction exist", check_bounded_metadata_and_redaction),
        ("audit reads are authorized end to end", check_query_is_authorized),
        ("coordinator sequence and idempotency pinned", check_coordinator_sequence_and_idempotency),
        ("audit operator documentation exists", check_audit_doc_exists),
    ]

    results: list[tuple[str, bool]] = []
    for name, check_fn in checks:
        if verbose:
            print(f"CHECK: {name} ... ", end="", flush=True)
        try:
            passed = bool(check_fn())  # type: ignore[operator]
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
        print("Audit foundation invariants violated.")
        return 1
    print("All audit foundation invariants verified.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
