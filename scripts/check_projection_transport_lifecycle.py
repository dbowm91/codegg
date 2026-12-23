#!/usr/bin/env python3
"""Guard connection-owned projection transport lifecycle invariants.

Covers M008 (transport ownership, joined teardown, stale-route rejection),
M009 (real adapter lifecycle, queue saturation, peer disconnect, interrupted
replay, churn, two-client continuity, conditional closure record),
M010 (mechanism-faithful transport verification: observer-driven queue
saturation, panic-classification matrix, raw-source first-exit via
cancellation token, writer-barrier snapshot/replay interruption, Unix
peer-close/write/flush races, interrupted replay retry, fresh identity
proof, and final closure record), and
M011 (evidence correctness and mechanism verification closure:
operation-correlated /core and /tui full-queue timeout, six-case
production-teardown matrix, per-connection probe ownership, raw-source
cancellation for both adapters, real Unix peer/write races with
fresh-unrelated-client convergence, repeated Unix race/churn baselines,
complete rollback/non-interference harness).
"""

import contextlib
import io
import shutil
import tempfile
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import rust_test_scan  # noqa: E402  (path is set above)

# A `cfg` predicate that mentions `test`. Kept as this guard's own predicate:
# the transport modules gate their tests with `#[cfg(all(test, unix))]`, and
# the shared production view's narrow default deliberately leaves a compound
# predicate alone.
_TEST_MOD_GATE = re.compile(r"cfg\([^\]]*\btest\b[^\]]*\)")


def _read(path: Path) -> str:
    return path.read_text() if path.exists() else ""


def _is_test_gate(inner: str) -> bool:
    """True when an attribute's inner text is a `cfg` naming `test`."""
    return _TEST_MOD_GATE.fullmatch(inner.strip()) is not None


def _strip_test_modules(source: str) -> str:
    """Blank the test-gated `mod` blocks, keeping every line in place.

    Modules gate their tests with any cfg predicate that mentions `test`,
    not only the bare `#[cfg(test)]` — for example
    `#[cfg(all(test, unix))]` for a Unix-only test module. Splitting on the
    literal `#[cfg(test)]` alone silently returns the whole file when a
    module uses a compound predicate, so test-only call sites get scanned as
    production and trip guards that are correctly satisfied in real code.

    The *structure* is `rust_test_scan`'s: the module's extent is matched
    over the scanner's literal-aware mask, so a brace spelled in a fixture
    string cannot end a module early. The predicate stays this guard's own,
    passed as `is_gate`, because the shared default is the narrow
    `cfg(test)` rule.

    Truncating at the first gate -- what this replaced -- returned only the
    file's prefix, so every item below a mid-file test module was invisible.
    On this tree the truncation dropped 16,683 characters of
    `src/core/transport/daemon_socket.rs`; all of it is test-only under this
    guard's own predicate, so no violation was missed, but a production item
    added below the first test module would have been.
    """
    return rust_test_scan.production_mask(source, is_gate=_is_test_gate)


# --- Self-test --------------------------------------------------------------

# Every path this guard reads is derived from ROOT, and a missing file reads as
# an empty string, so pointing ROOT at a fixture that holds exactly the files
# below is the whole injection surface.
_SELF_TEST_PATHS = {
    "ROOT": "",
}

_SELF_TEST_SOURCES = (
    "src/core/transport/daemon_socket.rs",
    "src/server/ws.rs",
    "src/core/transport/projection.rs",
    "src/server/state.rs",
    "tests/server_feature/projection_transport_real.inc",
    "crates/codegg-tui/src/daemon_socket_integration_tests.rs",
    "plans/closure/session-projections/008-status.md",
    "plans/closure/session-projections/009-status.md",
    "plans/closure/session-projections/010-status.md",
    "plans/closure/session-projections/011-status.md",
)

_CLEAN_RESULT = "OK: projection transport lifecycle ownership"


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

    def insert_in_body(text: str, marker: str, inserted: str) -> str:
        start = text.find(marker)
        if start == -1:
            raise AssertionError(f"self-test could not locate {marker!r}")
        brace = text.find("{", start)
        if brace == -1:
            raise AssertionError(f"self-test could not find the body of {marker!r}")
        return text[: brace + 1] + inserted + text[brace + 1 :]

    def unchanged(tree: Path) -> None:
        return None

    def task_owner_removed(tree: Path) -> None:
        edit(
            tree,
            "src/server/ws.rs",
            lambda text: text.replace("struct ConnectionTaskSet", "struct TaskBag"),
        )

    def unbounded_channel(tree: Path) -> None:
        edit(
            tree,
            "src/server/ws.rs",
            lambda text: text
            + "\nfn injected() { let (_tx, _rx) = mpsc::unbounded_channel(); }\n",
        )

    def activation_made_public(tree: Path) -> None:
        edit(
            tree,
            "src/core/transport/projection.rs",
            lambda text: text.replace("fn mark_live(&mut self)", "fn mark_live_public(&mut self)"),
        )

    def unix_fixture_removed(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/daemon_socket_integration_tests.rs",
            lambda text: text.replace(
                "fn socket_f5_repeated_unix_race_convergence_baselines",
                "fn socket_f5_removed",
            ),
        )

    def closure_record_reopened(tree: Path) -> None:
        edit(
            tree,
            "plans/closure/session-projections/010-status.md",
            lambda text: text.replace("Status: closed", "Status: open"),
        )

    def weaker_timeout_assertion(tree: Path) -> None:
        # The M011 rule exists because any_timeout() passes when an unrelated
        # operation timed out; the operation-correlated record is the evidence.
        edit(
            tree,
            "tests/server_feature/projection_transport_real.inc",
            lambda text: insert_in_body(
                text,
                "fn real_core_full_queue_operation_correlated_timeout",
                "\n    let _weaker = any_timeout();",
            ),
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case(
        "connection task owner removed",
        task_owner_removed,
        1,
        "WebSocket connection tasks lack a shared owner",
    )
    case(
        "unbounded outbound channel",
        unbounded_channel,
        1,
        "unbounded outbound channel is forbidden",
    )
    case(
        "activation transition made public",
        activation_made_public,
        1,
        "private activation transition is missing",
    )
    case(
        "Unix convergence fixture removed",
        unix_fixture_removed,
        1,
        "Unix F5 repeated convergence fixture is missing",
    )
    case(
        "closure record reopened",
        closure_record_reopened,
        1,
        "M010 closure record is not strictly closed",
    )
    case(
        "operation-correlated evidence weakened",
        weaker_timeout_assertion,
        1,
        "uses any_timeout() instead of operation-correlated evidence",
    )

    # Anti-vacuity: this guard is a few hundred "needle in text" reads over a
    # fixed file list. A relocated evidence file reads as an empty string and
    # every one of its needles is then reported missing, so the list itself is
    # the contract and is asserted whole.
    for rel in _SELF_TEST_SOURCES:
        source = real_root / rel
        if not source.is_file() or source.stat().st_size == 0:
            failures.append(f"anti-vacuity: a file this guard reads is missing or empty: {rel}")

    if failures:
        for failure in failures:
            print(f"projection-transport-lifecycle self-test failed: {failure}")
        return 1
    print("projection-transport-lifecycle self-test ok (7 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    failures: list[str] = []
    unix = _read(ROOT / "src/core/transport/daemon_socket.rs")
    ws = _read(ROOT / "src/server/ws.rs")
    projection = _read(ROOT / "src/core/transport/projection.rs")
    real_tests = _read(ROOT / "tests/server_feature/projection_transport_real.inc")
    closure_008 = _read(ROOT / "plans/closure/session-projections/008-status.md")
    closure_009 = _read(ROOT / "plans/closure/session-projections/009-status.md")
    unix_production = _strip_test_modules(unix)

    # ── M008: Unix transport ownership ──────────────────────────────────
    required_unix = (
        ("JoinSet", "Unix connection tasks must be owned by a JoinSet"),
        ("let raw_forwarder = tokio::spawn", "raw forwarder handle is not retained"),
        ("raw_forwarder.await", "raw forwarder is not joined during teardown"),
        ("forward_events(\n", "raw forwarder call is missing"),
        ("cancellation.cancelled()", "raw forwarder lacks cancellation handling"),
        ("DuringWriterWrite", "Unix writer lifecycle seam is not exercised"),
    )
    for needle, message in required_unix:
        if needle not in unix_production:
            failures.append(f"daemon_socket.rs: {message}")

    if re.search(r"tokio::spawn\(forward_events", unix_production):
        failures.append("daemon_socket.rs: raw forwarder is spawned without an owned handle")

    # ── M008: WebSocket transport ownership ─────────────────────────────
    required_ws = (
        ("struct ConnectionTaskSet", "WebSocket connection tasks lack a shared owner"),
        (
            "join_after_first_exit",
            "WebSocket connection tasks do not use joined teardown",
        ),
        ("cancellation.cancel();", "connection cancellation is not required before joins"),
        ("let result = handle.await;", "retained WebSocket task handles are not awaited"),
        ("OutboundRoute::Raw { generation", "raw outbound items lack a route generation"),
        ("async fn deliver_tui_outbound", "writer-side raw delivery check is missing"),
        ("raw_route_generation != generation", "stale raw generation is not rejected at write time"),
        ("queue_raw_json", "raw event queue does not preserve routing generation"),
        ("ProjectionLifecycleBoundary::BeforeControlEnqueue", "TUI lifecycle seam is not wired"),
    )
    for needle, message in required_ws:
        if needle not in ws:
            failures.append(f"ws.rs: {message}")

    # ── M008: joined teardown in upgrade functions ──────────────────────
    def function_body(name: str) -> str:
        marker = f"async fn {name}"
        start = ws.find(marker)
        if start == -1:
            return ""
        brace = ws.find("{", start)
        depth = 0
        for index in range(brace, len(ws)):
            if ws[index] == "{":
                depth += 1
            elif ws[index] == "}":
                depth -= 1
                if depth == 0:
                    return ws[start : index + 1]
        return ws[start:]

    for adapter in ("upgrade_core_ws", "upgrade_tui"):
        body = function_body(adapter)
        if ".abort()" in body:
            failures.append(f"ws.rs: {adapter} contains abort-only sibling cleanup")
        if (
            not any(
                constructor in body
                for constructor in (
                    "ConnectionTaskSet::new",
                    "ConnectionTaskSet::with_probe",
                    "ConnectionTaskSet::with_tui",
                    "ConnectionTaskSet::with_tui_probe",
                )
            )
            or "join_after_first_exit" not in body
        ):
            failures.append(f"ws.rs: {adapter} does not use joined connection-task teardown")

    # ── M008: unbounded channel guard + projection privacy ──────────────
    if re.search(r"(?:tokio::sync::)?mpsc::unbounded_channel", ws):
        failures.append("ws.rs: unbounded outbound channel is forbidden")
    if re.search(r"pub\s+fn\s+mark_live", projection):
        failures.append("projection.rs: mark_live must remain private to the activation helper")
    if "fn mark_live(&mut self)" not in projection:
        failures.append("projection.rs: private activation transition is missing")
    if "activate_after_delivery" not in projection:
        failures.append("projection.rs: approved activation helper is missing")

    # ── M008: 008-status.md closure record ──────────────────────────────
    # M008 is now conditionally closed; strict closure deferred to M009.
    required_closure_008 = (
        ("Status: conditionally closed", "M008 closure record is not conditionally closed"),
        ("6975050af530eb5bd7a640c1f7ac9a31859dfda3", "M008 implementation commit is missing"),
        ("ea6e38d5182f42ae70c5f379415dd8ee1eb470e2", "M008 closure commit is missing"),
        ("009-status.md", "M008 closure record does not reference M009 status"),
    )
    for needle, message in required_closure_008:
        if needle not in closure_008:
            failures.append(f"008-status.md: {message}")

    # ── M009 check 1: shared joined task ownership ──────────────────────
    # ConnectionTaskSet exists in ws.rs and is used in both upgrade functions
    # (already checked above via function_body loop).  Additionally verify
    # the struct exists and upgrade_core_ws / upgrade_tui both instantiate it.
    if "struct ConnectionTaskSet" not in ws:
        failures.append("ws.rs: ConnectionTaskSet struct is missing (M009 shared task owner)")
    for adapter in ("upgrade_core_ws", "upgrade_tui"):
        body = function_body(adapter)
        if not any(
            constructor in body
            for constructor in (
                "ConnectionTaskSet::new",
                "ConnectionTaskSet::with_probe",
                "ConnectionTaskSet::with_tui",
                "ConnectionTaskSet::with_tui_probe",
            )
        ):
            failures.append(f"ws.rs: {adapter} does not instantiate ConnectionTaskSet (M009)")

    # ── M009 check 2: three first-exit task-owner cases + TUI mirrors ───
    first_exit_core = (
        "real_core_peer_close_terminates_all_tasks",
        "real_core_writer_failure_terminates_all_tasks",
        "real_core_raw_source_first_exit",
    )
    first_exit_tui = (
        "real_tui_peer_close_terminates_all_tasks",
        "real_tui_writer_failure_terminates_all_tasks",
        "real_tui_raw_source_first_exit",
    )
    for name in first_exit_core + first_exit_tui:
        if f"fn {name}" not in real_tests:
            failures.append(f"projection_transport_real.rs: missing first-exit test '{name}'")

    # ── M009 check 3: real adapter peer-close lifecycle (/core + /tui) ──
    for prefix in ("real_core_peer_close_terminates_all_tasks", "real_tui_peer_close_terminates_all_tasks"):
        if f"fn {prefix}" not in real_tests:
            failures.append(f"projection_transport_real.rs: missing peer-close lifecycle test '{prefix}'")

    # ── M009 check 4: actual queue-saturation test (not just fail_next) ─
    if "queue_saturation" not in real_tests:
        failures.append("projection_transport_real.rs: missing queue_saturation test")
    # Verify the queue saturation test uses a real seam pause, not fail_next(Timeout)
    sat_match = re.search(
        r"fn\s+real_core_queue_saturation.*?\{",
        real_tests,
        re.DOTALL,
    )
    if sat_match:
        # Grab ~120 lines from the match start to inspect the body
        sat_body = real_tests[sat_match.start(): sat_match.start() + 4000]
        if re.search(r"fail_next\(.*[Tt]imeout", sat_body):
            failures.append(
                "projection_transport_real.rs: queue_saturation test uses fail_next(Timeout) "
                "injection instead of a real seam-controlled timeout"
            )
    elif "queue_saturation" in real_tests:
        failures.append("projection_transport_real.rs: could not parse queue_saturation test body")

    # ── M009 check 5: actual peer-disconnect tests (drop(client)) ───────
    # At least two tests must use drop(client) for abrupt disconnect
    peer_drop_tests = re.findall(r"fn\s+(real_\w+)\b.*?", real_tests)
    tests_with_drop = set()
    for m in re.finditer(r"fn\s+(real_\w+)\s*\(", real_tests):
        name = m.group(1)
        body_start = m.end()
        # find the matching closing brace (approximate: next 5000 chars)
        snippet = real_tests[body_start: body_start + 5000]
        if "drop(client" in snippet:
            tests_with_drop.add(name)
    if len(tests_with_drop) < 2:
        failures.append(
            f"projection_transport_real.rs: expected at least 2 tests using drop(client) "
            f"for abrupt peer disconnect, found {len(tests_with_drop)}: {sorted(tests_with_drop)}"
        )

    # ── M009 check 6: interrupted replay cleanup and retry ──────────────
    if "disconnect_during_replay" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing disconnect_during_replay test"
        )

    # ── M009 check 6b: replay mid-delivery interruption ────────────────
    if "disconnect_during_replay_delivery" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing disconnect_during_replay_delivery test"
        )

    # ── M009 check 7: 100-cycle churn ──────────────────────────────────
    if "100_cycle_churn" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing 100_cycle_churn test"
        )

    # ── M009 check 8: two-client continuity (/core + /tui) ──────────────
    if "real_core_two_client_continuity" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing real_core_two_client_continuity test"
        )
    if "real_tui_two_client_continuity" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing real_tui_two_client_continuity test"
        )

    # ── M009 check 8b: cancellation-wins pending setup (/core + /tui) ──
    if "real_core_cancellation_wins_pending_setup" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing real_core_cancellation_wins_pending_setup test"
        )
    if "real_tui_cancellation_wins_pending_setup" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing real_tui_cancellation_wins_pending_setup test"
        )

    # ── M009 check 8c: paused-setup cancellation (/core + /tui) ────────
    if "real_core_paused_snapshot_setup_cancellation" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing real_core_paused_snapshot_setup_cancellation test"
        )
    if "real_tui_paused_snapshot_setup_cancellation" not in real_tests:
        failures.append(
            "projection_transport_real.rs: missing real_tui_paused_snapshot_setup_cancellation test"
        )

    # ── M009 check 9: ConnectionTaskProbe present in ws.rs ──────────────
    if "struct ConnectionTaskProbe" not in ws:
        failures.append("ws.rs: ConnectionTaskProbe struct is missing")

    # ── M009 check 10: 009-status.md closure record ────────────────────
    if not closure_009:
        failures.append("009-status.md: M009 closure record does not exist")
    else:
        required_fields_009 = (
            (
                "Status: conditionally closed",
                "M009 closure record is not marked conditionally closed (M010 supersedes strict closure)",
            ),
            ("ConnectionTaskSet", "M009 closure record lacks ConnectionTaskSet mention"),
            ("ConnectionTaskProbe", "M009 closure record lacks ConnectionTaskProbe mention"),
            ("queue_saturation", "M009 closure record lacks queue_saturation mention"),
            ("replay", "M009 closure record lacks replay evidence mention"),
            ("peer", "M009 closure record lacks peer lifecycle mention"),
            ("churn", "M009 closure record lacks churn evidence mention"),
            ("continuity", "M009 closure record lacks continuity evidence mention"),
            (
                "010-mechanism-faithful-transport-verification-and-final-closure.md",
                "M009 closure record does not point to M010 follow-up plan",
            ),
        )
        for needle, message in required_fields_009:
            if needle not in closure_009:
                failures.append(f"009-status.md: {message}")

    # ── M010 check 1: transport instrumentation API in ws.rs ──────────
    required_ws_m010 = (
        ("ProjectionTransportTestConfig", "ws.rs: ProjectionTransportTestConfig seam is missing"),
        ("WriterGate", "ws.rs: WriterGate seam is missing"),
        ("TransportLifecycleObserver", "ws.rs: TransportLifecycleObserver seam is missing"),
        ("first_task_kind", "ws.rs: ConnectionTaskProbe/Set first_task_kind is missing"),
        ("first_task_panicked", "ws.rs: first_task_panicked classification is missing"),
        (
            "assert_first_task_kind",
            "ws.rs: assert_first_task_kind helper is missing",
        ),
        (
            "ConnectionTaskKind",
            "ws.rs: ConnectionTaskKind enum is missing",
        ),
        (
            "fill_outbound_queue_to_capacity",
            "ws.rs: outbound queue saturation helper is missing",
        ),
    )
    for needle, message in required_ws_m010:
        if needle not in ws:
            failures.append(message)

    # ── M010 check 2: real_capacity_fill, raw_source_first_exit, panic matrix ──
    required_m010_tests = (
        (
            "real_core_queue_saturation_observer_records_timeout",
            "real queue-saturation observer test is missing",
        ),
        (
            "real_core_outbound_queue_capacity_is_one_when_configured",
            "real outbound capacity=1 fill test is missing",
        ),
        (
            "real_core_connection_task_owner_first_exit_classifies_panic_per_kind",
            "real panic-classification matrix test is missing",
        ),
        (
            "real_core_raw_source_first_exit_via_cancellation_token",
            "real raw-source first-exit via cancellation test is missing",
        ),
        (
            "real_tui_pending_snapshot_interruption_via_writer_barrier",
            "real TUI writer-barrier snapshot interruption test is missing",
        ),
        (
            "real_tui_pending_replay_interruption_then_retry",
            "real TUI replay-interruption retry test is missing",
        ),
    )
    for needle, message in required_m010_tests:
        if f"fn {needle}" not in real_tests:
            failures.append(f"projection_transport_real.rs: {message}")

    # ── M010 check 3: Unix-side M010 fixtures exist ──────────────────────
    # The Unix socket integration tests moved with the TUI crate split.
    # Reading the old path returned "" and reported every fixture as missing.
    unix_tests = _read(
        ROOT / "crates/codegg-tui/src/daemon_socket_integration_tests.rs"
    )
    required_unix_m010 = (
        (
            "socket_peer_close_during_writer_delivery_removes_subscription_and_eofs",
            "Unix peer-close race fixture is missing",
        ),
        (
            "socket_writer_failure_during_flush_closes_stream_and_rolls_back",
            "Unix writer-flush-failure fixture is missing",
        ),
        (
            "socket_listener_shutdown_completes_active_writer_and_cleans_subscriptions",
            "Unix cancellation-completion race fixture is missing",
        ),
        (
            "socket_interrupted_replay_retry_resumes_with_fresh_identity",
            "Unix interrupted-replay retry fixture is missing",
        ),
        (
            "socket_consecutive_subscriptions_yield_distinct_identities_and_isolation",
            "Unix fresh-identity proof fixture is missing",
        ),
    )
    for needle, message in required_unix_m010:
        if f"fn {needle}" not in unix_tests:
            failures.append(f"daemon_socket_integration_tests.rs: {message}")

    # ── M010 check 4: capacity-fill test must observe real timeout, not fail_next ──
    sat_match = re.search(
        r"fn\s+real_core_queue_saturation_observer_records_timeout.*?\{",
        real_tests,
        re.DOTALL,
    )
    if sat_match:
        sat_body = real_tests[sat_match.start(): sat_match.start() + 6000]
        if re.search(r"fail_next\(.*[Tt]imeout", sat_body):
            failures.append(
                "projection_transport_real.rs: capacity-fill observer test uses "
                "fail_next(Timeout) injection instead of observing a real timeout"
            )
        if "any_timeout" not in sat_body and "Timeout" not in sat_body:
            failures.append(
                "projection_transport_real.rs: capacity-fill observer test does not "
                "observe a Timeout from the observer"
            )

    # ── M010 check 5: panic-classification matrix covers all three kinds ──
    panic_match = re.search(
        r"fn\s+real_core_connection_task_owner_first_exit_classifies_panic_per_kind.*?\{",
        real_tests,
        re.DOTALL,
    )
    if panic_match:
        panic_body = real_tests[panic_match.start(): panic_match.start() + 8000]
        # Must explicitly reference all three task kinds
        for kind in ("Send", "Receive", "RawEvent"):
            if kind not in panic_body:
                failures.append(
                    f"projection_transport_real.rs: panic-classification matrix does not "
                    f"exercise ConnectionTaskKind::{kind}"
                )

    # ── M010 check 6: raw-source cancellation token is wired ────────────
    raw_match = re.search(
        r"fn\s+real_core_raw_source_first_exit_via_cancellation_token.*?\{",
        real_tests,
        re.DOTALL,
    )
    if raw_match:
        raw_body = real_tests[raw_match.start(): raw_match.start() + 6000]
        if "raw_source_cancel" not in raw_body and "raw_cancel" not in raw_body:
            failures.append(
                "projection_transport_real.rs: raw-source cancellation token is not exercised"
            )
        if "RawEvent" not in raw_body:
            failures.append(
                "projection_transport_real.rs: raw-source test does not classify "
                "first_task_kind as RawEvent"
            )

    # ── M010 check 7: writer-barrier test exercises real WriterGate ────
    for name in (
        "real_tui_pending_snapshot_interruption_via_writer_barrier",
        "real_tui_pending_replay_interruption_then_retry",
    ):
        m = re.search(rf"fn\s+{name}.*?\{{", real_tests, re.DOTALL)
        if m:
            body = real_tests[m.start(): m.start() + 8000]
            if "writer_gate" not in body and "WriterGate" not in body:
                failures.append(
                    f"projection_transport_real.rs: {name} does not exercise the WriterGate"
                )

    # ── M010 check 8: 010-status.md closure record (strict closed) ────
    closure_010 = _read(ROOT / "plans/closure/session-projections/010-status.md")
    if not closure_010:
        failures.append("010-status.md: M010 closure record does not exist")
    else:
        required_fields_010 = (
            ("Status: closed", "M010 closure record is not strictly closed"),
            ("ConnectionTaskSet", "M010 closure record lacks ConnectionTaskSet mention"),
            ("ConnectionTaskProbe", "M010 closure record lacks ConnectionTaskProbe mention"),
            ("WriterGate", "M010 closure record lacks WriterGate mention"),
            ("TransportLifecycleObserver", "M010 closure record lacks TransportLifecycleObserver mention"),
            ("real_core_queue_saturation_observer_records_timeout", "M010 closure record lacks queue-saturation observer test mention"),
            (
                "real_core_connection_task_owner_first_exit_classifies_panic_per_kind",
                "M010 closure record lacks panic-classification matrix mention",
            ),
            (
                "socket_peer_close_during_writer_delivery_removes_subscription_and_eofs",
                "M010 closure record lacks Unix peer-close fixture mention",
            ),
            (
                "socket_interrupted_replay_retry_resumes_with_fresh_identity",
                "M010 closure record lacks Unix interrupted-replay retry mention",
            ),
            (
                "socket_consecutive_subscriptions_yield_distinct_identities_and_isolation",
                "M010 closure record lacks Unix fresh-identity proof mention",
            ),
            (
                "checked by",
                "M010 closure record does not reference the static guard",
            ),
        )
        for needle, message in required_fields_010:
            if needle not in closure_010:
                failures.append(f"010-status.md: {message}")

    # ── M011 check 1: per-connection probe factory / registry ───────────
    for needle, message in (
        (
            "ConnectionProbeFactory",
            "ws.rs: per-connection probe factory type is missing",
        ),
        (
            "ConnectionProbeRegistry",
            "ws.rs: per-connection probe registry type is missing",
        ),
        (
            "probe_factory",
            "ws.rs: ServerState does not retain a probe_factory",
        ),
    ):
        if needle not in ws:
            failures.append(f"ws.rs: {message}")

    # ── M011 check 2: operation-correlated critical-send observation ────
    for needle, message in (
        (
            "struct CriticalSendObservation",
            "ws.rs: CriticalSendObservation struct is missing",
        ),
        (
            "queue_full_before_send",
            "ws.rs: operation-correlated record must record queue_full_before_send",
        ),
        (
            "is_timeout_during_enqueue",
            "ws.rs: operation-correlated record must expose is_timeout_during_enqueue",
        ),
        (
            "receipt_wait_started",
            "ws.rs: operation-correlated record must record receipt_wait_started",
        ),
    ):
        if needle not in ws:
            failures.append(f"ws.rs: {message}")

    # ── M011 check 3: `/core` operation-correlated full-queue timeout ──
    if "fn real_core_full_queue_operation_correlated_timeout" not in real_tests:
        failures.append(
            "projection_transport_real.rs: M011 /core full-queue operation-correlated "
            "timeout fixture is missing"
        )
    else:
        m = re.search(
            r"fn\s+real_core_full_queue_operation_correlated_timeout.*?\{",
            real_tests,
            re.DOTALL,
        )
        body = real_tests[m.start(): m.start() + 8000]
        for needle, message in (
            (
                "TrySendError",
                "/core full-queue fixture does not exercise production TrySendError::Full precondition",
            ),
            (
                "is_timeout_during_enqueue",
                "/core full-queue fixture must use is_timeout_during_enqueue correlation",
            ),
            (
                "queue_full_before_send",
                "/core full-queue fixture must assert queue_full_before_send",
            ),
            (
                "CriticalDeliveryError",
                "/core full-queue fixture must assert CriticalDeliveryError",
            ),
        ):
            if needle not in body:
                failures.append(
                    f"projection_transport_real.rs: real_core_full_queue_operation_correlated_timeout {message}"
                )
        if re.search(r"\bany_timeout\b", body):
            failures.append(
                "projection_transport_real.rs: real_core_full_queue_operation_correlated_timeout "
                "uses any_timeout() instead of operation-correlated evidence"
            )

    # ── M011 check 4: `/tui` operation-correlated full-queue timeout ───
    if "fn real_tui_full_queue_operation_correlated_timeout" not in real_tests:
        failures.append(
            "projection_transport_real.rs: M011 /tui full-queue operation-correlated "
            "timeout fixture is missing"
        )
    else:
        m = re.search(
            r"fn\s+real_tui_full_queue_operation_correlated_timeout.*?\{",
            real_tests,
            re.DOTALL,
        )
        body = real_tests[m.start(): m.start() + 8000]
        for needle, message in (
            (
                "queue_message",
                "/tui full-queue fixture must use production queue_message helper",
            ),
            (
                "is_timeout_during_enqueue",
                "/tui full-queue fixture must use is_timeout_during_enqueue correlation",
            ),
            (
                "queue_full_before_send",
                "/tui full-queue fixture must assert queue_full_before_send",
            ),
            (
                "CriticalDeliveryError",
                "/tui full-queue fixture must assert CriticalDeliveryError::Timeout",
            ),
        ):
            if needle not in body:
                failures.append(
                    f"projection_transport_real.rs: real_tui_full_queue_operation_correlated_timeout {message}"
                )
        if re.search(r"\bany_timeout\b", body):
            failures.append(
                "projection_transport_real.rs: real_tui_full_queue_operation_correlated_timeout "
                "uses any_timeout() instead of operation-correlated evidence"
            )

    # ── M011 check 5: six-case production-teardown first-exit matrix ───
    if "fn real_connection_task_set_six_case_production_teardown_matrix" not in real_tests:
        failures.append(
            "projection_transport_real.rs: M011 six-case production-teardown matrix "
            "fixture is missing"
        )
    else:
        m = re.search(
            r"fn\s+real_connection_task_set_six_case_production_teardown_matrix.*?\{",
            real_tests,
            re.DOTALL,
        )
        body = real_tests[m.start(): m.start() + 12000]
        for kind in ("Send", "Receive", "RawEvent"):
            if kind not in body:
                failures.append(
                    "projection_transport_real.rs: six-case production-teardown matrix "
                    f"must exercise ConnectionTaskKind::{kind}"
                )
        if "production_teardown_for_test" not in body:
            failures.append(
                "projection_transport_real.rs: six-case matrix must invoke the "
                "production teardown wrapper"
            )
        if "is_cancelled" not in body:
            failures.append(
                "projection_transport_real.rs: six-case matrix must assert connection "
                "cancellation token is cancelled"
            )
        # Sentinels must be present for sibling-join proof
        if "production_teardown_for_test" not in ws:
            failures.append(
                "ws.rs: production teardown wrapper must be retained on ConnectionTaskSet"
            )

    # ── M011 check 6: six-case matrix sibling-join guard ───────────────
    if (
        "fn join_after_first_exit_waits_for_sibling_joins_not_just_abort"
        not in real_tests
    ):
        failures.append(
            "projection_transport_real.rs: M011 sibling-join delay guard test is missing"
        )

    # ── M011 check 7: per-adapter raw-source cancellation fixture ───────
    if "fn real_core_raw_source_first_exit_via_cancellation_token" not in real_tests:
        failures.append(
            "projection_transport_real.rs: M011 /core raw-source cancellation fixture is missing"
        )
    else:
        m = re.search(
            r"fn\s+real_core_raw_source_first_exit_via_cancellation_token.*?\{",
            real_tests,
            re.DOTALL,
        )
        body = real_tests[m.start(): m.start() + 6000]
        if "RawEvent" not in body:
            failures.append(
                "projection_transport_real.rs: /core raw-source cancellation must classify "
                "first_task_kind as RawEvent"
            )

    if "fn real_tui_raw_source_first_exit_via_cancellation_token" not in real_tests:
        failures.append(
            "projection_transport_real.rs: M011 /tui raw-source cancellation fixture is missing"
        )
    else:
        m = re.search(
            r"fn\s+real_tui_raw_source_first_exit_via_cancellation_token.*?\{",
            real_tests,
            re.DOTALL,
        )
        body = real_tests[m.start(): m.start() + 6000]
        if "RawEvent" not in body:
            failures.append(
                "projection_transport_real.rs: /tui raw-source cancellation must classify "
                "first_task_kind as RawEvent"
            )
        if "raw_source_cancel" not in body and "raw_cancel" not in body:
            failures.append(
                "projection_transport_real.rs: /tui raw-source cancellation must wire "
                "raw_source_cancel"
            )

    # ── M011 check 8: Unix real-I/O fixtures (no fail_next) ────────────
    unix_required_m011 = (
        (
            "fn socket_f1_peer_closes_before_canonical_response_returns_io_error",
            "Unix F1 pre-response peer-close fixture is missing",
        ),
        (
            "fn socket_f2_writer_failure_drops_peer_write_half_then_read_half",
            "Unix F2 writer-failure fixture is missing",
        ),
        (
            "fn socket_f3_completion_vs_cancellation_race_converges_per_cycle",
            "Unix F3 completion/cancellation race fixture is missing",
        ),
        (
            "fn socket_f4_replay_delivery_interrupted_by_real_peer_close",
            "Unix F4 interrupted replay fixture is missing",
        ),
        (
            "fn socket_f5_repeated_unix_race_convergence_baselines",
            "Unix F5 repeated convergence fixture is missing",
        ),
    )
    for needle, message in unix_required_m011:
        if needle not in unix_tests:
            failures.append(f"daemon_socket_integration_tests.rs: {message}")

    for fixture in (
        "socket_f1_peer_closes_before_canonical_response_returns_io_error",
        "socket_f2_writer_failure_drops_peer_write_half_then_read_half",
        "socket_f3_completion_vs_cancellation_race_converges_per_cycle",
        "socket_f4_replay_delivery_interrupted_by_real_peer_close",
    ):
        m = re.search(rf"fn\s+{fixture}.*?\{{", unix_tests, re.DOTALL)
        if m:
            body = unix_tests[m.start(): m.start() + 6000]
            if "fail_next(" in body:
                failures.append(
                    f"daemon_socket_integration_tests.rs: {fixture} uses fail_next "
                    "injection (M011 must use real peer shutdown/drop)"
                )

    # ── M011 check 9: Unix F4 fixture must drop resumed peer before replay ──
    f4_match = re.search(
        r"fn\s+socket_f4_replay_delivery_interrupted_by_real_peer_close.*?\{",
        unix_tests,
        re.DOTALL,
    )
    if f4_match:
        f4_body = unix_tests[f4_match.start(): f4_match.start() + 8000]
        if not re.search(r"drop\(.*?(writer|peer|read_half)", f4_body):
            failures.append(
                "daemon_socket_integration_tests.rs: socket_f4 must drop the resumed peer "
                "before replay response completion (M011)"
            )

    # ── M011 check 10: complete rollback harness ────────────────────────
    if (
        "assert_real_transport_rollback_complete_extended" not in real_tests
        or "fn assert_tui_transport_rollback_complete" not in real_tests
    ):
        failures.append(
            "projection_transport_real.rs: complete M011 rollback harness "
            "(assert_real_transport_rollback_complete_extended + assert_tui_transport_rollback_complete) is missing"
        )
    if (
        "real_core_rollback_harness_asserts_unrelated_client_continuity" not in real_tests
    ):
        failures.append(
            "projection_transport_real.rs: M011 rollback unrelated-client continuity "
            "fixture is missing"
        )

    # ── M011 check 11: closure records and roadmap state ────────────────
    m011_status = _read(ROOT / "plans/closure/session-projections/011-status.md")
    if not m011_status:
        # Pre-closure: the M011 implementation record must remain referenced
        # from 010-status.md so the chain is auditable.
        if (
            "Status: conditionally closed" not in closure_010
            and "011-evidence-correctness-and-mechanism-verification-closure.md"
            not in closure_010
        ):
            failures.append(
                "010-status.md: must remain conditionally closed and link to "
                "011-evidence-correctness-and-mechanism-verification-closure.md"
            )
    else:
        # The closure record must not use placeholder text like "<M011-CLOSURE-COMMIT>"
        # or "next commit" — every commit reference must be a real SHA.
        if "<M011-" in m011_status and "CLOSURE-COMMIT" in m011_status:
            failures.append(
                "011-status.md: must not reference `<M011-CLOSURE-COMMIT>` "
                "placeholder; every commit reference must be a real SHA"
            )
        if "next commit" in m011_status and "`next commit`" not in m011_status:
            # Allow this only when the doc explicitly addresses the placeholder
            # policy itself (e.g., as part of stating what is NOT acceptable).
            failures.append(
                "011-status.md: must not reference `next commit` placeholders"
            )

    # ── M012: TUI close-responsive ownership and final evidence ────────
    m012_ws_required = (
        ("TUI_REQUEST_QUEUE_CAPACITY", "TUI request queue capacity is not explicit"),
        ("let socket_reader_task = tokio::spawn", "TUI socket reader task is not retained"),
        ("let request_handler_task = tokio::spawn", "TUI request handler task is not retained"),
        ("tui_request_tx.try_send", "TUI reader does not use bounded fail-closed enqueue"),
        ("with_tui_probe", "TUI task owner does not retain the request handler"),
        ("fire_connection_cancel", "TUI peer closure has no shared cancellation path"),
        ("projection_forwarders_installed", "TUI installed-forwarder evidence is missing"),
        ("set_forwarder_install_counter", "projection install count is not wired"),
        ("max_capacity()", "critical-send observation does not record maximum capacity"),
        ("queue_remaining_capacity_before_send", "critical-send remaining capacity evidence is missing"),
    )
    for needle, message in m012_ws_required:
        if needle not in ws:
            failures.append(f"ws.rs: {message}")
    if "mpsc::channel(TUI_REQUEST_QUEUE_CAPACITY)" not in ws:
        failures.append("ws.rs: TUI request queue is not bounded with its explicit capacity")
    if "ws_rx.next()" not in ws or "WsMessage::Close" not in ws:
        failures.append("ws.rs: TUI socket reader does not own close/EOF observation")
    if "run_observed_staged_send" in ws:
        failures.append("ws.rs: duplicate observed staged-send implementation remains")
    if "try_lock()" in _read(ROOT / "src/server/state.rs"):
        failures.append("state.rs: probe registration may silently drop through try_lock()")
    if "mpsc::unbounded_channel" in ws:
        failures.append("ws.rs: unbounded TUI request channel is forbidden")
    tui_reader_match = re.search(r"let socket_reader_task = tokio::spawn", ws)
    if tui_reader_match:
        reader_body = ws[tui_reader_match.start() : tui_reader_match.start() + 7000]
        if "tui_request_tx.try_send" not in reader_body:
            failures.append("ws.rs: socket reader does not feed the bounded request queue")
        if "fire_connection_cancel" not in reader_body:
            failures.append("ws.rs: socket reader does not cancel on peer termination")

    m012_tui_tests = (
        "real_tui_pending_snapshot_close_frame_cancels_before_barrier_release",
        "real_tui_pending_snapshot_abrupt_drop_cancels_before_barrier_release",
        "real_tui_pending_replay_close_rolls_back_and_retries_exact_range",
        "real_tui_pending_snapshot_disconnect_convergence_50_cycles",
    )
    for name in m012_tui_tests:
        if f"fn {name}" not in real_tests:
            failures.append(f"projection_transport_real.rs: M012 fixture '{name}' is missing")
    if "request_handler_count()" not in real_tests or "installed_forwarder_count()" not in real_tests:
        failures.append("projection_transport_real.rs: TUI rollback does not assert handler/forwarder equality")
    if "staged_subscription_id()" not in real_tests:
        failures.append("projection_transport_real.rs: TUI rollback lacks actual staged subscription identity capture")
    if "take_subscription_receiver(subscription_id)" not in real_tests:
        failures.append("projection_transport_real.rs: TUI rollback lacks receiver non-reuse assertion")

    m012_unix_required = (
        ("SocketWriteObservation", "typed Unix socket write observation is missing"),
        ("io_error_kind", "Unix observer does not retain the actual ErrorKind"),
        ("send_frame_observed", "Unix observer is not attached to the production write path"),
        ("socket_f0_successful_production_write_is_observed", "Unix successful-write control fixture is missing"),
        ("socket_f1_peer_closes_before_canonical_response_returns_io_error", "Unix typed F1 fixture is missing"),
        ("socket_f2_writer_failure_drops_peer_write_half_then_read_half", "Unix typed F2 fixture is missing"),
        ("socket_f4_replay_delivery_interrupted_by_real_peer_close", "Unix typed replay fixture is missing"),
        ("socket_f6_typed_peer_error_recovery_converges_25_cycles", "Unix typed convergence fixture is missing"),
    )
    for needle, message in m012_unix_required:
        if needle not in unix_tests and needle not in unix_production:
            failures.append(f"daemon_socket: {message}")
    if "SocketWriteTerminalResult::IoError" not in unix_tests:
        failures.append("daemon_socket_integration_tests.rs: typed peer-error assertion is missing")

    # M012 requires M011 to remain historical/conditional while the final
    # closure record carries the strict closure decision.
    if "Status: conditionally closed" not in m011_status:
        failures.append("011-status.md: M011 must remain conditionally closed and superseded by M012")

    # ── Report ──────────────────────────────────────────────────────────
    if failures:
        for failure in failures:
            print(f"ERROR: {failure}")
        return 1

    print("OK: projection transport lifecycle ownership, stale-route guards, M010/M011 evidence guards, and M012 close/rollback/typed-I/O guards are present.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
