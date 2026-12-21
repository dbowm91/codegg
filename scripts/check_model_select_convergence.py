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
- M008: the displayed model reconciles by connection identity and shows the
  runtime identity when the catalog cannot answer; favorites stay
  daemon-confirmed, principal-scoped and revision-gated; the picker keeps
  f/Enter/Ctrl-chord ownership in Normal and Insert; and the notice and
  pinned favorites paint before the model list.
"""
from __future__ import annotations

import contextlib
import io
import pathlib
import re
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
    "crates/codegg-tui/src/app/state/agent.rs",
    "crates/codegg-tui/src/components/dialogs/model.rs",
    "crates/codegg-tui/src/runtime/command_dispatch.rs",
    "src/core/daemon_ops.rs",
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

    def tui_commit_pick_persists(tree: Path) -> None:
        # GP002: the commit-message pick belongs to the Git panel; writing the
        # session's durable selection from it changes what the next turn runs.
        edit(
            tree,
            "crates/codegg-tui/src/app/input.rs",
            lambda text: text.replace(
                "crate::commands::git_panel::set_commit_model(self, model, reasoning);",
                "self.persist_durable_model_selection_with(model.clone(), None);",
            ),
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

    def reconciliation_keeps_stale_display(tree: Path) -> None:
        # M008: without the runtime-identity fallback the previous (stale)
        # model stays on screen when the catalog cannot answer the selection.
        edit(
            tree,
            "crates/codegg-tui/src/app/mod.rs",
            lambda text: text.replace("runtime_identity_label(", "missing_catalog_label("),
        )

    def reconciliation_suffix_matches(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/app/mod.rs",
            lambda text: insert_after_marker(
                text,
                "pub fn reconcile_durable_selection(",
                "        let _first = self.agent_state.models.iter().position(|m| m.ends_with(&selection.model_id));",
            ),
        )

    def stale_selection_overwrites_active(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/runtime/command_dispatch.rs",
            lambda text: text.replace("if active_matches {", "if true {"),
        )

    def durable_resolution_ignores_connection(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/components/dialogs/model.rs",
            lambda text: text.replace(
                "connection_id.as_deref() == Some(connection_id)", "false"
            ),
        )

    def runtime_label_drops_qualification(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/components/dialogs/model.rs",
            lambda text: text.replace(
                "if self.active_connection_count(&kind) > 1", "if false"
            ),
        )

    def favorites_toggle_is_optimistic(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/app/mod.rs",
            lambda text: insert_after_marker(
                text,
                "pub fn toggle_model_favorite(",
                "        self.ui_state.model_favorites = favorites.clone();",
            ),
        )

    def favorites_conflict_skips_reload(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/app/mod.rs",
            lambda text: text.replace("if conflict {", "if false {"),
        )

    def favorites_store_skips_cas(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/approval.rs",
            lambda text: text.replace(
                "expected != current_revision", "expected < current_revision"
            ),
        )

    def favorites_corrupt_row_not_empty(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-core/src/approval.rs",
            lambda text: text.replace(
                "validate_model_favorites(&parsed).is_err()", "false"
            ),
        )

    def favorites_route_missing(tree: Path) -> None:
        edit(
            tree,
            "src/core/daemon_ops.rs",
            lambda text: text.replace(
                "CoreRequest::ModelFavoritesSet {",
                "CoreRequest::ModelFavoritesSave {",
            ),
        )

    def favorite_key_toggles_in_insert(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/components/dialogs/model.rs",
            lambda text: text.replace("&& self.mode == InputMode::Normal", "&& true"),
        )

    def provider_header_does_not_collapse(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/components/dialogs/model.rs",
            lambda text: text.replace(
                "self.toggle_header_collapse(&key);", "self.select_down();"
            ),
        )

    def cycling_chord_types_filter_text(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/components/dialogs/model.rs",
            lambda text: text.replace(
                "self.cycle_all_models();", "self.set_filter('p');"
            ),
        )

    def cycling_chord_uses_ctrl_m(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/components/dialogs/model.rs",
            lambda text: text.replace(
                "crossterm::event::KeyCode::Char('p') => {\n                    self.cycle_all_models();",
                "crossterm::event::KeyCode::Char('m') => {\n                    self.cycle_all_models();",
            ),
        )

    def favorites_extras_missing(tree: Path) -> None:
        edit(
            tree,
            "crates/codegg-tui/src/components/dialogs/model.rs",
            lambda text: text.replace(
                "self.select_model_extras()", "self.empty_model_extras()"
            ),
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
        "the commit-message pick writes the session's durable selection",
        tui_commit_pick_persists,
        1,
        "ModelTarget::CommitMessage branch must not touch the session model",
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
    case(
        "reconciliation keeps the stale display when the catalog lacks the model",
        reconciliation_keeps_stale_display,
        1,
        "must display the runtime identity",
    )
    case(
        "reconciliation suffix-matches the model again",
        reconciliation_suffix_matches,
        1,
        "must not fall back to suffix matching",
    )
    case(
        "a stale selection response overwrites the active display",
        stale_selection_overwrites_active,
        1,
        "must not let another session",
    )
    case(
        "durable resolution ignores connection identity",
        durable_resolution_ignores_connection,
        1,
        "must match connection identity",
    )
    case(
        "runtime identity stops qualifying a multi-connection provider",
        runtime_label_drops_qualification,
        1,
        "qualify the provider only when several connections",
    )
    case(
        "favorites toggle mutates the UI optimistically",
        favorites_toggle_is_optimistic,
        1,
        "must not optimistically mutate",
    )
    case(
        "favorites conflict skips the authoritative reload",
        favorites_conflict_skips_reload,
        1,
        "must reload on a revision conflict",
    )
    case(
        "favorites store skips the revision compare-and-set",
        favorites_store_skips_cas,
        1,
        "must compare-and-set the revision",
    )
    case(
        "favorites corrupt rows stop degrading to empty",
        favorites_corrupt_row_not_empty,
        1,
        "must degrade corrupt favorites rows to empty",
    )
    case(
        "the daemon favorites route is missing",
        favorites_route_missing,
        1,
        "daemon_ops missing ModelFavoritesSet arm",
    )
    case(
        "the f favorite key toggles in Insert mode",
        favorite_key_toggles_in_insert,
        1,
        "must be Normal-mode and unmodified",
    )
    case(
        "Enter on a provider header stops collapsing the group",
        provider_header_does_not_collapse,
        1,
        "Enter on a provider header must toggle collapse",
    )
    case(
        "a cycling chord types into the filter",
        cycling_chord_types_filter_text,
        1,
        "chord handler missing self.cycle_all_models",
    )
    case(
        "a cycling chord uses Ctrl+m (Enter in legacy terminals)",
        cycling_chord_uses_ctrl_m,
        1,
        "must not bind bare Ctrl+m",
    )
    case(
        "the favorites block is not painted before the models",
        favorites_extras_missing,
        1,
        "must paint the notice and pinned favorites before the model list",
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
    print("model-select-convergence self-test ok (22 cases)")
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
    # selection, and the refusal must be reportable. The window covers the
    # CommitMessage and Advisor early-return branches that precede the
    # session path; a 40-line window stopped before the persistence call.
    select_arm = extract_arm(TUI_INPUT, "TuiMsg::SelectModel", 80)
    if "persist_durable_model_selection" not in select_arm:
        failures.append(
            "tui SelectModel arm must persist the choice via "
            "persist_durable_model_selection"
        )
    commit_branch = select_arm.split("ModelTarget::Advisor", 1)[0]
    if "set_commit_model" not in commit_branch:
        failures.append(
            "tui SelectModel ModelTarget::CommitMessage branch must hand the "
            "pick to the Git panel (set_commit_model)"
        )
    if "persist" in commit_branch or "current_model" in commit_branch:
        failures.append(
            "tui SelectModel ModelTarget::CommitMessage branch must not touch "
            "the session model or its durable selection"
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

    # --- M008: truthful model display and daemon-owned favorites ---------
    app_mod_path = ROOT / "crates" / "codegg-tui" / "src" / "app" / "mod.rs"
    app_mod = app_mod_path.read_text()
    reconcile = extract_fn_body(app_mod_path, "pub fn reconcile_durable_selection(")
    if "resolve_durable_catalog_entry" not in reconcile:
        failures.append(
            "App::reconcile_durable_selection must resolve the selection by "
            "connection identity (resolve_durable_catalog_entry)"
        )
    if "runtime_identity_label" not in reconcile:
        failures.append(
            "App::reconcile_durable_selection must display the runtime "
            "identity when the catalog cannot answer (runtime_identity_label)"
        )
    if "ends_with(" in reconcile:
        failures.append(
            "App::reconcile_durable_selection must not fall back to suffix matching"
        )
    stored = extract_fn_body(app_mod_path, "pub fn reconcile_stored_durable_selection(")
    if "matches_session" not in stored:
        failures.append(
            "App::reconcile_stored_durable_selection must only reapply the "
            "selection for its own session"
        )
    set_models_body = extract_fn_body(app_mod_path, "pub fn set_models(")
    if "reconcile_stored_durable_selection" not in set_models_body:
        failures.append(
            "App::set_models must re-converge the durable selection after a catalog refresh"
        )
    turn_arm = extract_arm(app_mod_path, "E::TurnStarted {", 120)
    if "reconcile_stored_durable_selection" not in turn_arm:
        failures.append("App TurnStarted must re-apply the stored durable selection")
    if "self.agent_state.durable_selection = None" not in set_session:
        failures.append(
            "App::set_session must drop the previous session's durable selection"
        )

    dispatch_path = (
        ROOT / "crates" / "codegg-tui" / "src" / "runtime" / "command_dispatch.rs"
    )
    selection_arm = extract_arm(dispatch_path, "TuiCommand::SessionSelectionLoaded", 150)
    for required in (
        "DurableModelSelection::from_dto",
        "reconcile_durable_selection",
        "clear_durable_selection_for_session",
    ):
        if required not in selection_arm:
            failures.append(
                "SessionSelectionLoaded must reconcile the active session's "
                f"durable selection ({required})"
            )
    if "if active_matches" not in selection_arm:
        failures.append(
            "SessionSelectionLoaded must not let another session's response "
            "overwrite the active display"
        )

    dialog_path = (
        ROOT / "crates" / "codegg-tui" / "src" / "components" / "dialogs" / "model.rs"
    )
    dialog_rs = dialog_path.read_text()
    resolve_body = extract_fn_body(
        dialog_path, "pub(crate) fn resolve_durable_catalog_entry("
    )
    for required in (
        "connection_id.as_deref() == Some(connection_id)",
        "names_another_connection",
    ):
        if required not in resolve_body:
            failures.append(
                "resolve_durable_catalog_entry must match connection identity "
                "and exclude a sibling connection"
            )
    label_body = extract_fn_body(dialog_path, "pub(crate) fn runtime_identity_label(")
    for required in ("active_connection_count(&kind)", "qualify(&kind, name)"):
        if required not in label_body:
            failures.append(
                "runtime_identity_label must qualify the provider only when "
                "several connections of the kind are active"
            )
    key_body = extract_fn_body(dialog_path, "fn handle_key(")
    match_idx = key_body.rfind("match key.code")
    chord_idx = key_body.find("if control")
    chord_block = (
        key_body[chord_idx:match_idx] if 0 <= chord_idx < match_idx else ""
    )
    for call in (
        "self.cycle_favorite();",
        "self.cycle_reasoning_shortcut();",
        "self.cycle_all_models();",
    ):
        if call not in chord_block:
            failures.append(
                f"model dialog chord handler missing {call} before mode dispatch"
            )
    if "KeyCode::Char('p')" not in chord_block:
        failures.append(
            "model dialog model-cycling chord must use legacy-safe Ctrl+p "
            "(Ctrl+m is Enter)"
        )
    if "KeyCode::Char('m')" in chord_block:
        failures.append(
            "model dialog must not bind bare Ctrl+m (0x0D is Enter in legacy terminals)"
        )
    if "self.toggle_header_collapse(&key);" not in key_body:
        failures.append("Enter on a provider header must toggle collapse")
    favorite_call = "return self.toggle_selected_favorite();"
    if favorite_call not in key_body:
        failures.append("model dialog f key must toggle the selected favorite")
    else:
        call_idx = key_body.find(favorite_call)
        arm_start = key_body.rfind("KeyCode::Char('f')", 0, call_idx)
        f_arm = key_body[arm_start:call_idx] if arm_start != -1 else ""
        if "self.mode == InputMode::Normal" not in f_arm or "!control" not in f_arm:
            failures.append(
                "the f favorite key must be Normal-mode and unmodified "
                "(Insert types the filter)"
            )
    toggle_favorite = extract_fn_body(dialog_path, "fn toggle_selected_favorite(")
    if "TuiMsg::ToggleModelFavorite" not in toggle_favorite:
        failures.append("toggle_selected_favorite must emit TuiMsg::ToggleModelFavorite")
    render_body = extract_fn_body(dialog_path, "fn render(&mut self, frame: &mut Frame")
    extras_pos = render_body.find("select_model_extras")
    display_pos = render_body.find("display_rows(")
    if (
        "★ Favorites (" not in dialog_rs
        or extras_pos == -1
        or display_pos == -1
        or extras_pos > display_pos
    ):
        failures.append(
            "model dialog must paint the notice and pinned favorites before the model list"
        )

    approval_path = ROOT / "crates" / "codegg-core" / "src" / "approval.rs"
    approval = approval_path.read_text()
    store_start = approval.find("impl ModelFavoriteStore {")
    decode_start = approval.find("fn decode_model_favorites(")
    validate_start = approval.find("fn validate_model_favorites(")
    if (
        store_start == -1
        or decode_start == -1
        or validate_start == -1
        or decode_start > validate_start
    ):
        failures.append("approval.rs missing the ModelFavoriteStore implementation")
    else:
        store_body = approval[store_start:decode_start]
        for required in (
            "crate::storage::begin_immediate(&self.pool)",
            "expected != current_revision",
            "PreferenceError::Conflict",
            "SELECT favorites_json, revision FROM model_favorites",
            "MAX_MODEL_FAVORITES_JSON_BYTES",
            "ON CONFLICT(principal_id) DO UPDATE",
        ):
            if required not in store_body:
                failures.append(
                    "ModelFavoriteStore::set must compare-and-set the revision "
                    f"under BEGIN IMMEDIATE ({required})"
                )
        decode_body = approval[decode_start:validate_start]
        if (
            "return Vec::new();" not in decode_body
            or "validate_model_favorites(&parsed).is_err()" not in decode_body
        ):
            failures.append(
                "ModelFavoriteStore::get must degrade corrupt favorites rows to empty"
            )
        schema_body = approval[validate_start:]
        if (
            "CREATE TABLE IF NOT EXISTS model_favorites (" not in schema_body
            or "MODEL_FAVORITE_SCHEMA_STATEMENTS" not in schema_body
        ):
            failures.append("approval.rs missing the v105 model_favorites schema")
    daemon_ops_path = ROOT / "src" / "core" / "daemon_ops.rs"
    daemon_ops = daemon_ops_path.read_text()
    get_idx = daemon_ops.find("CoreRequest::ModelFavoritesGet")
    set_idx = daemon_ops.find("CoreRequest::ModelFavoritesSet")
    execution_idx = daemon_ops.find("CoreRequest::ExecutionPolicyGet", max(set_idx, 0))
    if get_idx == -1:
        failures.append("daemon_ops missing ModelFavoritesGet arm")
    if set_idx == -1:
        failures.append("daemon_ops missing ModelFavoritesSet arm")
    if get_idx != -1 and set_idx != -1:
        get_arm = daemon_ops[get_idx:set_idx]
        for required in ("ModelFavoriteStore::new(pool)", "authority.principal_id()"):
            if required not in get_arm:
                failures.append(
                    "daemon ModelFavoritesGet must read the principal-scoped store"
                )
        set_arm = (
            daemon_ops[set_idx:execution_idx]
            if execution_idx != -1
            else daemon_ops[set_idx:]
        )
        for required in (
            "authority.principal_id()",
            "expected_revision",
            "preference_conflict",
            "invalid_model_favorites",
            "ModelFavoriteStore::new(pool)",
        ):
            if required not in set_arm:
                failures.append(
                    "daemon ModelFavoritesSet must be principal-scoped "
                    f"compare-and-set with typed errors ({required})"
                )

    toggle_body = extract_fn_body(app_mod_path, "pub fn toggle_model_favorite(")
    for required in (
        "model_favorites_loaded",
        "expected_revision",
        "start_model_favorites_set",
    ):
        if required not in toggle_body:
            failures.append(
                f"App::toggle_model_favorite must send a revision-gated write ({required})"
            )
    if re.search(r"self\.ui_state\.model_favorites\s*=", toggle_body):
        failures.append(
            "App::toggle_model_favorite must not optimistically mutate "
            "ui_state.model_favorites"
        )
    finished_body = extract_fn_body(
        app_mod_path, "pub fn apply_model_favorites_set_finished("
    )
    for required in ("if conflict", "TuiCommand::ModelFavoritesLoad", "Favorites not saved"):
        if required not in finished_body:
            failures.append(
                "App::apply_model_favorites_set_finished must reload on a "
                f"revision conflict ({required})"
            )
    loaded_body = extract_fn_body(app_mod_path, "pub fn apply_model_favorites_loaded(")
    for required in (
        "Favorites unavailable",
        "self.ui_state.model_favorites = favorites",
        "sync_model_favorites_to_dialogs",
    ):
        if required not in loaded_body:
            failures.append(
                f"App::apply_model_favorites_loaded must apply the daemon list ({required})"
            )

    if failures:
        for failure in failures:
            print(f"FAIL: {failure}")
        return 1
    print("model-select convergence guard: pass")
    return 0


if __name__ == "__main__":
    sys.exit(main())
