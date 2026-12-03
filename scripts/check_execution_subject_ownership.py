#!/usr/bin/env python3
"""Static lint: execution-subject provenance ownership guard (Eggplan M001, M003 C001).

Enforces the CodeGG-owned provenance invariants from
``plans/implementation/eggplan-assessment-integration/001-durable-execution-subject-provenance.md``
as repaired by
``plans/implementation/eggplan-assessment-integration/005-m003-c001-dirty-subject-provenance-and-bound-evidence.md``:

  1. Subject capture lives only in the approved Git owner:
     ``capture_git_source_subject`` is defined once in
     ``crates/egggit/src/subject.rs`` and called only from the
     application-level v2 helper (``src/execution_subject_capture.rs``),
     the M002 assessment facade (current-subject reads only, never
     persisted provenance), plus the crate re-export and tests.
  1b. The administrative-exclusion capture entry point (M003) is defined
     exactly once in the approved Git owner and called only from the M003
     repository-binding identity proof.
  1c. All authoritative attempt-start/seal capture goes through the
     approved v2 helper ``capture_attempt_revision``: the scheduler
     boundary never constructs ``ExecutionSubjectRevision`` literals or
     calls raw capture directly.
  2. ``src/work_plan_evidence.rs`` never captures: no ``egggit`` use, no
     capture/seal calls, no process spawn, no ``current_dir``, no
     provenance writes. Both resolvers load durable attempt provenance
     (``agent_run.run_id`` link) only.
  3. No new raw ``git`` subprocess owner is introduced.
  4. Provenance authority is ``JobAttempt.source_subject``, never
     ``JobRecord`` fields or free-form job labels.
  5. The v67 migration exists and adds ``source_subject_json``.
  6. C001 translator rules: the bound historical translator reads only the
     persisted ``eggplan_dirty_digest`` (never the native ``dirty_digest``)
     for bound Eggplan subjects; the E1/C/E2 sandwich proof exists, captures
     the Eggplan side twice through
     ``eggplan_repo::capture_git_subject_fingerprint``, and carries its typed
     changed-during-proof error; no current-worktree historical backfill
     helper exists; ``codegg-core`` has no Eggplan crate dependency.

Run:

  python3 scripts/check_execution_subject_ownership.py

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

sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402  (path is set above)

ROOT = Path(__file__).resolve().parent.parent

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


_TEST_SPAN_CACHE: dict[Path, tuple[str, list[tuple[int, int]]]] = {}


def _source_and_spans(path: Path) -> tuple[str, list[tuple[int, int]]]:
    cached = _TEST_SPAN_CACHE.get(path)
    if cached is not None:
        return cached
    try:
        text = path.read_text(encoding="utf-8")
    except (FileNotFoundError, IsADirectoryError):
        result: tuple[str, list[tuple[int, int]]] = ("", [])
    else:
        result = (text, rust_test_scan.cfg_test_module_spans(text))
    _TEST_SPAN_CACHE[path] = result
    return result


def in_test_module(path: Path, lineno: int) -> bool:
    """True if `lineno` falls inside a `#[cfg(test)]`-gated module.

    The scanner decides where the module ends, never a brace counter over
    raw text. A counter cannot see a brace spelled inside a string literal
    and it has no notion of a lifetime, so on this tree it never reached
    depth zero at the first `mod tests` and reported twenty *test-only*
    `Command::new("git")` calls as new production owners. That is the
    false-positive direction: it hid the rule behind noise instead of
    enforcing it. `rust_test_scan` lexes literals and comments, so the
    span is the module's own.
    """
    text, spans = _source_and_spans(path)
    if not spans:
        return False
    line_start = 0
    for _ in range(lineno - 1):
        next_newline = text.find("\n", line_start)
        if next_newline < 0:
            return False
        line_start = next_newline + 1
    return any(start <= line_start < end for start, end in spans)


# --- Self-test --------------------------------------------------------------

# The guard walks src/ and crates/ from ROOT and reads a fixed set of files
# through read(). Pointing ROOT at a fixture tree therefore repoints every rule
# at once, and the fixture holds exactly the files the guard reads.
_SELF_TEST_PATHS = {
    "ROOT": "",
}

# The fixture must contain every file read(rel) names, or the guard raises
# instead of reporting. The two scheduler files and the evidence resolver are
# the rules' subjects; the manifests are the dependency rule's.
_SELF_TEST_SOURCES = (
    "crates/egggit/src/subject.rs",
    "src/work_plan_evidence.rs",
    "src/scheduler/scheduler.rs",
    "src/scheduler/executor.rs",
    "src/execution_subject_capture.rs",
    "src/work_plan_eggplan.rs",
    "src/work_plan_repository_binding.rs",
    "crates/codegg-core/src/jobs/mod.rs",
    "crates/codegg-core/src/session/schema.rs",
    "crates/codegg-core/Cargo.toml",
)

_CLEAN_RESULT = "execution-subject ownership guard ok"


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

    def append(tree: Path, rel: str, extra: str) -> None:
        edit(tree, rel, lambda text: text + "\n" + extra + "\n")

    def unchanged(tree: Path) -> None:
        return None

    def provenance_field_removed(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/jobs/mod.rs",
            lambda text: text.replace("pub source_subject", "pub attempt_subject", 1),
        )

    def second_capture_definition(tree: Path) -> None:
        append(
            tree,
            "src/work_plan_evidence.rs",
            "fn capture_git_source_subject(handle: &Handle) -> SourceSubject { todo!() }",
        )

    def scheduler_literal(tree: Path) -> None:
        append(
            tree,
            "src/scheduler/scheduler.rs",
            "fn injected() { let _ = ExecutionSubjectRevision { dirty_digest: none() }; }",
        )

    def backfill_helper(tree: Path) -> None:
        append(tree, "src/work_plan_evidence.rs", "fn backfill_from_current_worktree() {}")

    def eggplan_dependency(tree: Path) -> None:
        append(tree, "crates/codegg-core/Cargo.toml", 'eggplan-repo = "0.1"')

    def migration_renamed(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/session/schema.rs",
            lambda text: text.replace("migrate_v67", "withdraw_v67"),
        )

    def raw_git_in_test_module(tree: Path) -> None:
        # Test code owns raw commands for fixtures; only production ownership
        # is restricted, so this must stay accepted.
        append(
            tree,
            "src/execution_subject_capture.rs",
            '#[cfg(test)]\nmod injected {\n    fn f() { Command::new("git"); }\n}',
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case(
        "provenance authority removed from the attempt",
        provenance_field_removed,
        1,
        "JobAttempt must carry the source_subject provenance field",
    )
    case(
        "second capture definition",
        second_capture_definition,
        1,
        "capture_git_source_subject must be defined exactly once",
    )
    case(
        "scheduler constructs a provenance literal",
        scheduler_literal,
        1,
        "scheduler must not construct ExecutionSubjectRevision literals",
    )
    case(
        "historical backfill helper",
        backfill_helper,
        1,
        "no historical backfill helper may exist",
    )
    case(
        "codegg-core gains an Eggplan dependency",
        eggplan_dependency,
        1,
        "codegg-core must not depend on Eggplan crates",
    )
    case("migration withdrawn", migration_renamed, 1, "migrate_v67 missing")
    case(
        "raw git command only in test code",
        raw_git_in_test_module,
        0,
        _CLEAN_RESULT,
    )

    # Anti-vacuity: rules 1, 1a, 1b, 1d, 3, 3b and 6b are directory walks. A
    # rename that moved src/ or crates/ would leave every one of them scanning
    # zero files and passing, which is the defect this case exists for.
    for rel in ("src", "crates"):
        walked = len(list((real_root / rel).rglob("*.rs")))
        if walked == 0:
            failures.append(
                f"anti-vacuity: the {rel}/ walk finds no Rust files, so the "
                "ownership rules would check nothing"
            )

    if failures:
        for failure in failures:
            print(f"execution-subject-ownership self-test failed: {failure}")
        return 1
    print("execution-subject-ownership self-test ok (8 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    for rel in [
        "crates/egggit/src/subject.rs",
        "src/work_plan_evidence.rs",
    ]:
        if not (ROOT / rel).exists():
            fail(f"missing module: {rel}")

    # 1. Capture definition is unique to the approved Git owner.
    definition_sites = []
    for path in list(ROOT.joinpath("crates").rglob("*.rs")) + list(
        ROOT.joinpath("src").rglob("*.rs")
    ):
        rel = str(path.relative_to(ROOT))
        for i, line in code_lines(rel):
            if re.search(r"\bfn capture_git_source_subject\s*\(", line):
                definition_sites.append(f"{rel}:{i}")
    unique_files = {site.rsplit(":", 1)[0] for site in definition_sites}
    if unique_files != {"crates/egggit/src/subject.rs"} or len(definition_sites) != 1:
        fail(
            "capture_git_source_subject must be defined exactly once in "
            f"crates/egggit/src/subject.rs; found: {definition_sites}"
        )

    # 1a. The administrative-exclusion capture entry point (M003) is also
    # defined exactly once in the approved Git owner.
    excluding_sites = []
    for path in list(ROOT.joinpath("crates").rglob("*.rs")) + list(
        ROOT.joinpath("src").rglob("*.rs")
    ):
        rel = str(path.relative_to(ROOT))
        for i, line in code_lines(rel):
            if re.search(r"\bfn capture_git_source_subject_excluding\s*\(", line):
                excluding_sites.append(f"{rel}:{i}")
    excluding_files = {site.rsplit(":", 1)[0] for site in excluding_sites}
    if excluding_files != {"crates/egggit/src/subject.rs"} or len(excluding_sites) != 1:
        fail(
            "capture_git_source_subject_excluding must be defined exactly once in "
            f"crates/egggit/src/subject.rs; found: {excluding_sites}"
        )

    # 1b. Callers of the capture entry points are confined to the governed
    # owners: the application-level v2 helper, the M002 assessment facade
    # (current-subject reads only), the M003 repository-binding identity
    # proof (exclusion form only), plus the crate re-export and tests.
    # The scheduler boundary must go through the v2 helper (rule 1c below),
    # never raw capture. Capture ownership is never widened to a new caller
    # without adding that owner here explicitly.
    allowed_caller_prefixes = (
        "crates/egggit/src/",
        "tests/",
    )
    # Files allowed to call the plain capture form, because they read the
    # *current* subject for a bounded assessment/identity decision and never
    # persist provenance.
    allowed_plain_capture_files = (
        "src/work_plan_eggplan.rs",
        "src/execution_subject_capture.rs",
    )
    # Files allowed to call the exclusion form only.
    allowed_excluding_capture_files = (
        "src/work_plan_repository_binding.rs",
    )
    for path in list(ROOT.joinpath("crates").rglob("*.rs")) + list(
        ROOT.joinpath("src").rglob("*.rs")
    ):
        rel = str(path.relative_to(ROOT))
        if rel.startswith(allowed_caller_prefixes) or "/tests/" in rel:
            continue
        for i, line in code_lines(rel):
            if "capture_git_source_subject" not in line:
                continue
            if rel in allowed_excluding_capture_files:
                if "capture_git_source_subject_excluding" not in line:
                    fail(
                        f"{rel}:{i}: the binding module may only call the approved "
                        "exclusion capture form"
                    )
                continue
            if rel in allowed_plain_capture_files:
                continue
            fail(f"{rel}:{i}: subject capture outside the governed capture owners")

    # 1c. All authoritative attempt-start/seal capture goes through the
    # approved v2 helper. The scheduler boundary must call
    # `capture_attempt_revision` and must never construct
    # `ExecutionSubjectRevision` literals or call raw capture directly.
    for rel in ("src/scheduler/scheduler.rs", "src/scheduler/executor.rs"):
        text = read(rel)
        if "capture_attempt_revision" not in text:
            fail(f"{rel}: authoritative capture must go through capture_attempt_revision")
        for i, line in code_lines(rel):
            if "capture_git_source_subject" in line:
                fail(f"{rel}:{i}: scheduler capture must go through the v2 helper")
            if re.search(r"ExecutionSubjectRevision\s*\{", line):
                fail(
                    f"{rel}:{i}: scheduler must not construct "
                    "ExecutionSubjectRevision literals (use the v2 helper)"
                )

    # 1d. Raw Eggplan subject capture is confined to the v2 helper (attempt
    # provenance) and the binding module (identity proof, assessment,
    # closure). Tools, the arbiter, and the scheduler never touch it. The
    # C001 fingerprint entry point has the same single-owner confinement as
    # `subject_source()`.
    for path in list(ROOT.joinpath("src").rglob("*.rs")):
        rel = str(path.relative_to(ROOT))
        if rel in (
            "src/execution_subject_capture.rs",
            "src/work_plan_repository_binding.rs",
        ) or "/tests/" in rel:
            continue
        for i, line in code_lines(rel):
            if "subject_source()" in line:
                fail(f"{rel}:{i}: raw Eggplan subject capture outside the governed owners")
            if "capture_git_subject_fingerprint" in line:
                fail(
                    f"{rel}:{i}: raw Eggplan fingerprint capture outside the "
                    "governed owners"
                )

    # 2. The evidence resolvers never capture and never read live state.
    evidence = read("src/work_plan_evidence.rs")
    for pattern, label in [
        (r"egggit", "egggit use"),
        (r"capture_git_source_subject", "subject capture call"),
        (
            r"seal_materialized_source_subject|set_attempt_source_subject_started|seal_attempt_source_subject",
            "provenance write",
        ),
        (r"Command::new", "process spawn"),
        (r"current_dir", "process-global cwd read"),
    ]:
        for i, line in enumerate(evidence.splitlines(), 1):
            stripped = line.strip()
            if stripped.startswith("//"):
                continue
            if re.search(pattern, line.split("//")[0]):
                fail(f"src/work_plan_evidence.rs:{i}: forbidden {label} in resolver")

    # 2b. AgentRun links resolve through the durable `run_id` key.
    for i, line in enumerate(evidence.splitlines(), 1):
        stripped = line.strip()
        if stripped.startswith("//"):
            continue
        code = line.split("//")[0]
        if "FROM agent_run" in code and "run_id" not in code:
            fail(
                f"src/work_plan_evidence.rs:{i}: agent_run lookup must key on run_id "
                "(C002 corrective)"
            )

    # 3. No new raw git subprocess owner. The governed seam is
    # crates/egggit/src/process.rs; pre-existing typed owners predate M001.
    preexisting_git_owners = {
        "src/git_service.rs",
        "src/git_mutations.rs",
        "src/git_network_ops.rs",
        "src/git_recovery.rs",
        "src/tool/review.rs",
    }
    for path in list(ROOT.joinpath("src").rglob("*.rs")) + list(
        ROOT.joinpath("crates").rglob("*.rs")
    ):
        rel = str(path.relative_to(ROOT))
        if (
            rel == "crates/egggit/src/process.rs"
            or rel in preexisting_git_owners
            or rel.startswith("tests/")
            or "/tests/" in rel
        ):
            continue
        for i, line in code_lines(rel):
            if re.search(r"(?:Command::new|StdCommand::new)\(\s*\"git\"\s*\)", line):
                if in_test_module(path, i):
                    continue
                fail(f"{rel}:{i}: new raw git subprocess owner")

    # 4. Provenance authority is JobAttempt, never JobRecord or labels.
    jobs_mod = read("crates/codegg-core/src/jobs/mod.rs")
    if "pub source_subject" not in jobs_mod:
        fail("JobAttempt must carry the source_subject provenance field")
    record_section = jobs_mod.split("pub struct JobRecord")[1].split("pub struct JobAttempt")[0]
    if "source_subject" in record_section:
        fail("JobRecord must not carry source-subject provenance (attempt-scoped authority)")
    for path in list(ROOT.joinpath("src").rglob("*.rs")) + list(
        ROOT.joinpath("crates").rglob("*.rs")
    ):
        rel = str(path.relative_to(ROOT))
        for i, line in code_lines(rel):
            if re.search(r'"source_subject"\s*,\s*labels|labels.*source_subject', line):
                fail(f"{rel}:{i}: subject provenance must not travel in free-form labels")

    # 5. Migration v67 exists.
    schema = read("crates/codegg-core/src/session/schema.rs")
    if "async fn migrate_v67" not in schema:
        fail("migrate_v67 missing in crates/codegg-core/src/session/schema.rs")
    if "source_subject_json" not in schema:
        fail("migrate_v67 must add the source_subject_json column")

    # 6. C001 translator and sandwich rules live in the approved binding
    # module.
    binding = read("src/work_plan_repository_binding.rs")
    if "prove_identity_from_captures" not in binding:
        fail(
            "src/work_plan_repository_binding.rs: the E1/C/E2 sandwich core "
            "prove_identity_from_captures is missing"
        )
    if "repository_subject_changed_during_identity_proof" not in binding:
        fail(
            "src/work_plan_repository_binding.rs: the typed "
            "changed-during-proof error is missing"
        )
    # The sandwich captures the Eggplan side twice through the qualified C001
    # fingerprint contract: one helper definition plus the E1 and E2 calls.
    if binding.count("eggplan_subject_fingerprint(") < 3:
        fail(
            "src/work_plan_repository_binding.rs: the identity proof must "
            "capture the Eggplan-compatible fingerprint twice (E1/C/E2 sandwich)"
        )
    if "capture_git_subject_fingerprint" not in binding:
        fail(
            "src/work_plan_repository_binding.rs: the identity proof must go "
            "through eggplan_repo::capture_git_subject_fingerprint"
        )
    if "legacy_dirty_subject_missing_eggplan_digest" not in binding:
        fail(
            "src/work_plan_repository_binding.rs: the legacy-dirty "
            "fail-closed error is missing"
        )
    # The bound translator must read the persisted Eggplan-compatible
    # digest, never the native digest, as the bound Eggplan digest.
    translator = binding.split("pub fn translate_historical_subject", 1)
    if len(translator) != 2:
        fail("src/work_plan_repository_binding.rs: translate_historical_subject is missing")
    else:
        body = translator[1].split("\n// ──", 1)[0]
        body_code = "\n".join(
            line.split("//")[0]
            for line in body.splitlines()
            if not line.strip().startswith("//")
        )
        if "eggplan_dirty_digest" not in body_code:
            fail(
                "translate_historical_subject: bound dirty translation must read "
                "eggplan_dirty_digest"
            )
        if ".dirty_digest" in body_code:
            fail(
                "translate_historical_subject: the native dirty_digest must never "
                "feed a bound Eggplan subject"
            )

    # 6b. No current-worktree historical backfill helper exists anywhere.
    for path in list(ROOT.joinpath("src").rglob("*.rs")) + list(
        ROOT.joinpath("crates").rglob("*.rs")
    ):
        rel = str(path.relative_to(ROOT))
        for i, line in code_lines(rel):
            if re.search(r"fn\s+\w*backfill\w*\s*\(", line) and not in_test_module(path, i):
                fail(f"{rel}:{i}: no historical backfill helper may exist")

    # 6c. codegg-core stays free of every Eggplan crate dependency.
    core_manifest = read("crates/codegg-core/Cargo.toml")
    if re.search(r"^\s*eggplan-", core_manifest, re.MULTILINE):
        fail("crates/codegg-core/Cargo.toml: codegg-core must not depend on Eggplan crates")

    if FAILURES:
        print("execution-subject ownership guard FAILED:")
        for failure in FAILURES:
            print(f"  - {failure}")
        return 1
    print("execution-subject ownership guard ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
