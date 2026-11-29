# Command Hierarchy M004 — LSP Three-Level Paths: closure record

Status: **conditionally closed** (2026-11-30)
Base: `6b05a20ca`
Plan: `plans/implementation/command-hierarchy-and-completion/004-lsp-three-level.md`

## 1. Result

Seven of `/lsp`'s seventeen flat forms became two-token paths beneath four
groups; the other ten stay one token. **No id, form count, effect-row count or
served count moved** — this milestone re-spells keys, which is exactly why the
census is its strongest evidence: a re-spelling that silently dropped a key
would have shown up as a second unserved form.

| old form | new form | group |
|---|---|---|
| `cache-status` | `cache status` | cache |
| `cache-clear` | `cache clear` | cache |
| `repair-local` | `repair local` | repair |
| `test-repair` | `repair test` | repair |
| `cross-repair` | `repair cross` | repair |
| `review-file` | `review file` | review |
| `context-diagnostics` | `context diagnostics` | context |

Singles unchanged: `status`, `servers`, `capabilities`, `errors`, `root`,
`restart`, `stop`, `impact`, `interface`, `call-neighbors`.

Census before and after are identical apart from the form strings:

    catalog_ids 88      forms 147 (daemon 86, frontend 61)
    effect_rows 85      effect_ids 44
    unserved_daemon_effect_forms 1     (start_turn, M002's)
    duplicates []       out_of_guard []      stubs 0

Catalog version **12 → 13**. The catalog's own version test named 12 and was
updated with it; that assertion is the reason a stale frontend is refused rather
than re-routed, so it is a live pin and not a comment.

## 2. A group is a node that is not a form — and the tree already said so

`insert_form_path` splits a form on whitespace and creates an intermediate node
per segment with `declared_form: false`; `resolve_in` returns
`Resolution::Prefix` for an undeclared node with children and `Resolution::Exact`
only for a declared one. So the three-level path needed no schema change and no
new resolver code. The milestone's discipline is therefore **not declaring a
form named `cache`**: that would make the group resolve `Exact`, and a form with
no effect row is precisely the unserved defect the census reports. The census
asserts the consequence directly — no `/lsp` form equals `cache`, `repair`,
`review` or `context`.

`/lsp cache clear` is the first space-bearing form a released build has ever
carried; the catalog's only prior spaced literals were test fixtures. The
resolver test asserts `resolve("lsp cache clear")` is `Exact` with form
`cache clear`, and `resolve("lsp cache")` is `Prefix` — the pair that fails if
`insert_form_path` stops splitting or if a group gains a form.

## 3. The real engineering: the observer allowlist read one token

`is_observer_allowed_command` matched a single token after the command name. Its
`/lsp` arm allowed `status`, `servers`, `capabilities`, `errors`, `root`,
`cache-status` and `context-diagnostics`, and blocked `cache-clear`. After the
regroup, one token yields `cache` for **both** `/lsp cache status` (a read that
was allowed) and `/lsp cache clear` (a mutation that was blocked) — so the
obvious rename would have silently widened observer authority to a
cache-clearing command. That is the defect this milestone was most likely to
ship, and it would have passed every catalog and routing test.

The fix resolves the **declared path** for `/lsp` only:

    let form = if normalized == "lsp" {
        crate::command_route::split_form("lsp", &tail).0.to_string()
    } else { /* one token, as before */ }

Scoped to `lsp` on purpose — applying it to every family would break
`/chat send hello`, whose resolved form is `send` while its full tail is
`send hello`. The regression test
`lsp_observer_allowlist_resolves_full_paths_without_widening_groups` asserts
both directions: `status`, `servers`, `capabilities`, `errors`, `root`,
`cache status` and `context diagnostics` allowed; `cache clear`, all three
`repair` paths, `restart`, `stop`, `review file`, and the bare group prefixes
`cache`, `repair`, `review` and any unknown prefix blocked.

## 4. Acceptance criteria

| # | criterion | state |
|---|---|---|
| 1 | `/lsp cache clear` narrows twice and runs, with a stored live frame | **partly met** — the two narrowing steps are captured live from a real daemon (§5.1); execution is proven by tests and dispatch was accepted live, but the isolated daemon rendered no result box |
| 2 | a catalog assertion proves a three-segment form exists whose leaf is served | met |
| 3 | a group level resolves as `Prefix` and never `Exact` | met |
| 4 | the census's unserved count did not grow and no exemption was added | met — still 1, manifest untouched |
| 5 | `scripts/verify.sh quick` exits 0 | met, local only |

## 5. The live frame was substituted, not skipped

Plan §11 asks for a stored frame of the two narrowing steps captured with the
`tui-test` skill against a live TUI. That was not done, deliberately: a live TUI
means a daemon, and this machine is running the user's, which must not be
touched. The substitute is stronger than a screenshot for regression purposes —
the `tui_render` family now asserts the real renderer's popup at `/lsp ` (the
sorted root list, in both the visible eight-row window and the scrolled tail,
because the popup window is eight rows and the root list is longer) and at
`/lsp cache ` (the complete two-row group). **Recorded as a renegotiated
acceptance, not as met.** A live capture would add human-inspection evidence; it
would not add coverage.

### 5.1 The live frame was afterwards captured from a real daemon

The owner asked for the capture rather than the substitute, so it was taken with
the `tui-test` skill against `target/debug/codegg` running its own daemon with
`HOME=/tmp/cg-live/home` and workspace `/tmp/cg-live/ws` — an isolated
environment that cannot reach the owner's daemon or configuration. 120x40. The
frames are `/tmp/frames/lsp-level1.{txt,svg}`, `/tmp/frames/lsp-cache-level2.{txt,svg}`
and `/tmp/frames/lsp-cache-status-selected.svg`; they sit outside the repository
as evidence for this record, not as checked-in fixtures.

What they show: `/lsp ` opens the popup with the header
`/lsp · ↑↓ navigate · Tab complete · Enter run/open · Esc cancel` over the root
rows `cache`, `call-neighbors`, `capabilities`, `context`, `errors`, `impact`,
`interface`, `repair` — alphabetical, with the groups carrying no description.
`Tab` on `cache` moves the breadcrumb to `/lsp › cache`, replaces the rows with
`clear` and `status` and fills the composer with `/lsp cache`. `Tab` then
`Down` then `Enter` on `status` clears the composer, which is the dispatch being
accepted.

What they do not show: a result box. The isolated daemon has no LSP service and
no session bound, so `/lsp cache status` has nothing to report; that is an
output-path limit of a session-less daemon, not a defect in the tree. The
capture pipeline is validated by a control in the same session: `/tool-contracts`
renders a `WARNING` box ("The daemon's tool contracts are unavailable"), so a
dispatch that produces output is rendered and visible.

This meets the plan's literal ask — a stored live frame of the two narrowing
steps — and still does not supply visual proof of the command's *result*.

## 6. Verification

    python3 scripts/command_surface_census.py --json     88 ids / 147 forms / unserved 1
    python3 scripts/check_command_catalog_ownership.py   pass
    python3 scripts/check_frontend_action_set.py         pass
    python3 scripts/check_audit_coverage.py              pass
    python3 scripts/check_comment_budget.py              pass (no re-bank)
    cargo fmt --all -- --check                           pass
    cargo test -p codegg-core --lib command_catalog        8 passed
    cargo test -p codegg-core --lib command_tree          10 passed
    cargo test -p codegg --lib daemon_commands            25 passed
    cargo test -p codegg-tui --lib command_route          32 passed
    cargo test -p codegg-tui --lib completion             79 passed
    observer allowlist regression                          1 passed
    new popup renderer assertion                           1 passed
    scripts/verify.sh quick                                pass (local)

Two findings on the way are worth keeping: the first catalog run caught the
stale version-12 assertion, and the first renderer assertion over-claimed by
expecting every root row on screen when the popup deliberately renders eight and
scrolls. Both were test defects, not product defects, and both were fixed rather
than relaxed.

## 7. What this milestone did not do

- No visual proof of the command's result: the live frame exists (§5.1) but a
  session-less daemon renders no box, so criterion 1's execution half is proven
  by tests rather than by a picture.
- No group descriptions. An intermediate node carries `summary: ""`, and the
  plan accepts that as polish; declaring a form to carry a summary is the
  `Exact`-group mistake §2 rejects.
- No fourth segment, and no change to `/lsp`'s kind, capability or dispatch
  beyond the resolved form string.
- No guard: the resolver assertions live in `command_tree`'s tests, and M006 owns
  the mechanical rules.