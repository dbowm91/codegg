# Command Surface and Dialog Management — Live Receipts

Status: closed

Source subsystem roadmap: `plans/subsystems/command-surface-and-dialog-management-corrective-addendum.md` §7
Repository baseline reviewed: `0dd6274e0` (2026-12-01)

## 1. How these receipts were taken

The receipts are **live terminal runs**, not render fixtures. Each one drives the
real `target/debug/codegg` binary through the `tui-test` CLI over the
`xtermjs` backend at 150×45, and each is a screenshot of a real terminal.

The run used an **isolated lane** rather than the owner’s live daemon. The
lane sets `HOME`, `CODEGG_DATA_HOME`, `CODEGG_DAEMON_HOME`,
`CODEGG_TUI_CONFIG`, `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `XDG_CACHE_HOME`
to a private directory under `/tmp`, so the owner’s running daemon is neither
read nor disturbed. The lane’s repository is a fresh `git init -b main` with
one commit.

Two lanes were used. The first, `/tmp/codegg-receipt-cscd`, carried the
`/models`, `/themes` and `/statusline` receipts. The second,
`/tmp/codegg-receipt-persist`, carried the **persistence** receipts, because
that claim needs a lane whose global config file starts empty — the first
lane’s had already been written to.

The lane was necessary for a concrete reason: the owner's live daemon serves
catalog version **18**, and the tree is at **20**, so the daemon refuses the
stale catalog (`REFUSAL_STALE_CATALOG`). The lane runs a daemon that matches
the tree. The owner's daemon was **not** restarted or stopped.

One pre-existing banner is present in the lane and is **not** from this line:
`run_store_unavailable`, recorded in
`plans/closure/tui-workspace-and-panel-surface-corrective/m009-m010-receipt.md`.
The sidebar's "not a git repo" is a consequence of it — the lane repository is
a clean Git repository on `main`, verified with `git status`.

## 2. The receipts

| Receipt | What it shows |
|---|---|
| `receipts/m007-footer-before.svg` | **The defect, live.** The footer rendered `build` (the agent segment) *and* `agent build` (the raw `agent:build` chip leaking through the activity segment). This is the receipt that found the defect; no unit test could. |
| `receipts/m007-statusline-box.svg` | `/statusline` open: a **live preview** line at the top, the `LEFT` / `MIDDLE` / `RIGHT` slot groups, per-row `[x]` / `[ ]` checkboxes, `·` on the pinned rows, and the hint `space toggle · J/K move · enter save · esc cancel · i filter`. |
| `receipts/m007-statusline-reorder.svg` | `J` on the Agent row moved the preview from `idle  repo  build  default  ↓0 ↑0` to `idle  repo  default  build  ↓0 ↑0` — the preview follows the edit before it is committed. |
| `receipts/m007-statusline-toggle.svg` | `space` on Directory flipped `[ ]` to `[x]` and the preview immediately gained `/private/tmp/codegg-receipt-cscd/repo`. |
| `receipts/m007-persist-toggle.svg` | The persistence lane: the Directory row ticked in the live box, the preview line carrying `/private/tmp/codegg-receipt-persist/repo` before the commit. |
| `receipts/m007-persist-restart.svg` | **The selection survived a restart.** The binary was closed and started again against the same lane; the footer came back with the Directory segment already in it. |
| `receipts/m001-models-empty.svg` | `/models` opens on the M001 truth ladder and says so on screen: `No models — connect a provider first (/connect), then /models refresh`. The bottom edge carries the M002 verbs `Esc close · i filter · ↑/↓ navigate · Ctrl+↑/↓ page · Enter select · Tab configure`. |
| `receipts/m001-models-filter.svg` | `i` then `gpt` → `filter: gpt` and `(no matches)`. The lane has no provider configured, so no model matches — and the box says so rather than pretending. |
| `receipts/m006-themes.svg` | `/themes` is a plain list of names: no hex codes, no filled chips. The hint reads `Esc cancel · j/k/↑/↓ navigate · Enter apply · i filter`, and after a move it reads `Esc revert · j/k/↑/↓ preview · Enter commit · i filter`. |
| `receipts/m006-themes-filter.svg` | `i` then `cat` → `search cat_`, narrowing the list to the three Catppuccin themes. |
| `receipts/m004-agents-panel.svg` | Bare `/agents` opens the **management panel**: rows carry `worktree` / `global` / `default` origin badges plus `subagent` and `disabled`, and the footer publishes the key map `⇧Q leave · jk move · g/G ends · a new · e edit · d delete · s scope`. Section 7 tells the story of this row: it was empty until a defect was fixed. |
| `receipts/m004-agents-disabled.svg` | `d` then `d` on the built-in `build` wrote a global `disable = true` override. The row now reads `global default disabled` and the footer changed to `d re-enable · r restore` — **without a restart**. |
| `receipts/m004-agents-reenabled.svg` | One more `d` removed the override. The badge is back to `default default`, the footer back to `d disable`, and the override file is gone from disk. |
| `receipts/m004-agents-scope-question.svg` | `a` asks `create new-agent where?` with all three scopes and a note under each; `project` explains itself: `the project primary checkout is not known in …`. |
| `receipts/m004-agents-scope-move.svg` | `s` asks `move reviewer where?` and marks the current scope: `worktree — current — this checkout`. |
| `receipts/m004-agents-scope-moved.svg` | The move committed: `reviewer.toml` left `repo/.codegg/agents/` and appeared in the global agent root, and the row badge became `global`. |
| `receipts/m005-advisor-status.svg` | `/advisor status` answers with its **scope** (`project primary checkout`), the effective state (`off`), the reason (`no advisor model is configured for this checkout`), the fix, and the forwarding disclosure. |
| `receipts/m005-advisor-on-refused.svg` | `/advisor on` refuses rather than enabling something that cannot run: `no advisor model is configured for this checkout; run /advisor and pick a model`. |
| `receipts/m005-advisor-picker.svg` | Bare `/advisor` opens the model box titled **`Advisor Model`** — the same box as `/models`, asked a different question — with the M002 verbs on its bottom edge. |
| `receipts/m005-advisor-off.svg` | `/advisor off` reports `Cleared: removed 0 advisor preference row(s) from this checkout` and repeats the scoped status. Zero is the honest count: the lane had none to remove. |

## 3. What the receipts proved that tests could not

**The wrap.** From the top of the `/themes` list one `k` reaches
`Booberry` — the last entry — and from the last entry one `j` reaches
`broc` — the first. That is `ScrollPolicy::Wrap` doing what the plan said,
observed in a real terminal rather than asserted about.

**The duplicate.** The footer-before receipt is the reason the chip-ownership
rule is derived instead of listed. The hand-kept list of the tags the activity
segment must not render omitted `agent`, and **no unit test could see it**
because the fixture carried no `agent:` chip. The receipt could. The rule is
now `chip_is_owned(tag, facts)`: a segment owns the ids the `SPECS` table
lists, and the status owns the word it is currently speaking.

**The live footer after the fix.** The same row reads
` idle   repo  build  default ... ↓0 ↑0` — one `build`, no `agent build`.

**The committed selection.** `Enter` committed, and the live footer became
` idle   repo  /private/tmp/codegg-receipt-cscd/repo  default  build ... ↓0 ↑0`
— the Directory segment the toggle switched on, in the position the reorder
moved it to.

**The selection surviving a restart.** In the persistence lane the first run
read ` idle   repo  build  default ... ↓0 ↑0` — the Directory segment was
**not** there. After the toggle and the commit it read
` repo   idle  /private/tmp/codegg-receipt-persist/repo  build  default ... ↓0 ↑0`.
The binary was then **closed and started again** against the same lane, with
no manual action, and the footer came back as
` repo   idle  /private/tmp/codegg-receipt-persist/repo  build  default ... ↓0 ↑0`
— the same row. That is the whole claim: the selection is persisted globally,
and it comes back on its own.

## 4. The gap this set of receipts found — and closed

The receipt found a defect the plan did not name: **the committed selection
was not persisted in socket mode.** `user_preferences` was empty after `Enter`.
The cause is a chain of four facts:

1. `crates/codegg-cli/src/main.rs` passes `user_prefs = None` in socket mode;
2. `App::set_preferences` ignores the preference store in `AppMode::RemoteCore`;
3. `commit_status_line` therefore wrote nothing; and
4. `apply_persisted_preferences()`, which calls `restore_status_line`, runs
   only in non-socket mode.

The repair follows the **theme**, which solves the same problem the same way:
the selection is mirrored into the **global config**
(`Config::save_global()`), the config seeds the selection at startup, and the
SQLite row wins when it is present. There is still no daemon request, no
protocol change and no authorization surface. See the plan’s §17.3.

**The gap is closed, and the repair was verified against a restart.** The
persistence lane’s global config file carries a `statusline` section whose
`segments` list includes `cwd`, and the binary — closed and started again
against the same lane, with no manual action — came back with the Directory
segment in the footer. The `user_preferences` table in that lane is still
**empty**, and that is the expected state rather than a failure: socket mode
has no preference store, so the config file is the only place the selection
can live. The fix is the config mirror, exactly as §17.3 describes.

## 5. What these receipts do not show

- **No live provider.** The lane has no provider configured, so the `/models`
  receipt shows the **fallback** ladder and the empty-list message. That is the
  honest state of that lane, not a defect.
- **No multi-platform run.** Every receipt is macOS. The Windows and Linux
  surfaces of this line are unchanged and are not claimed.
- **The user’s own daemon was never restarted**, so the receipts say nothing
  about what the owner’s running daemon will show until it is restarted on
  this tree.
- **The persistence receipt reads the config file, not the database.** In
  socket mode `user_preferences` stays empty by design, so the database was not
  the evidence and was not used as one.

## 6. The verification evidence

The live receipts above are the *product* evidence. The *verification*
evidence — the gate's measured counts and the baseline comparison behind
every classified finding — is a separate receipt:

[`receipts/verification-evidence.md`](receipts/verification-evidence.md).

It records `scripts/verify.sh full` as **exit 100** with the reason stated:
the whole-workspace sweep under the `ci` profile ran **18294 tests with 0
failures**, and the only failures anywhere in the gate are the six
`lsp_completion_trajectory` tests, which the baseline `0dd6274e0` reproduces
**identically** in a target CI never builds. The raw nextest logs are local
run artifacts and do not travel with the repository, so every count a
reviewer needs is written down in that receipt.

## 7. The M004 and M005 receipts, and the defects they found

These receipts were taken in two further lanes, `/tmp/codegg-receipt-agents` and
`/tmp/codegg-receipt-advisor`, with the same isolation and the same 150-column
`xtermjs` backend. They are not a formality: **the panel receipt was empty the first
time it was taken**, and that is the only reason two defects were found.

**The key map was never published.** `j` moved the cursor, so the panel clearly had
the keyboard — and the composer row above the input carried no verbs at all.
`SidePanelHost::composer_hints` matched Session, Chat, Terminal and Help, then
searched the *hosted* boxes for everything else; the Agents panel is `is_bespoke`, so
it fell through to a lookup that could not contain it and the row was always `None`.
The panel's own `composer_hints` had been written, tested and unreachable.

The panel-level test that existed — `the_footer_names_the_keys_that_are_dispatched` —
called `composer_hints` on the panel directly, so it asserted the *content* of a line
that no frame ever drew. It passed throughout. The regression test is therefore
host-level (`a_focused_agents_panel_publishes_its_key_map`), and it fails with the
arm removed.

**A create left the file attached, so the panel could not undo its own write.** The
`d` then `d` on `build` wrote the global override and the toast said so, and the next
`d` — the one that re-enables — was refused: `this global agent is open in the
editor — close it before deleting`. `DocumentCreate` attaches whatever it creates,
which is right for the editor's new-file flow and wrong for a surface writing a file
it never opens. The receipt that says "Re-enabled `build`" while the file is still on
disk is the defect stated in two lines.

**The rows were a snapshot.** Even once the delete succeeded, the panel kept showing
the state it had loaded: the roster the model sees was refreshed and the rows the
owner sees were not. `reload_agents_rows` now moves both projections of the one
registry together, and the disabled badge appears and disappears live.

The M005 receipts carry a lane limitation worth naming rather than hiding.
`/advisor on` and `/advisor model` need a wire-resolved model, and these lanes have
no provider, so `on` refuses — correctly, and that refusal is the receipt for the
rule. The cross-checkout restart receipt plan 005 section 15 asks for was **not**
produced; `005-advisor-per-checkout-status.md` section 3 says so plainly and names
the tests that cover the same behaviour.

These receipts account for **three** defects. A fourth could not have come from a
screenshot: the asset snapshot had been narrowed to `list_selectable()`, which drops
every subagent and every `hidden` agent from the roster the **model** is told about. The
full sweep found it and it is recorded in `004-agents-management-surface-status.md`
section 1 and `receipts/verification-evidence.md` section 5 rather than here — the panel
drew correctly the whole time.
