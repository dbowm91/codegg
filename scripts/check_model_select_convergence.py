#!/usr/bin/env python3
"""M004 guard: ModelSelect must converge on the durable selection service.

Fails when:
- `CoreRequest::ModelSelect` handler mutates `runtime.selected_model`
  without first resolving through `resolve_model_select_target` and
  `service.update` (runtime-only authority regression), or
- the old runtime-only pattern `*selected = Some(model.clone())` remains
  in the ModelSelect arm, or
- `SessionSelectionUpdate` success path does not project into the runtime
  cache and remember the last-used preference, or
- the TUI `/model` commit path does not persist the choice to the daemon.
  The daemon resolves every turn from its durable `SessionSelection`, so a
  dialog that only mutated local state left the status line advertising a
  model the next turn would never run. That divergence is silent, so it is
  pinned here.
"""
from __future__ import annotations

import contextlib
import io
import pathlib
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = pathlib.Path(__file__).resolve().parent.parent
TURNS = ROOT / "src" / "core" / "daemon_turns.rs"
SESSIONS = ROOT / "src" / "core" / "daemon_sessions.rs"
# The TUI is its own crate (codegg-tui owns crates/codegg-tui/src/).
# These constants named the pre-split src/tui/ tree and had drifted into a
# FileNotFoundError, so the guard crashed instead of checking the /model
# commit path it exists to pin.
TUI_INPUT = ROOT / "crates" / "codegg-tui" / "src" / "app" / "input.rs"
TUI_COMMANDS = ROOT / "crates" / "codegg-tui" / "src" / "app" / "commands.rs"


def extract_arm(path: pathlib.Path, marker: str, length: int = 220) -> str:
    lines = path.read_text().splitlines()
    start = next(
        (i for i, line in enumerate(lines) if marker in line),
        None,
    )
    if start is None:
        print(f"FAIL: {path.name} missing {marker!r}")
        sys.exit(1)
    return "\n".join(lines[start : start + length])


def extract_fn_body(path: pathlib.Path, signature: str) -> str:
    """Text of one function, bounded by the next sibling method.

    A fixed line window is unsafe here: it can reach past the closing
    brace and pick up the *definition* of a helper it was meant to check
    for a *call* of, which would make the check vacuous.
    """
    lines = path.read_text().splitlines()
    start = next((i for i, l in enumerate(lines) if signature in l), None)
    if start is None:
        print(f"FAIL: {path.name} missing {signature!r}")
        sys.exit(1)
    for i in range(start + 1, len(lines)):
        line = lines[i]
        if line.startswith(
            (
                "    pub fn ",
                "    pub(crate) fn ",
                "    fn ",
                "    pub async fn ",
                "    pub(crate) async fn ",
                "    async fn ",
            )
        ):
            return "\n".join(lines[start:i])
    return "\n".join(lines[start:])


# --- Self-test --------------------------------------------------------------

# The guard reads four named files plus three derived from ROOT, so pointing
# those at a fixture repoints every rule at once.
_SELF_TEST_PATHS = {
    "ROOT": "",
    "TURNS": "src/core/daemon_turns.rs",
    "SESSIONS": "src/core/daemon_sessions.rs",
    "TUI_INPUT": "crates/codegg-tui/src/app/input.rs",
    "TUI_COMMANDS": "crates/codegg-tui/src/app/commands.rs",
}

_SELF_TEST_SOURCES = (
    "src/core/daemon_turns.rs",
    "src/core/daemon_sessions.rs",
    "src/core/session_selection.rs",
    "crates/codegg-core/src/approval.rs",
    "crates/codegg-core/src/session/qualified_model.rs",
    "crates/codegg-providers/src/provider_core.rs",
    "crates/codegg-tui/src/app/input.rs",
    "crates/codegg-tui/src/app/commands.rs",
    "crates/codegg-tui/src/app/mod.rs",
)

_CLEAN_RESULT = "model-select convergence guard: pass"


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

    def unchanged(tree: Path) -> None:
        return None

    def insert_after_marker(text: str, marker: str, inserted: str) -> str:
        lines = text.splitlines()
        for index, line in enumerate(lines):
            if marker in line:
                return "\n".join(lines[: index + 1] + [inserted] + lines[index + 1 :])
        raise AssertionError(f"self-test could not locate {marker!r}")

    def runtime_only_selection(tree: Path) -> None:
        # The pre-M004 shape: the arm mutates the runtime cache and never
        # reaches the durable selection, so the next turn runs a different
        # model than the status line advertises.
        edit(
            tree,
            "src/core/daemon_turns.rs",
            lambda text: insert_after_marker(
                text, "CoreRequest::ModelSelect", "            *selected = Some(model.clone());"
            ),
        )

    def durable_resolution_removed(tree: Path) -> None:
        edit(
            tree,
            "src/core/daemon_turns.rs",
            lambda text: text.replace("resolve_model_select_target", "resolve_target"),
        )

    def tui_arm_marker_missing(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/app/input.rs",
            lambda text: text.replace("TuiMsg::SelectModel", "TuiMsg::ChooseModel"),
        )

    def set_session_adopts_unconditionally(tree: Path) -> None:
        # The gate matters as much as the call: without it a restored session's
        # own durable selection is overwritten at attach time.
        edit(
            tree,
            "crates/codegg-tui/src/app/mod.rs",
            lambda text: text.replace("if !session_has_own_selection", "if true"),
        )

    def tui_command_variant_missing(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/app/commands.rs",
            lambda text: text.replace("ModelSelectPersist", "ModelSelectSave"),
        )

    def resolver_bypassed(tree: Path) -> None:
        # A002: every surface that accepts a model string resolves through the
        # one grammar. Falling back to the legacy resolver drops the connection
        # name and re-opens the ambiguity this guard exists to prevent.
        edit(
            tree,
            "src/core/session_selection.rs",
            lambda text: text.replace("resolve_qualified_model(", "resolve_legacy_model_string("),
        )

    def locator_skip_restored(tree: Path) -> None:
        # The pre-A002 rule emitted no locator for a provider with several
        # active connections, so the provider vanished from every process-wide
        # surface once a second connection existed.
        edit(
            tree,
            "src/core/session_selection.rs",
            lambda text: insert_after_marker(
                text,
                "pub async fn connection_credential_locators",
                "    if candidates.len() != 1 {",
            ),
        )

    def registry_key_removed(tree: Path) -> None:
        # A connection registers under its own key. Without that, a second
        # connection of one kind silently replaces the first.
        edit(
            tree,
            "crates/codegg-providers/src/provider_core.rs",
            lambda text: text.replace("fn register_as(", "fn register_under("),
        )

    case("clean tree", unchanged, 0, _CLEAN_RESULT)
    case(
        "ModelSelect mutates only the runtime cache",
        runtime_only_selection,
        1,
        "still uses runtime-only",
    )
    case(
        "durable resolution removed from the arm",
        durable_resolution_removed,
        1,
        "ModelSelect arm missing resolve_model_select_target",
    )
    case(
        "the TUI /model arm no longer persists",
        tui_arm_marker_missing,
        1,
        "missing 'TuiMsg::SelectModel'",
    )
    case(
        "set_session adopts without a gate",
        set_session_adopts_unconditionally,
        1,
        "must adopt the pending model only when the session has no selection of its own",
    )
    case(
        "the TUI command variant is renamed",
        tui_command_variant_missing,
        1,
        "TuiCommand missing ModelSelectPersist",
    )

    # Anti-vacuity: two rules locate a marker and then read a window after it.
    # A marker that moved would make the window empty rather than wrong, so the
    # windows are asserted to carry the marker itself.
    turns = (real_root / "src/core/daemon_turns.rs").read_text(encoding="utf-8")
    if "CoreRequest::ModelSelect" not in turns:
        failures.append(
            "anti-vacuity: daemon_turns.rs no longer contains the ModelSelect arm, "
            "so the 260-line window would check nothing"
        )
    set_session = (real_root / "crates/codegg-tui/src/app/mod.rs").read_text(encoding="utf-8")
    if "pub fn set_session_with_workspace_root(" not in set_session:
        failures.append(
            "anti-vacuity: App::set_session_with_workspace_root is not where the "
            "guard looks, so the adoption rule would check nothing"
        )

    if failures:
        for failure in failures:
            print(f"model-select-convergence self-test failed: {failure}")
        return 1
    print("model-select-convergence self-test ok (6 cases)")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return _self_test()
    failures: list[str] = []

    turns_arm = extract_arm(TURNS, "CoreRequest::ModelSelect", 260)
    for required in (
        "resolve_model_select_target",
        ".update(",
        "durable_selected_runtime_model",
        # The store's combined write is the live seam: the older
        # `set_model_preference` was replaced by a call that records the
        # reasoning override in the same row. The invariant is unchanged —
        # the arm records the last-used preference — so the guard pins the
        # call that now performs it rather than the name that no longer
        # appears.
        "set_model_and_reasoning_preference",
        "selection_outcome_code",
    ):
        if required not in turns_arm:
            failures.append(f"daemon_turns ModelSelect arm missing {required}")
    if "*selected = Some(model.clone())" in turns_arm:
        failures.append(
            "daemon_turns ModelSelect arm still uses runtime-only "
            "`*selected = Some(model.clone())`"
        )
    if "session_selection_unavailable" not in turns_arm:
        failures.append("daemon_turns ModelSelect arm must fail closed without a catalog")

    sessions_text = SESSIONS.read_text()
    update_idx = sessions_text.find("CoreRequest::SessionSelectionUpdate")
    if update_idx == -1:
        failures.append("daemon_sessions missing SessionSelectionUpdate arm")
    else:
        update_arm = sessions_text[update_idx : update_idx + 12000]
        for required in (
            "durable_selected_runtime_model",
            "set_model_preference",
            "session selection persisted but last-used preference was not saved",
        ):
            if required not in update_arm:
                failures.append(f"daemon_sessions SelectionUpdate arm missing {required}")

    selection_rs = (ROOT / "src" / "core" / "session_selection.rs").read_text()
    for required in (
        "has_explicit_selection",
        "apply_last_used_preference",
        "resolve_model_select_target",
        "durable_selected_runtime_model",
    ):
        if required not in selection_rs:
            failures.append(f"session_selection.rs missing {required}")

    approval_rs = (
        ROOT / "crates" / "codegg-core" / "src" / "approval.rs"
    ).read_text()
    if "PreferenceApplicationOutcome" not in approval_rs:
        failures.append("approval.rs missing PreferenceApplicationOutcome")

    # The TUI half of the contract: `/model` must reach the durable
    # selection, and the refusal must be reportable.
    select_arm = extract_arm(TUI_INPUT, "TuiMsg::SelectModel", 40)
    if "persist_durable_model_selection" not in select_arm:
        failures.append(
            "tui SelectModel arm must persist the choice via "
            "persist_durable_model_selection"
        )
    commands_rs = TUI_COMMANDS.read_text()
    for variant in ("ModelSelectPersist", "ModelSelectPersisted"):
        if variant not in commands_rs:
            failures.append(f"TuiCommand missing {variant}")

    # A tab restored from the manifest, or a brand-new one, starts with
    # `session_id: null`. A `/model` choice made then has no durable row
    # to write, so the session created afterwards must adopt it — otherwise
    # the same divergence reappears one step later, at session creation.
    # `set_session` is a one-line delegation to
    # `set_session_with_workspace_root`, which is where the adoption lives.
    # Extracting the delegating body would check a body that cannot contain
    # the call; the entry point always reaches the inner function, so the
    # invariant is the same one.
    set_session = extract_fn_body(
        ROOT / "crates" / "codegg-tui" / "src" / "app" / "mod.rs",
        "pub fn set_session_with_workspace_root(",
    )
    if "persist_durable_model_selection" not in set_session:
        failures.append(
            "App::set_session must adopt a model chosen before the session existed"
        )
    elif "if !session_has_own_selection" not in set_session:
        # The gate matters as much as the call: an unconditional adopt
        # would overwrite a restored session's own durable selection.
        failures.append(
            "App::set_session must adopt the pending model only when the "
            "session has no selection of its own (gate on "
            "`if !session_has_own_selection`)"
        )

    # --- A002: one grammar, one resolver ---------------------------------
    #
    # A model string names exactly one connection, on every surface that
    # accepts one. The grammar is total and lives in one module; the two
    # resolvers that turn a string into a turn or a ModelSelect target call it
    # rather than splitting the string themselves.
    qualified_rs = (
        ROOT / "crates" / "codegg-core" / "src" / "session" / "qualified_model.rs"
    ).read_text()
    for required in (
        "OTHER_PROVIDER_PREFIX",
        "pub fn is_grammar_safe_name",
        "pub fn qualify",
        "pub fn registration_key",
        "pub fn provider_segment",
        "pub async fn resolve_qualified_model",
    ):
        if required not in qualified_rs:
            failures.append(f"qualified_model.rs missing {required}")

    key_body = extract_fn_body(
        ROOT / "crates" / "codegg-core" / "src" / "session" / "qualified_model.rs",
        "pub fn registration_key",
    )
    if "qualify(" not in key_body:
        failures.append("registration_key must be the one place bare-or-named is decided")

    for signature in (
        "pub async fn resolve_turn_provider",
        "pub async fn resolve_model_select_target",
    ):
        body = extract_fn_body(
            ROOT / "src" / "core" / "session_selection.rs", signature
        )
        if "resolve_qualified_model" not in body:
            failures.append(f"session_selection {signature} does not resolve through the grammar")

    locator_body = extract_fn_body(
        ROOT / "src" / "core" / "session_selection.rs",
        "pub async fn connection_credential_locators",
    )
    if "registration_key(" not in locator_body:
        failures.append(
            "connection_credential_locators does not key a locator by connection name"
        )
    if "candidates.len() != 1" in locator_body:
        failures.append(
            "connection_credential_locators still drops a provider with several active connections"
        )

    if "pub fn runtime_provider_key" not in selection_rs:
        failures.append("session_selection.rs missing runtime_provider_key")
    else:
        key_body = extract_fn_body(
            ROOT / "src" / "core" / "session_selection.rs", "pub fn runtime_provider_key"
        )
        if "provider_segment" not in key_body:
            failures.append("runtime_provider_key must delegate to the grammar's provider_segment")

    providers_rs = (
        ROOT / "crates" / "codegg-providers" / "src" / "provider_core.rs"
    ).read_text()
    for required in ("pub fn register_as", "pub fn get_any_of_kind", "registration_key"):
        if required not in providers_rs:
            failures.append(f"provider_core.rs missing {required}")

    if failures:
        for failure in failures:
            print(f"FAIL: {failure}")
        return 1
    print("model-select convergence guard: pass")
    return 0


if __name__ == "__main__":
    sys.exit(main())
