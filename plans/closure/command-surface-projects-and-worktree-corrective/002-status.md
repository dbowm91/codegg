# M002 — `/models-refresh` folded into `/models refresh`: implemented, awaiting owner acceptance

Status: **implemented — awaiting owner acceptance.** Branch `feat/auto-20261128-eff72923`,
commit `8f9079dc4`. Not self-closed.

## Requirement-to-evidence matrix

- **One command, two forms.** `models_refresh` is deleted; `/models` gains a second form
  (`form: "refresh"`, `DaemonEffect`, `CommandExecute`, summary "Refresh the model list").
  The descriptor's own `kind` stays `FrontendEffect` because its default form is one, and
  its `capability` had to become `Some(CommandExecute)` — the ownership guard refuses a
  descriptor with a daemon-effect form that names no daemon capability. Catalog version
  14 → 15, pin test updated with the previous value recorded in place; identity count
  90 → 89 at the two sites that assert it.
- **The effect key moves; the wire does not.** `("models_refresh", "")` →
  `("models", "refresh")` in `src/core/daemon_commands.rs` (arm and `EFFECT_TABLE`
  row). `CoreRequest::ModelsRefresh`, its JSON body, `authorization/policy.rs`,
  `audit_instrumentation.rs`, the provider wire test and
  `session_selection::dispatch_models_refresh` keep their names: a wire symbol is not a
  command spelling, and renaming it would be a protocol change this milestone does not
  make.
- **Each form keeps its own effect.** The TUI's row became
  `CommandAction::Builtin(BuiltinSlashAction::Models)`; the arm uses
  `command_route::split_form("models", argument)` — bare opens `OpenModelsDialog`,
  `refresh` calls `dispatch_models_refresh`, anything else prints
  `Usage: /models [refresh]`. Test `the_models_fold_gives_each_form_its_own_kind`
  asserts the bare form opens the dialog and issues no command while `refresh` reaches
  the daemon as `("models", "refresh", "")`.
- **Observer authority unchanged.** `app/state/observe.rs` gained one folded arm
  (`"models" => Some(form == "refresh")`) and lost the old spelling; the set of
  observable effects is the same.
- **The route test's coverage moved rather than shrank.** `MIGRATED` moved to the System
  family as `("models","refresh","System")`; the Provider family was repointed to
  `("advisor","","Provider")` and its test to `dispatch_advisor_status`, because
  `/advisor` is a real Provider-domain daemon effect the TUI dispatches.

## Defect found in this milestone, repaired in M004

Three of `check_command_catalog_ownership.py`'s self-test injections anchored on
`/models-refresh`'s catalog name, TUI row and description. The fold removed all three,
so `--self-test` raised `AssertionError` and none of its cases ran — while normal mode
stayed green, because normal mode never names a retired spelling. M004 re-anchored the
injections on catalog structure and repaired the fourth. Recorded here because this is
the milestone that broke it.

## Commands run

```
cargo test -p codegg-core --lib -- command_catalog command_tree  # 8 + 13 passed
cargo test -p codegg-tui --lib                                  # 3354 passed, 1 ignored
cargo test --lib -- the_effect_table_is_closed                   # passed
python3 scripts/check_command_catalog_ownership.py               # clean (without --self-test)
python3 scripts/check_frontend_action_set.py                     # clean
cargo fmt --all && git diff --check                             # clean
```
