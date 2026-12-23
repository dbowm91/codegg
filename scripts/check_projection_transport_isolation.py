#!/usr/bin/env python3
"""Guard projection-private transport delivery against raw-broadcast drift."""

import contextlib
import io
import shutil
import tempfile
from pathlib import Path
import re
import sys


ROOT = Path(__file__).resolve().parent.parent
TRANSPORT_FILES = (
    ROOT / "src/server/ws.rs",
    ROOT / "src/core/transport/daemon_socket.rs",
)


# --- Self-test --------------------------------------------------------------

# The guard's root-anchored paths. TRANSPORT_FILES is a list, and _run_at
# resolves each form, so a path added to the detector is covered by pointing
# this table at it.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "TRANSPORT_FILES": [
        "src/server/ws.rs",
        "src/core/transport/daemon_socket.rs",
    ],
}

_CLEAN_RESULT = "OK: projection-private events have owned receiver and identity guards."


def _resolve(root: Path, spec):
    if spec == "":
        return root
    if isinstance(spec, (list, tuple)):
        return type(spec)(root / rel for rel in spec)
    return root / spec


def _run_at(root: Path) -> tuple[int, str]:
    """Run the guard's own main() against root, with its output captured."""
    saved = {name: globals()[name] for name in _SELF_TEST_PATHS}
    saved_argv = sys.argv
    buffer = io.StringIO()
    try:
        for name, spec in _SELF_TEST_PATHS.items():
            globals()[name] = _resolve(root, spec)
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
    """A copy of every transport file the guard reads, under a temp directory."""
    tree = base / "tree"
    for rel in _SELF_TEST_PATHS["TRANSPORT_FILES"]:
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

    def unchanged(tree: Path) -> None:
        return None

    def converter_accepts_projection(tree: Path) -> None:
        # The converter is the one place a projection frame must be dropped:
        # forwarding it as a TUI message would leak a private stream onto the
        # raw channel.
        edit(
            tree,
            "src/server/ws.rs",
            lambda text: text.replace(
                "ProjectionStreamEvent { .. } => None",
                "ProjectionStreamEvent { .. } => forwarded",
                1,
            ),
        )

    def control_frame_queued_optimistically(tree: Path) -> None:
        def mutate(text: str) -> str:
            # The control frames are struct variants: ProjectionSnapshot,
            # ProjectionReplay, ProjectionResync. A rule written for the real
            # spelling is proved against the real spelling.
            return (
                text
                + "\nfn injected() { queue_tui(bus_tx, &TuiMessage::ProjectionSnapshot { s }); }\n"
            )

        edit(tree, "src/server/ws.rs", mutate)

    def identity_from_subscription_id(tree: Path) -> None:
        def mutate(text: str) -> str:
            return text + "\nfn injected() { let _ = ProjectionStreamId::new(subscription_id); }\n"

        edit(tree, "src/server/ws.rs", mutate)

    def unbounded_socket_delivery(tree: Path) -> None:
        edit(
            tree,
            "src/core/transport/daemon_socket.rs",
            lambda text: text.replace("bounded_critical_delivery", "phased_delivery"),
        )

    def raw_subscription_without_filter(tree: Path) -> None:
        def mutate(text: str) -> str:
            stripped = text.replace("ProjectionStreamEvent { .. }", "ProjectionStreamEvent")
            return stripped + "\nfn injected() { daemon.subscribe(); }\n"

        edit(tree, "src/core/transport/daemon_socket.rs", mutate)

    # The clean fixture must be accepted.
    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    # The four rules this guard exists for.
    case(
        "converter forwards a projection frame",
        converter_accepts_projection,
        1,
        "convert_core_event_to_tui must reject ProjectionStreamEvent",
    )
    case(
        "control frame on the optimistic path",
        control_frame_queued_optimistically,
        1,
        "projection control frames must use the awaited critical path",
    )
    case(
        "stream identity from a subscription id",
        identity_from_subscription_id,
        1,
        "stream identity must come from the persisted descriptor",
    )
    case(
        "Unix socket delivery is not bounded",
        unbounded_socket_delivery,
        1,
        "Unix-socket control delivery is not bounded/acknowledged",
    )
    case(
        "raw subscription without projection filtering",
        raw_subscription_without_filter,
        1,
        "raw daemon subscription lacks projection filtering",
    )

    # Anti-vacuity: the guard reads a fixed list, so a relocated or emptied file
    # is the defect class. Both entries must exist and carry content.
    for rel in _SELF_TEST_PATHS["TRANSPORT_FILES"]:
        source = real_root / rel
        if not source.is_file():
            failures.append(f"anti-vacuity: the guard reads a file that does not exist: {rel}")
        elif source.stat().st_size == 0:
            failures.append(f"anti-vacuity: the guard reads an empty file: {rel}")

    if failures:
        for failure in failures:
            print(f"projection-transport-isolation self-test failed: {failure}")
        return 1
    print("projection-transport-isolation self-test ok (6 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    failures: list[str] = []
    for path in TRANSPORT_FILES:
        content = path.read_text()
        label = path.relative_to(ROOT)

        if "daemon.subscribe()" in content and "ProjectionStreamEvent { .. }" not in content:
            failures.append(f"{label}: raw daemon subscription lacks projection filtering")

        if path.name == "ws.rs":
            converter = re.search(
                r"fn convert_core_event_to_tui[\s\S]*?\n}\n", content
            )
            if converter is None or "ProjectionStreamEvent { .. } => None" not in converter.group(0):
                failures.append(
                    f"{label}: convert_core_event_to_tui must reject ProjectionStreamEvent"
                )

        for pattern in (
            r"ProjectionStreamId\s*\(\s*[^)]*subscription",
            r"ProjectionStreamId::new\([^)]*subscription",
            r"ProjectionStreamId::new\([^)]*sub_id",
        ):
            if re.search(pattern, content, re.IGNORECASE):
                failures.append(
                    f"{label}: stream identity must come from the persisted descriptor, not a subscription id"
                )
                break

        if path.name == "ws.rs":
            if "async fn critical_send" not in content:
                failures.append(f"{label}: critical projection delivery helper is missing")
            if re.search(
                r"queue_tui\(\s*bus_tx\s*,\s*&TuiMessage::Projection(?:Snapshot|Replay|Resync)",
                content,
            ):
                failures.append(
                    f"{label}: projection control frames must use the awaited critical path"
                )
            if "projection_response_id(response)" in content and re.search(
                r"try_send[\s\S]{0,500}mark_live", content
            ):
                failures.append(
                    f"{label}: projection activation is structurally coupled to a failed try_send path"
                )

        if path.name == "daemon_socket.rs" and "bounded_critical_delivery" not in content:
            failures.append(f"{label}: Unix-socket control delivery is not bounded/acknowledged")

    if failures:
        for failure in failures:
            print(f"ERROR: {failure}")
        return 1

    print("OK: projection-private events have owned receiver and identity guards.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
