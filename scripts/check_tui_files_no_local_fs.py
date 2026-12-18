#!/usr/bin/env python3
"""Static guard: the TUI files panel never mutates the local filesystem.

ADR-0101 (`plans/adrs/ADR-0101-daemon-owned-workspace-file-mutations.md`)
makes the daemon the only owner of workspace file mutations. The files panel
— the `/files` box, its docked panel and the `Ctrl+T` tree — reads listings
from the daemon and sends every create, rename and later copy/delete as a
`CoreRequest::WorkspaceFileMutation`. An older daemon answers `Unsupported`
and the panel reports the refusal; it never falls back to a local call.

A fallback would be silent: the mutation would succeed on the TUI host, bypass
the daemon's workspace resolution, containment, writer fence, authorization and
audit, and only appear on the next listing refresh. This guard makes the
absence of that fallback checkable in the files-panel modules.

## What this guard reads

The files-panel modules listed in `SCANNED_FILES`. Rust is read through
`scripts/rust_test_scan.py`, never with a bare regex: comments and string
literals are blanked first, and `#[cfg(test)]`-governed modules are blanked,
so a test creating a temporary directory is not a production mutation call and
a doc comment naming `std::fs::rename` is not a call either.

## What counts as a violation

- **Rule 1 — a production local filesystem mutation call.** `std::fs` /
  `tokio::fs` calls that create, rename, remove, copy, link or write, plus
  `File::create*` / `File::options`, `OpenOptions` (a builder that can open
  a writable handle) and `DirBuilder` (a builder that can create a
  directory). Read-only calls such as `std::fs::symlink_metadata` are not
  mutations and are allowed.
- **Rule 2 — a scanned module is missing.** A guard that found nothing
  because it read a missing file reports success and means nothing.

## Non-vacuity

`--self-test` builds a synthetic tree with a clean read-only files panel,
proves it passes, then injects a mutation into every scanned module and each
forbidden API shape and proves the guard rejects it. It also proves a
`#[cfg(test)]` fixture and a comment or literal naming `std::fs::write` are
not findings.

Usage::

    python3 scripts/check_tui_files_no_local_fs.py
    python3 scripts/check_tui_files_no_local_fs.py --self-test
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rust_test_scan as rts  # noqa: E402

REPO_ROOT = rts.REPO_ROOT

# The files-panel modules: the tree model, the shared state, the shared key and
# request handler, the tree pane and the `/files` dialog.
SCANNED_FILES = (
    "crates/codegg-tui/src/file_tree.rs",
    "crates/codegg-tui/src/app/state/file_tree.rs",
    "crates/codegg-tui/src/commands/file_tree.rs",
    "crates/codegg-tui/src/components/file_tree.rs",
    "crates/codegg-tui/src/components/dialogs/files.rs",
)

# A mutation call through an `fs` module (`std::fs`, `tokio::fs`,
# `std::os::unix::fs`, an imported `fs` alias) or a `File` constructor.
FS_MUTATION_RE = re.compile(
    r"\b(?:fs|File)\s*::\s*"
    r"(?P<name>create_dir|create_dir_all|rename|remove_file|remove_dir|"
    r"remove_dir_all|copy|write|hard_link|soft_link|symlink|symlink_file|"
    r"symlink_dir|create|create_new|options|set_permissions|set_times)\s*\("
)

# An options builder that can open a writable local handle.
OPEN_OPTIONS_RE = re.compile(r"\bOpenOptions\b")

# A builder that can create a local directory.
DIR_BUILDER_RE = re.compile(r"\bDirBuilder\b")


class GuardError(Exception):
    """The scanned tree does not have the shape the guard reads."""


def production_surface(text: str) -> str:
    """`text` with comments, literals and `#[cfg(test)]` items blanked.

    Both passes preserve length and newline count, so a match offset still
    reports the source line it came from.
    """
    scan = rts.scan_source(text)
    return rts.production_mask(scan.mask())


def text_findings(text: str, rel: str) -> list[str]:
    """Rule 1 over one source text."""
    surface = production_surface(text)
    found: list[tuple[int, str]] = []
    for match in FS_MUTATION_RE.finditer(surface):
        line = surface.count("\n", 0, match.start()) + 1
        found.append(
            (
                match.start(),
                f"{rel}:{line}: `{match.group('name')}` mutates the local filesystem "
                "from a files-panel module; send the workspace file mutation to the "
                "daemon instead (ADR-0101)",
            )
        )
    for match in OPEN_OPTIONS_RE.finditer(surface):
        line = surface.count("\n", 0, match.start()) + 1
        found.append(
            (
                match.start(),
                f"{rel}:{line}: `OpenOptions` constructs a local file handle in a "
                "files-panel module; every workspace file write belongs to the "
                "daemon (ADR-0101)",
            )
        )
    for match in DIR_BUILDER_RE.finditer(surface):
        line = surface.count("\n", 0, match.start()) + 1
        found.append(
            (
                match.start(),
                f"{rel}:{line}: `DirBuilder` creates a local directory in a "
                "files-panel module; every workspace directory mutation belongs "
                "to the daemon (ADR-0101)",
            )
        )
    found.sort()
    return [message for _, message in found]


def repo_findings(root: Path = REPO_ROOT) -> list[str]:
    """Every scanned module, in source order."""
    findings: list[str] = []
    for rel in SCANNED_FILES:
        path = root / rel
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as error:
            raise GuardError(f"cannot read {rel}: {error}") from error
        findings.extend(text_findings(text, rel))
    return findings


# ── The self-test ───────────────────────────────────────────────────────────

CLEAN_MODULE = """use std::path::Path;

pub fn probe(root: &Path) -> bool {
    std::fs::symlink_metadata(root).is_ok()
}
"""

TEST_ONLY_MODULE = """pub fn probe() {}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_a_fixture() {
        std::fs::create_dir_all("tmp").unwrap();
        std::fs::write("tmp/a", b"x").unwrap();
        let _ = std::fs::OpenOptions::new().write(true).open("tmp/a");
    }
}
"""

COMMENT_AND_LITERAL_MODULE = """// std::fs::remove_dir_all(path) is what this guard forbids.
pub const NOTE: &str = "std::fs::rename(a, b)";

pub fn probe() {}
"""

FORBIDDEN_SNIPPETS = (
    "pub fn f(p: &Path) { let _ = std::fs::create_dir(p); }",
    "pub fn f(p: &Path) { let _ = std::fs::create_dir_all(p); }",
    "pub fn f(a: &Path, b: &Path) { let _ = std::fs::rename(a, b); }",
    "pub fn f(p: &Path) { let _ = std::fs::remove_file(p); }",
    "pub fn f(p: &Path) { let _ = std::fs::remove_dir(p); }",
    "pub fn f(p: &Path) { let _ = std::fs::remove_dir_all(p); }",
    "pub fn f(a: &Path, b: &Path) { let _ = std::fs::copy(a, b); }",
    'pub fn f(p: &Path) { let _ = std::fs::write(p, b"x"); }',
    "pub fn f(p: &Path) { let _ = std::fs::File::create(p); }",
    "pub fn f(p: &Path) { let _ = std::fs::File::options().write(true).open(p); }",
    "pub fn f(p: &Path) { let _ = std::fs::OpenOptions::new().write(true).create(true).open(p); }",
    "pub fn f(p: &Path) { let _ = std::fs::DirBuilder::new().create(p); }",
    "pub async fn f(p: &Path) { let _ = tokio::fs::create_dir_all(p).await; }",
    "pub fn f(a: &Path, b: &Path) { let _ = std::os::unix::fs::symlink(a, b); }",
    "pub fn f(a: &Path, b: &Path) { let _ = std::fs::hard_link(a, b); }",
    "use std::fs;\npub fn f(p: &Path) { let _ = fs::remove_file(p); }",
)


def run_self_test() -> int:
    failures: list[str] = []
    with tempfile.TemporaryDirectory(prefix="tui-files-no-local-fs-") as temporary:
        root = Path(temporary)
        for rel in SCANNED_FILES:
            path = root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(CLEAN_MODULE, encoding="utf-8")
        if repo_findings(root):
            failures.append("clean fixture")
            print("FAIL: the clean read-only files panel reported findings")
        else:
            print("ok: a read-only files panel passes")

        for rel in SCANNED_FILES:
            path = root / rel
            path.write_text(
                CLEAN_MODULE
                + '\npub fn inject(p: &Path) { let _ = std::fs::write(p, b"x"); }\n',
                encoding="utf-8",
            )
            found = repo_findings(root)
            if any(finding.startswith(f"{rel}:") for finding in found):
                print(f"ok: an injected mutation in {rel} is rejected")
            else:
                failures.append(f"injected mutation in {rel}")
                print(f"FAIL: an injected mutation in {rel} was accepted")
            path.write_text(CLEAN_MODULE, encoding="utf-8")

        (root / SCANNED_FILES[0]).unlink()
        try:
            repo_findings(root)
        except GuardError:
            print("ok: a missing scanned module is refused")
        else:
            failures.append("missing scanned module")
            print("FAIL: a missing scanned module was accepted")

    for label, source, expected in (
        ("a `#[cfg(test)]` fixture", TEST_ONLY_MODULE, False),
        ("a comment and a literal naming mutations", COMMENT_AND_LITERAL_MODULE, False),
        ("a read-only metadata probe", CLEAN_MODULE, False),
        (
            "a production mutation",
            "pub fn f(p: &Path) { let _ = std::fs::remove_dir_all(p); }",
            True,
        ),
    ):
        found = bool(text_findings(source, "fixture.rs"))
        if found == expected:
            print(f"ok: {label} {'is rejected' if expected else 'is accepted'}")
        else:
            failures.append(label)
            print(f"FAIL: {label} expected {'rejection' if expected else 'acceptance'}")

    for index, snippet in enumerate(FORBIDDEN_SNIPPETS, start=1):
        if text_findings(snippet, "fixture.rs"):
            print(f"ok: forbidden shape #{index} is rejected")
        else:
            failures.append(f"forbidden shape #{index}")
            print(f"FAIL: forbidden shape #{index} was accepted: {snippet}")

    if failures:
        print(
            f"check_tui_files_no_local_fs --self-test: {len(failures)} failing",
            file=sys.stderr,
        )
        return 1
    print("check_tui_files_no_local_fs --self-test passed")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="run the synthetic cases instead of checking the tree",
    )
    args = parser.parse_args(argv)
    if args.self_test:
        return run_self_test()
    try:
        findings = repo_findings()
    except GuardError as error:
        print(f"check_tui_files_no_local_fs: {error}", file=sys.stderr)
        return 2
    if findings:
        for finding in findings:
            print(f"check_tui_files_no_local_fs: {finding}", file=sys.stderr)
        print(
            f"check_tui_files_no_local_fs: {len(findings)} violation(s)",
            file=sys.stderr,
        )
        return 1
    print(
        "check_tui_files_no_local_fs: the files-panel modules contain no "
        "local filesystem mutation call"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
