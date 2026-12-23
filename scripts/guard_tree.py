"""A read-only mirror of the repository for guard self-tests.

A self-test injects a defect and proves the guard rejects it. Injecting into
the developer's checkout is not acceptable, so the guard mirrors the tree
first and mutates the mirror.

The mirror is the content Git would ship: tracked files plus untracked
files that are not ignored. A new file an author has not committed yet is
therefore present, while build output, caches and receipt scratch space are
not. That residue is what made these self-tests cost minutes of disk: on a
working tree it is an order of magnitude larger than the source, and none
of it is what the guard asserts on.
"""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

# Fallback for a tree with no Git metadata (an exported tarball): the same
# exclusions the guards used before the mirror became tracked-content-only.
_FALLBACK_IGNORE = ("target", ".git", "node_modules", "__pycache__")


def _tracked_paths(root: Path) -> list[str] | None:
    try:
        completed = subprocess.run(
            [
                "git", "-C", str(root),
                "ls-files", "-z", "--cached", "--others", "--exclude-standard",
            ],
            capture_output=True,
            check=True,
        )
    except (OSError, subprocess.CalledProcessError):
        return None
    return [
        entry.decode("utf-8", "surrogateescape")
        for entry in completed.stdout.split(bytes([0]))
        if entry
    ]


def mirror(destination: Path, root: Path = REPO_ROOT) -> None:
    """Populate ``destination`` with the tracked content of ``root``."""
    tracked = _tracked_paths(root)
    if tracked is None:
        shutil.copytree(
            root,
            destination,
            symlinks=True,
            ignore=shutil.ignore_patterns(*_FALLBACK_IGNORE),
        )
        return
    destination.mkdir(parents=True, exist_ok=True)
    for relative in tracked:
        source = root / relative
        if not source.is_file():
            continue
        target = destination / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
