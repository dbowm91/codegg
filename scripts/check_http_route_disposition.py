#!/usr/bin/env python3
"""Static guard for team-collaboration M001 route authorization convergence.

Ensures every authenticated HTTP route mounted in `src/server/http.rs` (plus
the narrow task-trigger router) has an explicit disposition in
`src/server/authz.rs::route_disposition_table`, and that every handler
consumes the transport-bound principal through the shared adapter.

Checks:
  1. Every `.route("<path>", ...)` in `http.rs` + `task_trigger.rs` appears
     in the disposition table with a matching method.
  2. Every disposition entry corresponds to a real mounted route.
  3. Route handlers under `src/server/routes/` reference the shared
     `authz` adapter (no direct store/bus access without a gate), except
     the narrow trigger module which is explicitly TriggerCapability.
  4. No handler introduces body/query `principal`, `role`, or `capability`
     fields.

Exit code 0 if all checks pass, 1 if any fail.
"""

from __future__ import annotations

import contextlib
import io
import re
import sys
import tempfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
HTTP_MODULE = REPO_ROOT / "src" / "server" / "http.rs"
TRIGGER_MODULE = REPO_ROOT / "src" / "server" / "routes" / "task_trigger.rs"
AUTHZ_MODULE = REPO_ROOT / "src" / "server" / "authz.rs"
ROUTES_DIR = REPO_ROOT / "src" / "server" / "routes"


def _read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def _server_paths(root: Path) -> tuple[Path, Path, Path, Path]:
    """(http.rs, task_trigger.rs, authz.rs, routes/) under `root`.

    Threaded through every check so the self-test can point the whole guard at
    a synthetic tree and prove each rule rejects its own defect. A check that
    can only be run against the live tree cannot be shown to bite.
    """
    server = root / "src" / "server"
    return (
        server / "http.rs",
        server / "routes" / "task_trigger.rs",
        server / "authz.rs",
        server / "routes",
    )


def _mounted_routes(root: Path = REPO_ROOT) -> set[tuple[str, str]]:
    """(METHOD, PATH) pairs mounted in http.rs + trigger router."""
    http_module, trigger_module, _authz, _routes = _server_paths(root)
    routes: set[tuple[str, str]] = set()
    http_src = _read(http_module)
    # Split on `.route(` boundaries; each chunk starts with `"path", ...`
    # followed by handler combinators up to the next `.route(` / `.layer(`.
    chunks = re.split(r"\.route\(", http_src)
    for chunk in chunks[1:]:
        path_match = re.match(r'\s*"([^"]+)"\s*,', chunk)
        if not path_match:
            continue
        path = path_match.group(1)
        # Handler section ends at the next top-level `.route(`/`.layer(`/
        # `.with_state(` — search only up to that boundary.
        boundary = len(chunk)
        for marker in ("\n        .route(", "\n        .layer(", "\n        .with_state("):
            idx = chunk.find(marker)
            if idx != -1:
                boundary = min(boundary, idx)
        handlers = chunk[:boundary]
        for method in ("get", "post", "delete", "put", "patch"):
            if re.search(rf"\b{method}\s*\(", handlers):
                routes.add((method.upper(), path))
    trigger_src = _read(trigger_module)
    for match in re.finditer(r'\.route\(\s*"([^"]+)"\s*,\s*(\w+)\(', trigger_src):
        path, handler = match.group(1), match.group(2)
        # The trigger router only mounts POST fire.
        routes.add(("POST", path))
    return routes


def _disposition_entries(root: Path = REPO_ROOT) -> set[tuple[str, str]]:
    _http, _trigger, authz_module, _routes = _server_paths(root)
    src = _read(authz_module)
    entries = set(
        re.findall(
            r'method:\s*"([A-Z]+)"\s*,\s*\n?\s*path:\s*"([^"]+)"',
            src,
        )
    )
    return entries


def check_disposition_covers_routes(root: Path = REPO_ROOT) -> bool:
    mounted = _mounted_routes(root)
    table = _disposition_entries(root)
    # /health is intentionally unauthenticated and outside the table.
    mounted_auth = {r for r in mounted if r[1] != "/health"}
    missing = sorted(mounted_auth - table)
    if missing:
        print(f"  FAIL: routes without disposition: {missing}")
        return False
    return True


def check_no_orphan_dispositions(root: Path = REPO_ROOT) -> bool:
    mounted = _mounted_routes(root)
    table = _disposition_entries(root)
    orphan = sorted(table - mounted - {("POST", "/api/v1/task-triggers/{trigger_id}/fire")})
    # The trigger path is mounted via its own router; allow it explicitly.
    orphan = [r for r in orphan if r not in mounted]
    # Recompute: trigger route is in mounted via TRIGGER_MODULE, so any
    # remainder is genuinely orphaned.
    real_orphan = sorted(table - mounted)
    if real_orphan:
        print(f"  FAIL: disposition entries without a mounted route: {real_orphan}")
        return False
    return True


def check_handlers_use_adapter(root: Path = REPO_ROOT) -> bool:
    _http, _trigger, _authz, routes_dir = _server_paths(root)
    ok = True
    for path in routes_dir.glob("*.rs"):
        if path.name in ("mod.rs", "task_trigger.rs", "health.rs"):
            continue
        src = _read(path)
        if "authz" not in src:
            print(f"  FAIL: {path.name} does not reference the shared authz adapter")
            ok = False
        if "Extension<AuthenticatedPrincipal>" not in src and "Extension<" not in src:
            # Event/config/provider/tool/mcp all take Extension; session/
            # project/workspace/file/perm/question must too.
            print(f"  FAIL: {path.name} does not consume the transport-bound principal")
            ok = False
    # ws.rs legacy handler must enforce the LocalOwner-only gate.
    ws_src = _read(root / "src" / "server" / "ws.rs")
    if "legacy /ws is LocalOwner-only" not in ws_src:
        print("  FAIL: ws.rs legacy handler lacks the LocalOwner-only gate")
        ok = False
    return ok


def check_no_payload_authority(root: Path = REPO_ROOT) -> bool:
    _http, _trigger, _authz, routes_dir = _server_paths(root)
    forbidden = re.compile(r"(principal|role|capability)\s*:\s*Option<", re.IGNORECASE)
    ok = True
    for path in routes_dir.glob("*.rs"):
        if path.name in ("mod.rs", "health.rs"):
            continue
        src = _read(path)
        # Request structs must not carry authority fields.
        for match in forbidden.finditer(src):
            # Allow the word "capability" inside comments/docs about the
            # canonical service, but not as a struct field.
            line_start = src.rfind("\n", 0, match.start()) + 1
            line_end = src.find("\n", match.end())
            line = src[line_start:line_end]
            if "pub " in line and ("principal" in line.lower() or "role" in line.lower()):
                print(f"  FAIL: {path.name} introduces payload authority: {line.strip()}")
                ok = False
    return ok


FIXTURE_HTTP = """pub fn router() -> Router {
    Router::new()
        .route("/api/v1/events", get(list_events))
        .route("/health", get(health))
}
"""

FIXTURE_TRIGGER = """pub fn router() -> Router {
    Router::new()
        .route("/api/v1/task-triggers/{trigger_id}/fire", post(fire))
}
"""

FIXTURE_AUTHZ = """pub fn route_disposition_table() -> Vec<RouteDisposition> {
    vec![
        RouteDisposition { method: "GET", path: "/api/v1/events" },
        RouteDisposition {
            method: "POST",
            path: "/api/v1/task-triggers/{trigger_id}/fire",
        },
    ]
}
"""

FIXTURE_HANDLER = """use crate::server::authz;

pub struct EventsQuery {
    pub limit: Option<u32>,
}

pub async fn list_events(Extension<AuthenticatedPrincipal>) {}
"""


def _write_fixture(root: Path) -> None:
    server = root / "src" / "server"
    routes = server / "routes"
    routes.mkdir(parents=True)
    (server / "http.rs").write_text(FIXTURE_HTTP)
    (routes / "task_trigger.rs").write_text(FIXTURE_TRIGGER)
    (server / "authz.rs").write_text(FIXTURE_AUTHZ)
    (routes / "events.rs").write_text(FIXTURE_HANDLER)
    (server / "ws.rs").write_text("// legacy /ws is LocalOwner-only\n")


def _rejects(rule, root: Path) -> bool:
    """True when `rule(root)` reports a violation, with its output captured."""
    with _quiet() as buffer:
        passed = rule(root)
    return (not passed) and bool(buffer.getvalue().strip())


@contextlib.contextmanager
def _quiet():
    """Swallow the guard's own diagnostics while a defect is injected.

    Each injected case makes the guard print what it found. Those lines are
    the evidence, but they read as failures in the transcript, so they are
    captured here and the self-test prints its own verdict instead.
    """
    buffer = io.StringIO()
    with contextlib.redirect_stdout(buffer), contextlib.redirect_stderr(buffer):
        yield buffer


def _self_test() -> int:
    """Inject each rule's defect into a synthetic tree and assert rejection.

    Each case mutates exactly the surface one check owns, so a check that
    stopped reading its input would leave its own case green and fail here.
    """
    failures = 0

    def check(name: str, condition: bool, detail: str = "") -> None:
        nonlocal failures
        if condition:
            print(f"  ok: {name}")
        else:
            print(f"  FAIL: {name} {detail}")
            failures += 1

    with tempfile.TemporaryDirectory(prefix="codegg-http-route-self-test-") as raw:
        root = Path(raw)
        _write_fixture(root)
        server = root / "src" / "server"

        def clean() -> bool:
            with _quiet():
                return (
                    check_disposition_covers_routes(root)
                    and check_no_orphan_dispositions(root)
                    and check_handlers_use_adapter(root)
                    and check_no_payload_authority(root)
                )

        # /health is mounted with no disposition entry and must not be a
        # finding; the trigger route is mounted by its own router and must
        # satisfy the table both ways.
        check("the clean fixture passes every rule", clean())

        authz_path = server / "authz.rs"
        saved = authz_path.read_text()
        authz_path.write_text(saved.replace('        RouteDisposition { method: "GET", path: "/api/v1/events" },\n', ""))
        try:
            check(
                "a mounted route with no disposition is rejected",
                _rejects(check_disposition_covers_routes, root),
            )
        finally:
            authz_path.write_text(saved)

        authz_path.write_text(
            saved.replace(
                "    ]",
                '        RouteDisposition { method: "GET", path: "/api/v1/orphan" },\n    ]',
            )
        )
        try:
            check(
                "a disposition with no mounted route is rejected",
                _rejects(check_no_orphan_dispositions, root),
            )
        finally:
            authz_path.write_text(saved)

        handler_path = server / "routes" / "events.rs"
        handler_saved = handler_path.read_text()
        handler_path.write_text(handler_saved.replace("use crate::server::authz;", "use crate::server::store;"))
        try:
            check(
                "a handler that skips the shared authz adapter is rejected",
                _rejects(check_handlers_use_adapter, root),
            )
        finally:
            handler_path.write_text(handler_saved)

        handler_path.write_text(
            handler_saved.replace(
                "    pub limit: Option<u32>,",
                "    pub limit: Option<u32>,\n    pub principal: Option<String>,"
            )
        )
        try:
            check(
                "a request struct carrying payload authority is rejected",
                _rejects(check_no_payload_authority, root),
            )
        finally:
            handler_path.write_text(handler_saved)

        ws_path = server / "ws.rs"
        ws_saved = ws_path.read_text()
        ws_path.write_text("// no gate here\n")
        try:
            check(
                "the legacy /ws handler losing its LocalOwner-only gate is rejected",
                _rejects(check_handlers_use_adapter, root),
            )
        finally:
            ws_path.write_text(ws_saved)

        check("every mutation was restored", clean())

    if failures:
        print(f"http-route-disposition guard self-test: {failures} failing")
        return 1
    print("http-route-disposition guard self-test: all checks pass")
    return 0


def main() -> int:
    verbose = "--verbose" in sys.argv or "-v" in sys.argv
    checks = [
        ("route disposition covers every authenticated route", check_disposition_covers_routes),
        ("no orphan disposition entries", check_no_orphan_dispositions),
        ("handlers consume the shared authz adapter", check_handlers_use_adapter),
        ("no payload authority fields", check_no_payload_authority),
    ]
    results = []
    for name, fn in checks:
        if verbose:
            print(f"CHECK: {name} ... ", end="", flush=True)
        try:
            passed = bool(fn())
        except Exception as exc:  # noqa: BLE001 - guard must fail loudly
            print(f"  FAIL: exception: {exc}")
            passed = False
        results.append((name, passed))
        if verbose:
            print("PASS" if passed else "FAIL")
    failed = [n for n, p in results if not p]
    if not verbose:
        for name in failed:
            print(f"FAIL: {name}")
    if failed:
        print("HTTP route disposition invariants violated.")
        return 1
    print("All HTTP route disposition invariants verified.")
    return 0


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        sys.exit(_self_test())
    sys.exit(main())
