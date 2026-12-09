# C001 closure — the configuration writer applies a delta and never escalates

Status: **closed** 2026-12-09.
Plan: `plans/implementation/config-declared-connections/001-config-write-authority.md`.
Baseline commit: `9320f2337`. Closure commit: this one.

## 1. What shipped

- `crates/codegg-config/src/config_write.rs`: `ConfigDelta`, `WriteReceipt`,
  `ConfigWriteError`, `apply_delta`, `apply_deltas`, and the private
  `apply_to_path` (read → splice → re-parse → verify → conflict check →
  `write_atomic`).
- Five production call sites moved from `Config::load` → mutate → `save_global`
  to one delta write: `App::persist_theme_selection` (`theme.name`),
  `persist_panel_hotkeys` (`panel_hotkeys`), `persist_panel_placement`
  (`panel_placement` + `panel_layout`, one `apply_deltas`),
  `commit_status_line` (`statusline.segments`),
  `commit_session_panel_sections` (`session_panel.sections`).
- `crates/codegg-config/src/schema.rs`: `write_atomic` became `pub(crate)`, so
  the writer reuses the one crash-safe replace instead of growing a second.
- `scripts/check_config_write_authority.py` with `--self-test`, wired into
  `run_guards()` and CI.
- `docs/writer-disposition.toml`: `module.config_write` root.
- `architecture/config.md` *Write authority*; `docs/configuration.md`
  *Preference changes*.

## 2. Plan amendments made before implementation

- A fifth production `save_global` caller was found (`persist_panel_placement`)
  and added to §3, §5, §6, §7 and §10. The config plan named four.
- `write_atomic` is private to `schema.rs`; §5 now permits that one visibility
  token as the only edit to the file.
- `ConfigLayer` is realised as the existing `ConfigLayerKind` from `paths.rs`
  rather than a new duplicate enum, because the writer and the reader must
  agree on the path and two enums would drift.
- `apply_delta` gained a plural sibling `apply_deltas`, because the panel
  placement and its layout are one preference and must land together.

## 3. WP-A baseline (the defect, reproduced before the change)

Isolated `HOME`, `CODEGG_DAEMON_HOME`, `CODEGG_DATA_HOME` and cwd; a global
`codegg.jsonc` with a `//` comment and `"model": "${C001_SYNTHETIC_SECRET}"`;
a project `.codegg/codegg.jsonc` with `panel_placement: left`; one legacy
theme write through `Config::load` + `save_global`:

```text
WP-A baseline defects: comment_removed=true; project_key_promoted="left";
interpolated_value_written="synthetic-baseline-secret"
```

The reproduction was removed with the defect it documented; the properties it
proved are now asserted in the forward direction by the tests in §4.

## 4. Tests (all in `config_write::tests`)

`inserts_an_absent_member`, `replaces_a_present_scalar_without_touching_its_neighbour`,
`replaces_a_nested_key`, `inserts_beside_a_trailing_comma`,
`keeps_a_line_comment_that_follows_the_edited_member`,
`keeps_a_block_comment_above_the_edited_section`,
`is_not_confused_by_a_brace_inside_a_string`, `writes_two_keys_in_one_delta`,
`never_writes_an_interpolated_value`,
`refuses_a_write_that_would_change_an_unrelated_key`,
`refuses_a_write_that_would_clobber_a_sibling_inside_the_section`,
`refuses_when_the_file_moved_between_read_and_write`,
`creates_the_file_when_the_layer_holds_none`,
`refuses_a_file_it_cannot_parse_instead_of_writing_over_it`,
`a_global_write_leaves_the_project_layer_and_the_variable_alone`.

`cargo test -p codegg-config`: 166 passed, 0 failed.

## 5. Acceptance criteria

| # | Criterion | Evidence |
|---|---|---|
| 1 | a theme change preserves every comment | `keeps_a_line_comment_…`, `keeps_a_block_comment_…`, end-to-end test |
| 2 | a project key stays out of the global file | `a_global_write_leaves_the_project_layer_and_the_variable_alone` |
| 3 | a `${VAR}` reference stays a reference | `never_writes_an_interpolated_value`, end-to-end test |
| 4 | an unnamed key is byte-identical | `replaces_a_present_scalar_…`, `verify_documents` sibling and top-level checks |
| 5 | `save_global` has no production caller | `check_config_write_authority.py` |
| 6 | a file changed between read and write is refused | `refuses_when_the_file_moved_between_read_and_write` |
| 7 | the guard self-test rejects each defect | `--self-test`: three injected defects rejected |

## 6. Commands run (local, not CI)

```text
cargo test -p codegg-config                        166 passed
python3 scripts/check_config_write_authority.py --self-test   all checks pass
python3 scripts/check_config_write_authority.py               all checks pass
python3 scripts/check_writer_disposition.py         73 roots, 19 tools, 40 modules
python3 scripts/check_toast_disposition.py          521 sites across 55 files
python3 scripts/check_comment_budget.py             passed (banked 1626 files)
python3 scripts/check_test_portfolio.py             passed (banked 19123)
python3 scripts/check_test_assertion_quality.py     ok
python3 scripts/check_test_duplication.py           ok
python3 scripts/check_config_merge_coverage.py      ok
python3 scripts/check_config_provenance.py          ok
scripts/verify.sh quick                             146 passed, 0 failed
```

`scripts/verify.sh full` has not been run for this milestone.

## 7. Manifest movements (deliberate, in the same change)

- `docs/comment-budget.toml`: re-banked. The new module contributes 41 comment
  lines; every other touched file was trimmed back under its recorded ceiling
  first, so the global ceilings moved only by what the new module needs.
- `docs/test-portfolio.toml`: banked to 19123 with the reason recorded, for the
  fifteen new tests. No existing test was retired.
- `docs/toast-disposition.toml`: three entries shrank from two `error()` toasts
  to one, because the `Failed to load config` branch each held no longer exists.
  The manifest only shrank.

## 8. Known gap

An `App`-level end-to-end test of `persist_theme_selection` was not written.
`App::new_for_testing` sets `persist_theme_to_config: false` deliberately, and
flipping it inside the TUI suite would mutate the process-global `HOME` and cwd
that other TUI tests read. The property is instead proven end to end at the
layer level by
`a_global_write_leaves_the_project_layer_and_the_variable_alone`, which uses a
real global file, a real project file and a real `${VAR}` with only the writer
in the path, plus the five call-site conversions compiled against that API.
The gap is the App wiring assertion, not the write property.