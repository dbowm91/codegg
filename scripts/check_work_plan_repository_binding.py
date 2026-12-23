#!/usr/bin/env python3
"""Static lint: repository-Plan binding ownership guard (Eggplan M003).

Enforces the CodeGG-owned boundaries from
``plans/implementation/eggplan-assessment-integration/004-repository-plan-binding-and-writeback.md``:

  1. ``RepositoryStore::open`` / ``open_read_only`` production use is confined
     to the approved application binding module
     (``src/work_plan_repository_binding.rs``), plus the crate re-export and
     tests. The C001 attempt-capture helper
     (``src/execution_subject_capture.rs``) may additionally call
     ``open_read_only`` for the best-effort Eggplan-compatible digest, but
     never a mutating open. Tools, arbiter, scheduler, and the WorkOrder
     coordinator never open an Eggplan store.
  2. ``eggplan-repo`` is absent from ``codegg-core`` (and every other
     non-root crate manifest).
  3. Only the validated translator in the binding module rewrites
     ``SubjectRevision.repository_id``; no blind repository-id replacement
     exists anywhere else.
  4. Bound completion cannot reach the ordinary CodeGG ``Completed``
     transition: the arbiter refuses a bound plan, and the only site that
     finalizes a bound plan calls ``finalize_closure``.
  5. No code copies the repository-local ``.eggplan`` state root into a
     managed worktree.
  6. The v68 migration exists and adds the three binding tables.

Run:

  python3 scripts/check_work_plan_repository_binding.py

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

APPROVED_OWNER = "src/work_plan_repository_binding.rs"
SUBJECT_OWNER = "crates/egggit/src/subject.rs"
STATE_DIR = ".eggplan"

FAILURES: list[str] = []


def fail(message: str) -> None:
    FAILURES.append(message)


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


def code_lines(rel: str) -> list[tuple[int, str]]:
    """Non-comment source lines with 1-based numbers."""
    out: list[tuple[int, str]] = []
    for i, line in enumerate(read(rel).splitlines(), 1):
        stripped = line.strip()
        if stripped.startswith("//"):
            continue
        out.append((i, line.split("//")[0]))
    return out


def rust_sources() -> list[Path]:
    paths: list[Path] = []
    for base in ("src", "crates", "tests", "benches"):
        directory = ROOT / base
        if directory.is_dir():
            paths.extend(sorted(directory.rglob("*.rs")))
    return paths


def rel(path: Path) -> str:
    return str(path.relative_to(ROOT))


def is_test_path(path: str) -> bool:
    return path.startswith("tests/") or "/tests/" in path or path.endswith("_test.rs")


# --- Self-test --------------------------------------------------------------

# Every path this guard reads is derived from ROOT, so pointing ROOT at a
# fixture repoints the whole guard: the file reads and the src/crates/tests
# walks alike.
_SELF_TEST_PATHS = {
    "ROOT": "",
}

_SELF_TEST_SOURCES = (
    "src/work_plan_repository_binding.rs",
    "src/work_plan_arbiter.rs",
    "crates/codegg-core/src/session/schema.rs",
    "crates/codegg-core/src/storage/mod.rs",
    "crates/codegg-core/src/work_plan/repository_binding.rs",
    "crates/egggit/src/subject.rs",
    "crates/codegg-core/Cargo.toml",
)

_CLEAN_RESULT = "repository-binding ownership check passed"


def _run_at(root: Path) -> tuple[int, str]:
    """Run the guard's own main() against root, with its output captured."""
    saved = {name: globals()[name] for name in _SELF_TEST_PATHS}
    saved_failures = list(FAILURES)
    saved_argv = sys.argv
    buffer = io.StringIO()
    try:
        del FAILURES[:]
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
        FAILURES[:] = saved_failures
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

    def write(tree: Path, rel: str, text: str) -> None:
        path = tree / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def unchanged(tree: Path) -> None:
        return None

    def store_opened_outside_the_binding(tree: Path) -> None:
        write(
            tree,
            "src/work_plan_tool.rs",
            "fn open() { let _ = RepositoryStore::open(path); }\n",
        )

    def read_only_open_in_the_capture_helper(tree: Path) -> None:
        # C001 allows the attempt-capture helper a read-only open for its
        # best-effort digest, and nothing more.
        write(
            tree,
            "src/execution_subject_capture.rs",
            "fn digest() { let _ = RepositoryStore::open_read_only(path); }\n",
        )

    def eggplan_dependency_in_a_member(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/Cargo.toml",
            lambda text: text + '\neggplan-repo = "0.1"\n',
        )

    def eggplan_dependency_in_build_output(tree: Path) -> None:
        write(
            tree,
            "target/scratch-baseline/Cargo.toml",
            '[workspace]\nmembers = ["."]\n\neggplan-repo = "0.1"\n',
        )

    def arbiter_stops_refusing_bound_plans(tree: Path) -> None:
        edit(
            tree,
            "src/work_plan_arbiter.rs",
            lambda text: text.replace(
                "repository_bound_plan_requires_guarded_closure", "completion_allowed"
            ),
        )

    def closure_owned_outside_the_binding(tree: Path) -> None:
        write(
            tree,
            "src/work_plan_closure.rs",
            "fn close() { finalize_closure(binding); }\n",
        )

    def state_root_copied_into_a_worktree(tree: Path) -> None:
        write(
            tree,
            "src/worktree_injected.rs",
            'fn copy_state() { let _ = ".eggplan"; }\n',
        )

    def migration_withdrawn(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/session/schema.rs",
            lambda text: text.replace("async fn migrate_v68", "async fn withdraw_v68"),
        )

    def layout_version_mismatch(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/storage/mod.rs",
            lambda text: text.replace("STORAGE_LAYOUT_VERSION: u32 = ", "STORAGE_LAYOUT_VERSION: u32 = 1; // "),
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case(
        "store opened outside the binding module",
        store_opened_outside_the_binding,
        1,
        "RepositoryStore construction outside the approved",
    )
    case(
        "read-only open in the capture helper",
        read_only_open_in_the_capture_helper,
        0,
        _CLEAN_RESULT,
    )
    case(
        "Eggplan dependency in a member manifest",
        eggplan_dependency_in_a_member,
        1,
        "Eggplan crate dependency must stay in the root manifest",
    )
    case(
        "Eggplan dependency in build output under target/",
        eggplan_dependency_in_build_output,
        0,
        _CLEAN_RESULT,
    )
    case(
        "arbiter stops refusing a bound plan",
        arbiter_stops_refusing_bound_plans,
        1,
        "must refuse a repository-bound plan",
    )
    case(
        "closure finalised outside the binding module",
        closure_owned_outside_the_binding,
        1,
        "guarded repository closure is owned by",
    )
    case(
        "state root reaches a managed worktree",
        state_root_copied_into_a_worktree,
        1,
        "must never be copied into a managed worktree",
    )
    case("v68 migration withdrawn", migration_withdrawn, 1, "migrate_v68 is missing")
    case(
        "layout version disagrees with the migrations",
        layout_version_mismatch,
        1,
        "STORAGE_LAYOUT_VERSION must match",
    )

    # Anti-vacuity: rules 1, 3, 4, 5 read rust_sources(), a four-root walk. A
    # tree whose sources moved would leave the whole guard scanning nothing but
    # its fixed reads, and rule 2 would find no manifest to inspect.
    walked = len(
        [
            path
            for base in ("src", "crates")
            for path in (real_root / base).rglob("*.rs")
        ]
    )
    if walked == 0:
        failures.append(
            "anti-vacuity: the src/ and crates/ walks find no Rust files, so the "
            "ownership rules would check nothing"
        )
    manifests = [
        path
        for path in real_root.rglob("Cargo.toml")
        if path.name == "Cargo.toml" and "target" not in path.relative_to(real_root).parts
    ]
    if len(manifests) < 2:
        failures.append(
            "anti-vacuity: fewer than two manifests are reachable, so the member "
            "dependency rule would inspect nothing"
        )

    if failures:
        for failure in failures:
            print(f"work-plan-repository-binding self-test failed: {failure}")
        return 1
    print(f"work-plan-repository-binding self-test ok (10 cases, {walked} sources)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    if not (ROOT / APPROVED_OWNER).exists():
        fail(f"missing approved binding module: {APPROVED_OWNER}")

    sources = rust_sources()

    # 1. Repository store ownership.
    store_call = re.compile(r"RepositoryStore::(open|open_read_only|open_with_options)\b")
    for path in sources:
        name = rel(path)
        if name == APPROVED_OWNER or is_test_path(name):
            continue
        for lineno, line in code_lines(name):
            match = store_call.search(line)
            if not match:
                continue
            # C001: the attempt-capture helper may open read-only for the
            # best-effort Eggplan-compatible digest, never a mutating open.
            if name == "src/execution_subject_capture.rs" and match.group(1) == "open_read_only":
                continue
            fail(
                f"{name}:{lineno}: RepositoryStore construction outside the approved "
                f"binding module {APPROVED_OWNER}"
            )

    # 2. eggplan-repo is application-layer only.
    for manifest in sorted(ROOT.rglob("Cargo.toml")):
        name = rel(manifest)
        if name == "Cargo.toml":
            continue
        # Build output is not a workspace member. A scratch tree extracted
        # under `target/` carries a copy of an older manifest, and reading it
        # as one of this repository's members would report a violation that no
        # shipped manifest carries. The test is on the repository-relative
        # parts, so an ancestor directory named `target` cannot switch the
        # rule off.
        if "target" in name.split("/"):
            continue
        text = manifest.read_text(encoding="utf-8")
        if re.search(r"^\s*eggplan-(repo|core|codegg-compat)\b", text, re.MULTILINE):
            fail(
                f"{name}: Eggplan crate dependency must stay in the root manifest "
                "(application layer only)"
            )

    # 3. Repository-id translation is confined to the validated translator.
    translate = re.compile(r"translate_historical_subject")
    for path in sources:
        name = rel(path)
        for lineno, line in code_lines(name):
            if not re.search(r"SubjectRevision", line):
                continue
            if re.search(r"repository_id:\s*\w", line) and "translate_historical_subject" not in name:
                # Constructing an Eggplan subject with a literal repository id
                # outside the binding module is a blind relabel.
                if re.search(r"repository_id:\s*(binding\.|store\.|\"|[a-z_]+\.to_string\(\))", line):
                    fail(
                        f"{name}:{lineno}: SubjectRevision repository_id rewrite outside the "
                        "validated binding translator"
                    )
    if translate.search(read(APPROVED_OWNER)) is None:
        fail(f"{APPROVED_OWNER}: validated subject translator is missing")

    # 4. Bound completion cannot use the ordinary Completed transition.
    arbiter = read("src/work_plan_arbiter.rs")
    if "repository_bound_plan_requires_guarded_closure" not in arbiter:
        fail(
            "src/work_plan_arbiter.rs: the ordinary turn-end completion path must refuse a "
            "repository-bound plan (guarded Eggplan closure is the only closure authority)"
        )
    finalizer = read(APPROVED_OWNER)
    if "finalize_closure" not in finalizer:
        fail(f"{APPROVED_OWNER}: guarded repository closure must go through finalize_closure")
    for path in sources:
        name = rel(path)
        if name == APPROVED_OWNER or is_test_path(name):
            continue
        for lineno, line in code_lines(name):
            if "finalize_closure" in line:
                fail(
                    f"{name}:{lineno}: guarded repository closure is owned by {APPROVED_OWNER}"
                )

    # 5. The repository-local state root is never copied into a worktree.
    for path in sources:
        name = rel(path)
        for lineno, line in code_lines(name):
            if "excluding_path" in line and name == SUBJECT_OWNER:
                continue
            if STATE_DIR not in line:
                continue
            if re.search(r"worktree", name) and not is_test_path(name):
                fail(
                    f"{name}:{lineno}: the repository-local Eggplan state root must never be "
                    "copied into a managed worktree"
                )
    for path in sources:
        name = rel(path)
        if is_test_path(name):
            continue
        for lineno, line in code_lines(name):
            if re.search(r"(copy|copy_dir|write|create_dir|rename)\w*\s*\([^)]*eggplan", line):
                fail(
                    f"{name}:{lineno}: no code may create or copy an Eggplan state root"
                )

    # 6. The v68 migration and the three binding tables exist.
    schema = read("crates/codegg-core/src/session/schema.rs")
    if not re.search(r"async fn migrate_v68\b", schema):
        fail("crates/codegg-core/src/session/schema.rs: migrate_v68 is missing")
    if "crate::work_plan::WORK_PLAN_REPOSITORY_BINDING_SCHEMA_STATEMENTS" not in schema:
        fail(
            "crates/codegg-core/src/session/schema.rs: migrate_v68 must apply the binding "
            "schema statements"
        )
    binding = read("crates/codegg-core/src/work_plan/repository_binding.rs")
    for table in (
        "work_plan_eggplan_binding",
        "work_plan_eggplan_item_binding",
        "work_order_eggplan_binding",
    ):
        if f"CREATE TABLE IF NOT EXISTS {table}" not in binding:
            fail(
                f"crates/codegg-core/src/work_plan/repository_binding.rs: missing table {table}"
            )
    migration_cases = re.findall(r"^\s*(\d+)\s*=>\s*migrate_v\d+\(", schema, re.MULTILINE)
    storage = read("crates/codegg-core/src/storage/mod.rs")
    layout_version = re.search(r"STORAGE_LAYOUT_VERSION:\s*u32\s*=\s*(\d+)", storage)
    if not migration_cases:
        fail("crates/codegg-core/src/session/schema.rs: no numbered migrations found")
    elif layout_version is None:
        fail("crates/codegg-core/src/storage/mod.rs: STORAGE_LAYOUT_VERSION is missing")
    elif int(layout_version.group(1)) != max(map(int, migration_cases)):
        fail(
            "crates/codegg-core/src/storage/mod.rs: STORAGE_LAYOUT_VERSION must match "
            f"the highest migration ({max(map(int, migration_cases))})"
        )

    if FAILURES:
        print("repository-binding ownership check failed:")
        for failure in FAILURES:
            print(f"  - {failure}")
        return 1
    print("repository-binding ownership check passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
