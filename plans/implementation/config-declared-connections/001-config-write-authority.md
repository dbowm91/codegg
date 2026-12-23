# Config-Declared Connections Milestone C001 — The configuration writer applies a delta and never escalates

Status: ready for handoff
Repository baseline: `1f654c6fc6047cda2bb5a4107ccdaeb12ea036aa` on `feat/auto-20261128-eff72923`

Source roadmap: `plans/subsystems/config-declared-connections-roadmap.md` §7, C001
Long-term requirements: `plans/000-long-term-specification.md` §4.2 (explicit ownership)
Applicable ADRs: `plans/adrs/ADR-0084-config-declared-provider-connections.md` (D3a, D6)
Primary class: **invariant**

Amended 2026-12-09 before handoff, on the handoff investigation's evidence: a
fifth `save_global` caller exists (`persist_panel_placement`), and the atomic
replace is private to `schema.rs`. §3, §5, §6, §7 and §10 carry the widened
scope; §14 records both as resolved rather than open.

## 1. Objective

A configuration write changes exactly the key the caller names, in exactly the
layer the caller names. It preserves the file's comments, its formatting and every
key the caller did not touch, and it never writes an interpolated `${VAR}` value.

One outcome, no schema change, no format change: after this milestone the theme,
panel-hotkey, status-line and session-panel paths stop rewriting the user's whole
configuration.

## 2. Why this milestone is ready

- It has no dependency. It touches `crates/codegg-config` and four TUI call sites
  and nothing in C002 or C003.
- The defect is read at both ends of the chain, so the change is bounded rather
  than exploratory: `load_config_document` interpolates before parsing and
  `save_to` serializes the whole value.
- `write_atomic` already provides the crash-safe replace (staging file, `sync_all`,
  `rename`), so this milestone adds an edit model, not durability machinery.
- The four call sites are enumerated in §3 and all share one shape.

## 3. Current implementation evidence

The chain, by symbol:

1. `crates/codegg-config/src/paths.rs::load_config_document` calls
   `interpolate_env_vars` on the file text **before** `parse_config_document`, so
   the returned `Config` holds expanded values.
2. `crates/codegg-config/src/schema.rs::Config::load` merges every layer and
   returns the merged value.
3. Five call sites load that merged value, set one key and save:
   - `crates/codegg-tui/src/app/mod.rs::App::persist_theme_selection` sets `theme.name`.
   - `crates/codegg-tui/src/commands/panels.rs::persist_panel_hotkeys` sets `panel_hotkeys`.
   - `crates/codegg-tui/src/commands/panels.rs::persist_panel_placement` sets
     `panel_placement` and `panel_layout`. It has no `persist_theme_to_config` gate
     and is reached from `set_panel_placement` and `cycle_panel_placement`.
   - `crates/codegg-tui/src/commands/appearance.rs::commit_status_line` sets `statusline`.
   - `crates/codegg-tui/src/commands/appearance.rs::commit_session_panel_sections`
     sets `session_panel.sections`.

   `commit_status_line` and `commit_session_panel_sections` also write the same
   selection into the session-preferences store through `app.preferences` before
   the config branch. That second store is out of scope and must keep working.
4. `crates/codegg-config/src/schema.rs::Config::save_global` resolves the **global**
   path and `save_to` writes `serde_json::to_string_pretty(self.clone())` through
   `write_atomic`.

Three consequences follow, and each is a defect this milestone removes:

- **Comments are destroyed.** Plain JSON is emitted, so every `//` line a user
  wrote is gone after one preference change.
- **Layers are promoted.** The merged value is written to the global file, so a
  project or system setting becomes a user-wide default that applies to every
  other project.
- **A secret can be written back in plaintext.** `interpolate_env_vars` expanded
  `${VAR}` before parsing, so the merged `Config` holds the expanded value and
  `save_to` persists it. `docs/configuration.md` recommends `${VAR}` as the way to
  keep a secret out of the file, and this path puts it back. ADR-0084 D3a draws
  the line this milestone enforces: a key the user writes is accepted, and a key
  the daemon writes on the user's behalf is the escalation to remove.

`persist_theme_to_config` gates the config-writing branch. It is `true` in the real
constructor and `false` only in the test constructor, so every real run takes it.

## 4. Invariants that must not regress

- `write_atomic` stays the only replace mechanism; a writer never truncates in
  place.
- A write targets one named layer. It never writes a second layer, and never the
  merged value.
- Comments, member order and the file's existing syntax survive an edit.
- No interpolated value is ever persisted. A `${VAR}` reference in the file stays a
  reference.
- A failed or conflicting write leaves the previous file byte-identical.
- A key the caller did not name is not rewritten, reordered or re-indented.

## 5. Scope

In: a delta writer in `crates/codegg-config`; the five TUI call sites; conflict
detection; a structural guard; the writer-disposition entry; the documentation of
the write authority.

Also in, as the single permitted change to `crates/codegg-config/src/schema.rs`:
`fn write_atomic` becomes `pub(crate) fn write_atomic`, so the writer reuses the
repository's one crash-safe replace instead of growing a second one. No other
edit to that file is in scope.

Out: the connection schema (C002); any `/connect` change (C003); a YAML writer
(C002); changing the reader's interpolation order (it is correct for reads — only
the write path is wrong); `Config::save`/`save_global`'s public signatures are not
widened to accept a delta — a new type owns that.

## 6. Required production changes

**Core (`crates/codegg-config`).** A new `ConfigWrite` surface:

- `ConfigLayer` — the target layer (`Global`, `Project`), resolved through the same
  functions the reader uses, so a write and a read agree on the path.
- `ConfigDelta` — one key path plus a typed value. The set this milestone needs is
  small and closed: `theme.name` (string), `panel_hotkeys` (string map),
  `panel_placement` (string), `panel_layout` (string map), `statusline` (object),
  `session_panel.sections` (string array). Keep the map and array forms as real
  document values, not pre-serialized JSON handed to the splicer, so the
  verification step compares document values.
- `apply_delta(path, delta) -> Result<WriteReceipt, ConfigWriteError>`: read the
  file text, splice the value's span (string- and comment-aware), re-parse, verify,
  then `write_atomic`.

The splice must not re-serialize the document. The implementation locates the
span of the existing member value, replaces that span, and otherwise inserts the
member after the containing object's last member. It never reformats a neighbour.

**Verification after every splice.** Re-parse the result with the existing
`parse_config_document` and require two facts before writing: the targeted key
decodes to the intended value, and every other top-level key's document value is
unchanged from the pre-edit document. A failure is a refused write, not a repaired
one — nothing is written.

**Frontend.** Each of the four call sites replaces
`Config::load` → mutate → `save_global` with one `apply_delta` call. The
user-visible behaviour is unchanged except that the file is no longer damaged; the
existing toast on failure is kept and its text names the failure.

**Guard.** `scripts/check_config_write_authority.py` (with `--self-test`):

- `Config::save` and `Config::save_global` have no production caller outside the
  writer's own module.
- No production path constructs a `Config` from `Config::load` for the purpose of
  writing it.
- The guard reads Rust through `scripts/rust_test_scan.py`, never a regex over
  source.
- The self-test injects each defect (a reinstated `save_global` call site, a
  writer that writes a second layer) and proves the guard rejects it.

**Writer disposition.** `docs/writer-disposition.toml` gains an entry for the
configuration-file writer root with its disposition. The manifest is edited with
the code change, keyed by path and symbol, and is never edited to make a guard
pass.

## 7. Ordered work packages

**WP-A — Reproduce.** Demonstrate each of the three consequences against an
isolated home: a config with a comment, a project-layer key and an `${VAR}`
reference; run a theme change; show the comment gone, the project key promoted and
the variable expanded. This is the baseline that must fail.

**WP-B — The edit model.** `ConfigLayer` resolution, `ConfigDelta`, and the
string- and comment-aware span splicer, with unit tests over: an absent key, a
present scalar, a nested key, a table with a trailing comma, a member followed by
a line comment, and a `}` inside a string.

**WP-C — Verify-then-write.** The re-parse comparison, `write_atomic` reuse, and
the typed conflict error. Tests: a splice that changes a neighbour is refused; a
file modified between read and write is refused.

**WP-D — Call sites.** The five TUI paths, one commit each or one commit with five
clearly separated hunks, with the theme path's end-to-end test.

**WP-E — Guard and disposition.** `check_config_write_authority.py`, its
`--self-test`, its wiring into `run_guards()`, and the
`docs/writer-disposition.toml` entry.

**WP-F — Docs.** `architecture/config.md` gains a *Write authority* subsection
naming the writer, the layer rule and the never-escalate rule;
`docs/configuration.md` stops implying that a preference change rewrites the file
verbatim.

## 8. Failure, cancellation, restart, contention

- **Contention.** A hand edit and a daemon write can race. The writer records the
  file's content digest when it reads, re-reads immediately before
  `write_atomic`, and refuses with a typed conflict if the digest moved. A refusal
  is reported to the surface that asked; it is never retried blindly.
- **Cancellation.** The write is synchronous and short. A cancelled caller cannot
  leave a partial file because the only mutation is the atomic rename.
- **Restart.** No state is carried across a write; a restart re-reads the file.
- **A malformed file.** The writer refuses to edit a file it cannot parse, rather
  than writing over it. The refusal names the parse error, which is also the fix
  for the current `load_or_default` silence.

## 9. Compatibility and migration

No format change and no schema change. An existing `.jsonc` file keeps its syntax
and its comments. A file that lacks the key gains one member. A `.json` file keeps
plain JSON. No user action is required, and a rollback is a code revert because the
file never changed shape.

## 10. Required tests

- **Focused:** the splicer's six unit cases (§7 WP-B); the verify-then-write
  refusal; the conflict refusal.
- **Integration:** each of the five call sites writes only its key — asserted by a
  before/after document comparison, not by a string match. `persist_panel_placement`
  writes two keys in one delta and the comparison must show both changed together
  and nothing else.
- **End to end:** one isolated `HOME`, a `codegg.jsonc` containing a comment, a
  project layer and `${VAR}`; a theme change; then assert the comment is present,
  the global file contains no project key, and the file still reads `${VAR}`.
- **Regression:** the baseline from WP-A must fail before the change and pass
  after. A test that passes on the baseline does not discharge this milestone.
- **Guard:** `--self-test` for `check_config_write_authority.py`.

## 11. Required verification commands

```bash
cargo test -p codegg-config
cargo test -p codegg-tui --test tui_render -- theme
python3 scripts/check_config_write_authority.py --self-test
python3 scripts/check_config_write_authority.py
python3 scripts/check_writer_disposition.py
scripts/verify.sh quick
```

`scripts/verify.sh full` before a commit.

## 12. Documentation updates

- `architecture/config.md` — a *Write authority* subsection: one writer, one layer,
  delta only, never interpolated.
- `docs/configuration.md` — what a preference change does and does not touch; the
  `${VAR}` guarantee stated as a guarantee.
- `docs/writer-disposition.toml` — the writer root entry.

## 13. Acceptance criteria

1. A theme change preserves every comment in the file it edits.
2. A theme change leaves a project-layer key out of the global file, and the
   project value still applies in that project.
3. A `${VAR}` reference in the file is still a reference after a preference change,
   and the environment value never appears on disk.
4. A key the caller did not name is byte-identical after the write.
5. `Config::save_global` has no production caller outside the writer.
6. A file modified between read and write is refused, and the file is unchanged.
7. The guard's `--self-test` injects each defect and rejects it.

## 14. Stop conditions

- The splicer cannot preserve a construct the repository's own example files use.
  Report the construct rather than narrowing the example.
- Preserving comments appears to require a new dependency. Report it: that is an
  ADR-shaped decision, not a milestone detail.
- ~~A fifth production caller of `save_global` appears that is not one of the
  four.~~ **Resolved 2026-12-09:** the fifth is `persist_panel_placement` and §3
  and §6 now cover it. A *sixth* caller is still a stop condition; report it
  before converting five of six.
- The acceptance test for criterion 3 cannot be written without a real secret.
  Use a synthetic variable and report the limitation; never place a real key in a
  test.

## 15. Closure evidence required

- The WP-A baseline transcript showing all three defects.
- Test names and results for §10, with the guard's `--self-test` output.
- `scripts/verify.sh quick` and `scripts/verify.sh full` results, labelled local.
- The before/after files for criterion 1–4, stored as a receipt under
  `plans/closure/config-declared-connections/`.

## 16. Handoff notes

`save_global` is deliberately left in place and unused rather than deleted in this
milestone: it is a public surface of `crates/codegg-config`, and removing it is C005
work once no caller remains. The guard proves the absence, which is the property
that matters.

`strip_jsonc_comments` in `crates/codegg-config/src/paths.rs` already demonstrates a
string- and comment-aware scan, including the `escape_next` handling. Reuse its
approach for span location rather than inventing a second scanner; do not reuse the
function itself, because it drops comments and the writer must preserve them.

The reader's interpolation order is correct and must not change: expanding before
parsing is what makes `${VAR}` work in a value position. Only persisting the
expanded result is wrong.
