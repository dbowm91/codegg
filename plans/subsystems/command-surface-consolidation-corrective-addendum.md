# Command Surface Consolidation Corrective Addendum

Status: proposed

Repository baseline: `77f32ebe` (2026-11-28), tip of
`origin/feat/auto-20261126-cae46b00` in the audit worktree.

Long-term references:

- `plans/000-long-term-specification.md` — the command-catalog ownership clause and the
  invariant that the daemon catalog is the single definition of what commands exist.
- `plans/001-terminology-and-domain-model.md` — the `### Command` entry: a command is a
  catalog identity, not a display string.
- `plans/002-long-term-roadmap.md` — the phase this workstream serves.

Related ADRs (constraints, not reopened):

- `plans/adrs/ADR-0052-cross-frontend-command-execution-ownership.md` — accepted
  2026-10-24. The daemon owns the catalog and executes daemon-effect forms; each frontend
  dispatches frontend-effect forms.
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md` — the LSP
  command and runtime-control surface.
- `plans/adrs/ADR-0057-daemon-plugin-catalogue-ownership.md` — the plugin split accepted
  2026-10-30: the three read-only plugin forms are frontend effects *by decision*.

Predecessor, not amended:

- `plans/subsystems/command-surface-reconciliation-corrective-addendum.md` is **closed**
  and registers no further milestones. It converged discovery and execution on one parser
  (M001) and cleaned the process CLI (M002). It did not reconcile the catalog with what
  the composer advertises. This addendum is a new workstream and reopens neither
  milestone.

## 1. Purpose and ownership boundary

The composer is the only surface on which a user can see what the product can do, and it
currently advertises **167 rows** over **159 catalog identities**. Six clusters account
for **71 of those rows (42%)**, and inside them the surface has three distinct defects:

1. **Duplication** — one capability presented as several rows, or as a row that only
   duplicates a panel, a keybinding, or another row with a narrower name.
2. **Misclassification** — a form declared `DaemonEffect` that the daemon's effect table
   does not serve, so the declared execution path and the actual one disagree.
3. **Unexecutable rows** — a row that cannot run in the shipped daemon configuration, or
   whose handler is an acknowledged stub.

Ownership boundary: this workstream owns the daemon catalog
(`crates/codegg-core/src/command_catalog.rs`), the daemon effect table
(`src/core/daemon_commands.rs`), the TUI registry and its dispatch arm
(`crates/codegg-tui/src/command.rs`, `App::dispatch_builtin_command`), and the static
guard (`scripts/check_command_catalog_ownership.py`). It does **not** own the panels the
commands open, the keymap, the protocol request families, or any subsystem's runtime.

## 2. Work classification

### Invariants

- **I1 one identity per capability.** Every advertised capability resolves to exactly one
  catalog id. A second row for one id is a presentation alias only if the catalog says so,
  and then it does not carry its own description.
- **I2 declared kind equals actual path.** A form classified `DaemonEffect` is served by
  the daemon effect table and reached through `command.execute`; a form classified
  `FrontendEffect` carries a declared frontend action and never reaches the executor.
- **I3 advertised means executable.** Every row the composer lists can execute in the
  shipped daemon configuration, or the row is not listed.
- **I4 the description is true.** No row's description promises an effect its handler does
  not perform.
- **I5 the guard is the enforcement.** A regression against I1–I4 turns a guard red in
  `scripts/verify.sh quick` and in CI, and the guard self-tests on an injected defect.

### Capabilities

- Six consolidated clusters, one catalog identity each, with argument forms carrying the
  variants that survive.
- One popup list rule: the inline list shows one level at a time, in alphabetical order.
  **Superseded text:** an earlier revision said the list would be grouped by the catalog's
  `domain`. Ordering is alphabetical by owner decision, and the level behaviour is owned by
  `plans/subsystems/command-hierarchy-and-completion-roadmap.md`.

### Infrastructure

- A census generator that derives the row table from the three sources rather than from a
  hand-maintained list, so the table cannot go stale.
- The guard extension that makes the census a gate.

### Polish

- Ordering inside the popup — moved to the hierarchy roadmap, which owns alphabetical
  order, wrap-around and `Tab`.

## 3. Non-goals

- No new command framework, no second registry, no per-frontend catalog.
- No removal of a panel or a keybinding that already covers a deleted command. Deleting a
  row never deletes the capability; it removes the third way to reach it.
- No re-litigation of ADR-0052, ADR-0056 or ADR-0057. The plugin split and the LSP
  ownership decision stand.
- No new protocol request families. The one exception is recorded: a form that is already
  served by a raw `CoreRequest` family may gain an effect-table row so it can be reached
  through `command.execute`.
- No `/stop` semantics work. The stop/cancel-state defects are a separate corrective and
  this plan only records that `/stop` and `/start` must not be deleted.
- No desktop surface implementation. The desktop keeps reading the same catalog.

## 4. Current state

Derived at baseline `77f32ebe` by joining the catalog, the TUI registry, the dispatch arm
table and the daemon effect table. Figures are row counts, not estimates. **This table is the
baseline snapshot, not today's state:** M001's census derived the count independently and M002
has since served one form, so the effect table now carries 76 rows over 75 identities and 49
forms remain unserved (§4.2). Every other figure here is unchanged.

| Source | Count |
|---|---|
| Composer rows | 167 (160 `Builtin`, 5 `Dialog`, 2 `Template`) |
| Catalog identities | 159 (`command_id`) |
| TUI dispatch arms | 159 |
| Daemon effect-table rows | 75 over 74 identities |
| `DaemonEffect` forms with no effect row | 50 |
| Of those reached via `command_route::send_command` | 0 |
| `/lsp-*` rows that cannot execute in the shipped configuration | 9 |
| Acknowledged stubs | 2 (`/fork`, `/variants`) |

Every `Builtin` row has a catalog identity and a dispatch arm: the catalog and the
registry have not drifted apart by a missing entry. The drift is in **kind** and in
**row count**, not in membership.

### 4.1 The six clusters

| Cluster | Rows | Served by effect table | Frontend effect | Declared daemon but unserved | Unexecutable |
|---|---|---|---|---|---|
| `/lsp` | 26 | 17 | 0 | 9 | 9 |
| `/terminal` | 13 | 4 | 2 | 7 | 0 |
| `/chat` | 12 | 4 | 1 | 7 | 0 |
| `/shell` | 7 | 4 | 1 | 2 | 0 |
| `/plugin` | 7 | 4 | 3 | 0 | 0 |
| `/memory` | 6 | 6 | 0 | 0 | 0 |
| **Total** | **71** | **39** | **7** | **25** | **9** |

**Measurement correction (2026-11-28, second pass).** `/memory-consolidate` is now `1/1`:
Memory M002 gave it an effect-table row and a `MemoryConsolidate` route, so `/memory` is fully
served and the unserved total is 25, not 26. Row counts are unchanged. Two traps for the next
reader: `/plugin` is 7 rows only because `/plugins` is counted with its six `/plugin-*` rows
(a filter that matches the hyphen alone reports 6 and is wrong), and the `/lsp` unserved count
of 9 is not the unexecutable count of 9 — they are different sets that happen to have the same
size.

The `/plugin` cluster is healthy: four daemon rows are served, and the three frontend
rows are the ADR-0057 split. It is listed because it is part of the crowding, not because
it is broken.

### 4.2 The 49 declared-daemon, unserved forms

**Measurement correction (2026-11-28).** The first pass counted 45. The census built in M001
derived 50 from the catalog: `/agents` declares five `DaemonEffect` forms (`--all`, `show`,
`diff`, `validate`, `reload`) that the effect table does not serve and that the original
inventory omitted. They are real catalog entries at the stated baseline, not a parser
artifact, and the corrected baseline count is 50. M002 owns them exactly as it owns the
other 45; the "six clusters" table in §4.1 is unchanged because `/agents` is outside them.

**Second correction (2026-11-28).** `/memory-consolidate` has left this set: Memory M002
served it, which is why the heading says 49. The list below is 44 names, and `/agents`
contributes the other five as forms rather than as listed names — count the forms, not the
lines, or the total reads 44 and the difference looks like an omission.

`/agent`, `/chat-action-review`, `/chat-action-task`, `/chat-composing`, `/chat-edit`,
`/chat-redact`, `/chat-reply`, `/chat-send`, `/doctor`, `/habit-dismiss`, `/habits`,
`/import`, `/loop`, `/lsp-doctor`, `/lsp-preview`, `/lsp-preview-apply`,
`/lsp-preview-clear`, `/lsp-preview-refresh`, `/lsp-previews`, `/lsp-repair-hunk`,
`/lsp-review-diff`, `/lsp-security-review`, `/new`, `/plan`,
`/research`, `/research-open`, `/research-runs`, `/research-show`, `/sandbox`, `/search`,
`/shell-ask`, `/shell-include`, `/skill-promote`, `/skill-proposal`, `/skill-proposals`,
`/start`, `/terminal`, `/terminal-clear`, `/terminal-create`, `/terminal-detach`,
`/terminal-remove`, `/terminal-resize`, `/terminal-terminate`, `/tests`.

**These are not dead.** None is reached through `command.execute`, so the missing effect
row costs nothing today. Each has a local handler, and at least two families reach the
same daemon capability by a second route: `interactive_terminal` issues raw
`CoreRequest::InteractiveProcess*` requests, and `/plan` renders the plan the daemon has
already published in the session projection. The defect is that the declaration is false:
a second frontend reading the same catalog would route these through `command.execute`
and be refused with `command_not_served`.

Whether each local handler performs what its description says is **not verified** at this
baseline. M001 measures it; the plan does not assume it.

### 4.3 Disposition table (proposed; each deletion is an owner decision)

Disposition vocabulary: **keep** (unique and working), **fold** (becomes an argument form
of one surviving identity), **reclassify** (frontend effect whose work is rendering a
projection), **serve** (gain an effect-table row and route through `command.execute`),
**fix** (works but wrong), **delete** (duplicated or unexecutable).

#### `/lsp` — 26 rows to one identity (17 forms, or 10 if D1 deletes)

- **keep as `/lsp` forms (10):** `status`, `servers`, `capabilities`, `errors`, `root`,
  `restart`, `stop`, `cache-status`, `cache-clear`, `context-diagnostics`. `status` and
  `servers` are *not* duplicates: one requests the status detail, the other the server
  list.
- **delete (9):** `lsp-previews`, `lsp-preview`, `lsp-preview-clear`,
  `lsp-preview-refresh`, `lsp-preview-apply`, `lsp-doctor`, `lsp-repair-hunk`,
  `lsp-review-diff`, `lsp-security-review`. Five read `app.lsp_tool`, which is `None` at
  both production construction sites; four answer with a hardcoded notice that the effect
  is not available through this daemon. `preview-apply` sits beside `/review-change`'s
  apply path, `review-diff` overlaps `/review`, and `security-review` overlaps
  `/security-review`.
- **decision D1 (7):** `repair-local`, `test-repair`, `cross-repair`, `interface`,
  `impact`, `call-neighbors`, `review-file` are agent workflows dressed as slash commands.
  Either fold them into `/lsp` forms or delete them in favour of a prompt. They work; the
  question is whether they belong in the command surface at all.
- **Landed (M003, 2026-11-29).** The nine deletions are done and the ten keeps are
  `/lsp` forms; D1 was adopted as **fold**, so the seven agent workflows are forms
  11–17. `/lsp` is one identity with seventeen forms. The two ids the deleted set
  shared a job with now live where that job belongs: `lsp-preview-apply`'s apply path
  is `/review-change`'s, and `lsp-review-diff` and `lsp-security-review` are
  `/review-change patch` and `/security-review`.

#### `/terminal` — 13 rows to 3 identities

- **keep:** `/terminal` (open or focus), `/terminal-list`, `/terminal-send`.
- **fold:** `attach`, `resume`, `show`, `focus` become `/terminal` forms; the panel and
  `Shift+L` already do this.
- **delete:** `clear`, `resize`, `detach`, `terminate`, `remove` are panel operations with
  no keyboard-free use, and `detach`/`remove`/`terminate` are three names for ending one
  attachment.
- **serve (7):** `terminal`, `clear`, `create`, `detach`, `remove`, `resize`, `terminate`
  reach the daemon through raw `InteractiveProcess*` requests. If they survive as rows
  they need effect-table rows; if they are folded or deleted, the raw path stays where it
  is and the catalog stops claiming it.

#### `/chat` — 12 rows to 3 identities

- **keep:** `/chat` (open the panel), `/chat-send`, `/chat-read`.
- **fold:** `history`, `sync` become the panel's refresh; `action-list` becomes
  `/chat actions`.
- **delete:** `reply`, `edit`, `redact`, `composing`, `action-task`, `action-review`. These
  are protocol verbs addressed by message id. A user composes in the panel; a model uses
  tools. A slash command with a `<message-id>` argument is an admin API rendered as a menu
  item, and seven of the eight are unserved besides.

#### `/shell` — 7 rows to 2 identities (3 if D2 keeps `/shell-rerun`)

- **keep:** `/shell` with `show`, `expand`, `kill` forms.
- **delete:** `list` (the transcript already shows the commands), `ask` (the agent answers
  a question about output without a dedicated verb), `include` (the same effect as
  `expand` with a flag).
- **decision D2:** `rerun` re-executes a previous command. Verify it goes through the same
  approval preflight the first run did. If it does not, it is a security defect and is
  removed rather than consolidated.

#### `/memory` — 6 rows to 3 identities

- **keep:** `/memory` (dashboard), `/memory-search`, `/memory-remember`.
- **fold:** `list` becomes a `/memory` form; `forget` becomes `/memory forget <id>`.
- **fix:** `consolidate` is declared daemon and unserved. Either serve it or drop it.

#### `/plugin` — 7 rows to 6 identities

- **keep:** the four served daemon forms and `/plugins`.
- **fold:** `plugin-info` and `plugin-doctor` describe one diagnostic and become
  `/plugins info` and `/plugins doctor` forms. `doctor` without an id and `info` with no
  argument currently overlap.
- **do not re-split:** the ADR-0057 kind assignment is settled.

### 4.4 Duplicates outside the six clusters

- `/stats` and `/tui-stats` are two rows for one identity with two different
  descriptions; the catalog treats `/tui-stats` as an alias. One row survives.
  **Landed (M003):** the second row is deleted and `.with_aliases(&["/tui-stats"])`
  sits on `/stats`, so both spellings resolve to one command and the completion list
  offers it once (composer rows 142 → 141).
- `/task`, `/tasks`, `/schedules`, `/loop`: four rows over the job/schedule model. `/loop`
  is unserved. Proposal: `/task` survives, `/schedules` becomes a form, `/loop` goes to
  the cron surface or is served.
- `/test` and `/tests`: one runs, one shows state; `/tests` is unserved.
- `/plan`, `/goal`, `/state`, `/status`, `/context`, `/cost`, `/usage`, `/stats`: eight
  status-shaped rows. `/plan` is a pure projection render and should be reclassified.
- `/review`, `/review-change`, `/diff`, `/security-review`, `/security-review-show`,
  `/security-review-cancel`, plus the dead `/lsp-review-diff` and `/lsp-security-review`:
  the review surface has eight names for three workflows.
  **Landed (M003):** three workflows under four names. `/review-change` carries its own
  `<preview-id>`, `patch` (the `diff` read) and `files` (the `/review` dialog);
  `/security-review` carries its start form plus `show` and `cancel`; `/lsp review-file`
  is the third workflow. The two dead `/lsp-*` names left with their ids rather than
  folding, because neither could execute.

**Catalog coverage (M005).** The four remaining dialog rows (`/models`, `/mcps`, `/files`,
`/keybinds`) and two template rows (`/pr`, `/issue`) are catalog identities with
`FrontendEffect` forms and declared non-mutating frontend actions. M003 folded the former
`/review` dialog into `/review-change files`; it is not a seventh M005 identity. The census
and ownership guard now cover all five `CommandAction` arms, so the six former
`out_of_guard` entries were removed rather than replaced with another exemption list.

Owners for the three defects outside the six clusters, recorded so the M001 exemption entries
are not ownerless: the `/stats`+`/tui-stats` duplicate row is removed in **M003**; the
`/fork` and `/variants` stubs are resolved or deleted in **M004**.

## 5. Target architecture

One catalog, one effect table, one registry, one guard.

- The catalog stays the single definition, per ADR-0052.
- Argument **forms** carry the variants that today need separate rows. A surface with one
  identity and nine forms costs one row in the composer, not nine.
- Panels and keybindings carry the operator verbs. A slash command is not the only way to
  resize a terminal, and it should not be the third.
- The guard derives its expectations from the census rather than from a hand list, and
  fails on a form that is not served, a row with no arm, a duplicate identity row, or a
  stub.

## 6. Dependency graph

- **M001 (census and guard)** — hard dependency of every other milestone. Nothing is
  deleted before the measurement exists and the guard can prove the tree is clean after.
- **M002 (classification truth)** — depends on M001. It is the only milestone touching the
  daemon effect table and the raw `CoreRequest` paths.
- **M003 (diagnostics clusters: `/lsp`, `/review`, `/security-review`)** — depends on M001;
  independent of M002.
- **M004 (session and process clusters: `/terminal`, `/chat`, `/shell`, `/memory`)** —
  depends on M001 and on the M002 disposition for the seven terminal forms.
- **M005 (catalog exemptions)** — depends on M003 and M004 because it
  measures the resulting row count.
- **M006 (withdrawn)** — dropped here; `plans/subsystems/command-hierarchy-and-completion-roadmap.md`
  §7.2 and §7.5 own the popup's ordering, level behaviour and top-level budget.
- **M007 (effect route coverage)** — depends on M002, which names the three forms that
  declare a daemon effect with no typed request. It is the only milestone that adds protocol
  variants, and it adds them inside existing families.

Interface dependency: M002 and M004 both decide terminal-form disposition, so M002 lands
the classification rule and M004 applies it. Operational: no milestone runs concurrently
with another on `command_catalog.rs`, because the catalog version is a shared counter.

**Sequencing against the hierarchy workstream (recorded 2026-11-28).** §4.3 uses two
dispositions that look alike and are not: **delete** removes a row outright, while **fold**
turns it into an argument form of one surviving identity — which is
`command-hierarchy-and-completion-roadmap.md` §7.3/§7.4's work, not this workstream's. Both
edit the same descriptor and the same `(command_id, form)` keys, so **every deletion here
lands before any fold there.** The fold milestone then reads the post-deletion catalog and
folds only the names §4.3 marks `fold` or `keep`; a name §4.3 deletes is never resurrected
as a form. Landing a fold first is the failure this rule prevents: the delete list is
expressed in top-level command ids, so once those ids are gone the list matches nothing and
nothing reports that the deletion silently stopped happening.

## 7. Milestones

### Milestone 1 — Census and one guard

Class: **invariant**. Objective: a derived census and a guard that fails on I1–I4.
Detail: `plans/implementation/command-surface-consolidation-corrective/001-census-and-guard.md`.
Exit: the guard runs in `quick` and CI, self-tests on an injected defect, and reports the
baseline's 50 unserved forms and 9 unexecutable rows as recorded exemptions rather than as
silence.

### Milestone 2 — Classification truth

Class: **capability**. Objective: no form's declared kind disagrees with its execution path.
Work: for each of the baseline 50, one of four outcomes — **reclassify** to `FrontendEffect` with a
declared action, **serve** with an effect-table row and a `command.execute` route,
**delete**, or **fold**. Terminal forms reach the daemon through raw
`InteractiveProcess*` requests: either give them effect rows or delete them, but stop
declaring a path they do not use.
Exit: the exemption table for unserved forms holds **only named route gaps**, each owned
by M007 and each naming the typed request it lacks; every other surviving form is served or
reclassified, and the daemon effect-table test and the guard agree in both directions.

**Scope note (2026-11-28).** The census found 50 unserved forms at the baseline, not 45;
`/agents` added five, and the count is 49 today because Memory M002 has since served
`/memory-consolidate`. 23 of them sit on rows that M003 and M004 delete outright — the nine unexecutable
`/lsp-*` rows, the six `/terminal-*` panel verbs, the six `/chat-*` protocol verbs and
`/shell-ask`/`/shell-include`. Those keep their exemption, owned by M003/M004, until the
row itself is removed; M002 does not need to invent a disposition for a row that will not
exist. The other 26 forms are classified on evidence from the local handler: **serve** when
the effect is daemon-side and an existing typed request already carries it, otherwise
**reclassify** to `FrontendEffect` with a recorded one-line reason. No new protocol family,
and no row is deleted in M002.

**Ownership, not scope (2026-11-28).** Scope and owner count are different numbers and
conflating them made the exit unmeasurable. M002's *scope* is 26 forms; the manifest now
assigns **23** to M002, because the three route gaps belong to M007 — an entry names the
milestone that will remove it, and M002 will not remove them. The transfer also moved the
twenty-three planned deletions off M002: nine `/lsp-*` to M003 and fourteen
`/terminal-*`/`/chat-*`/`/shell-*` to M004. The manifest reads M002 23, M003 19, M004 16,
M005 7, M007 3 over 68 entries, and the census still counts 49 unserved forms because
re-owning a defect does not fix it. An exit measured over entries another milestone owns
would never close.

**Carrier check (2026-11-28).** Reading the four handlers that do not fit that rule against
the actual `CoreRequest` variants splits them, and the split is the milestone's real shape:

- `/chat-send` **is** serveable here. `ChatSend` exists *and* `ChatChannelEnsure` exists, so
the daemon can resolve the project's channel itself instead of being handed one by the
frontend. The composition is daemon-internal: no protocol variant, no frontend-held
identifier. If the capability model turns out to forbid issuing an ensure from inside a
command route, leave it a route gap rather than fabricating a channel id.
- `/habit-dismiss`, `/research` and `/doctor` **cannot** be served here: there is no `Habit*`,
`Research*` or `Doctor*` request at all. They keep `unserved_form` and move to M007.

Do not close the table by reclassifying those three as `FrontendEffect`. Their handlers do
daemon work — a durable habit store, a research service that creates artifacts, a
diagnostics bootstrap that connects services — and blessing daemon work as a frontend effect
is the precise defect `FrontendEffect` exists to prevent. `unserved_form` already says the
true thing: the form declares a daemon effect and has no route. An honest named gap is worth
more than a green table.

**Disposition (2026-11-30).** M002 is executed as far as the handlers allow, and reading them
overturned three of its eight daemon-serve assignments. Scope 26 → **16 reclassified, 5
served, 3 M007 gaps kept, 2 blocked.**

- **Served (5):** `/sandbox` → `SandboxProfileSet`, `/loop` → `ScheduleCreate`,
  `/skill-promote`/`/skill-proposals`/`/skill-proposal` → one `SkillPromotion` request whose
  action is the form's meaning. `/loop` needed the schedule policy moved out of the TUI's
  private `durable_schedule_spec` into `background_task_migration::loop_schedule_spec`, because
  that policy already existed twice and a third copy in the daemon row would not be a fix.
- **Reclassified (16):** the fifteen from WP1 plus `/new`. `/new` does **not** create a session
  — `begin_draft_session` writes no durable row, which is M005's lazy-creation reversal — so the
  plan's `SessionCreate` route would have restored the empty "Untitled" rows M005 removed. It
  is `FrontendEffect`/`BeginDraftSession`/`NonMutating`.
- **Blocked (2):** `/chat-send` and `/start`. The carrier check above was half right:
  `ChatChannelEnsure` exists, but an effect-table row returns **one** request and sending is
  ensure-then-send; and `/start` sends no request at all — it clears frontend state and submits
  the composer's draft, which `SessionPromptSubmit` cannot carry and which no
  `FrontendActionDisposition` admits. Details and the acceptance table:
  `plans/closure/command-surface-consolidation-corrective/002-status.md`.

Catalog version 5 → 6, once for the milestone. Counts now 159 commands / 165 forms / 109
daemon-effect / 56 frontend-effect; the manifest fell from 68 entries to 47 (M002 23 → 1, and
M007 3 → 4 because a failing `/chat-send` is a protocol addition, which plan §6 gives to M007).

### Milestone 3 — Diagnostics clusters

Class: **capability**. Objective: `/lsp` 26 rows → **one** id carrying its forms, and the
review surface 8 names → 3 workflows.

**Target corrected 2026-11-28.** This milestone's objective said "26 → 8 identities", which
§4.3's own disposition cannot produce: 10 keep-as-form + 7 D1 + 9 delete = 26 rows, and if
both the keep list and the D1 list become forms of `/lsp` the result is **one** identity, not
eight. The eight is not derivable from any list in this document and is withdrawn rather than
silently reinterpreted. The reachable targets are the two the disposition states: `/lsp` with
17 forms if D1 folds, or 10 forms if D1 deletes, and the review surface reduced to three
workflows — change review (`/review-change`, absorbing `/diff`), security review
(`/security-review`, absorbing `show`/`cancel`), and per-file review (which D1 either folds
into `/lsp` as `review-file` or deletes). The row count, not the identity count, is what M001's
census measures; the plan
`plans/implementation/command-surface-consolidation-corrective/003-diagnostics-clusters.md`
carries both numbers and the arithmetic that produces them.
Work: delete the 9 unexecutable `/lsp` rows; fold the ten diagnostics into forms; resolve
D1; merge `/security-review*` and `/review*` into one workflow with forms.
Exit: every surviving row executes; the deleted rows' capabilities are still reachable
from a panel, a keybinding, or a surviving form; the guard is green with no `/review`
exemption.

**`/lsp` ownership split with the hierarchy workstream (recorded 2026-11-28).** Both
addenda claim `/lsp`: this milestone folds the diagnostics into forms, and
`command-hierarchy-and-completion-roadmap.md` §7.4 describes `/lsp` with `preview`, `server`,
`cache`, `repair` and `review` groups. The two are sequential, not concurrent, and the split
is: **this milestone makes `/lsp` one id with flat forms** — it deletes the nine unserved
rows, folds the ten served diagnostics, folds D1's seven agent workflows, and merges the
review surface. **Hierarchy M004 then adds the second level** — it groups the resulting flat
forms under `preview`/`server`/`cache`/`repair`/`review` and proves a three-segment path.
Neither may run while the other holds `command_catalog.rs`.

**`/lsp-preview-apply` executes today.** §4.3 lists it among the five that read
`app.lsp_tool`, and that reading is incomplete: the command dispatches to
`change_review::dispatch_lsp_preview_apply`, which is documented as the single place a
`CoreRequest::LspPreviewApply` is constructed, and the response is handled. It is
**unserved**, not broken — the TUI builds the request itself instead of routing it through
`command.execute`, which is exactly the `unserved_form` defect. So deleting it is a
duplicate judgement (the same capability is `/review-change`'s apply path), not a repair of
a dead row; if it survives it needs an effect-table row and no behaviour change. Quote the
handler when this row is discussed, not the `app.lsp_tool` sighting.

### Milestone 4 — Session and process clusters

Class: **capability**. Objective: `/terminal` 13 → 3, `/chat` 12 → 3, `/shell` 7 → 2,
`/memory` 6 → 3.
Work: the disposition table in §4.3, with D2 answered before `/shell-rerun` is touched.
Exit: the four clusters go from 38 rows to 11 identities, and each survivor has a
receipt.

### Milestone 5 — Catalog exemptions

Class: **capability + polish**. Objective: no composer row exists outside the catalog.
Work: after M003 folded `/review` into `/review-change files`, four `Dialog` and two
`Template` rows remain. They enter the catalog as `FrontendEffect` identities with declared
frontend actions. The ownership guard parses all five `CommandAction` arms, rejects an
unrecognized arm, and requires every composer-row name to resolve to exactly one catalog
identity in both directions; no exemption list substitutes for catalog ownership. The popup's
cap, level behaviour and ordering are **not** this milestone's: they are owned by
`plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.2 and §7.5.
Exit: the census reports zero out-of-guard rows; all composer rows and catalog identities
match, and all frontend forms have exactly one declared action.

### Milestone 6 — (withdrawn)

Superseded before it started. Popup ordering, wrap-around, `Tab` completion and the
bounded top-level list are owned by
`plans/subsystems/command-hierarchy-and-completion-roadmap.md` §7.2 and §7.5. The id is
kept so the numbering does not silently shift.

Class: **polish** (not pursued here).

### Milestone 7 — Effect route coverage

Class: **capability**. Objective: the three forms that declare a daemon effect and have no
typed request get one, so `unserved_form` reaches zero for surviving rows.
Work: `/habit-dismiss` needs a habit request (and a decision on whether the durable habit
store belongs to the daemon at all — if it does not, the form is deleted and the store goes
with it, since a durable frontend store is the defect M002 refused to bless). `/research`
needs a request that carries the prompt and returns the answer plus its artifact identity.
`/doctor` needs a request only if its handler truly connects or starts services; if on
inspection its work is local reporting, it is reclassified in M002 instead and M007 shrinks.
Each new request is a variant in an existing family, with a capability, an effect-table row,
a daemon handler and a test — not a new protocol family.
Exit: no `unserved_form` exemption remains for a surviving row, and each of the three either
serves through a typed request or is gone.

## 8. Cross-cutting requirements

### Storage and migration

None. No milestone adds a table, a column or a `STORAGE_LAYOUT_VERSION` bump.

### Protocol and compatibility

The catalog `version` is a counter the daemon refuses a stale `CommandExecute` against, so
every milestone that changes the catalog bumps it once. Deleting a command id is a
breaking change for any client that names it; the desktop reads the catalog, so it
degrades to not offering the row. No `CoreRequest` variant is added or removed except
where M002 records an effect-table row for an existing family.

### Security and authorization

Every deletion is a reduction in attack surface and must not add a bypass. `/shell-rerun`
is the one row whose behaviour must be proved before it is kept: re-execution must pass
the same admission the first run did. A `DaemonEffect` form deleted from the catalog must
not leave an effect-table arm reachable, and the guard checks the table is closed in both
directions.

### Concurrency, cancellation, and recovery

`/stop` and `/start` are explicitly exempt from deletion. Their defects are owned by a
separate corrective; this plan only guarantees the rows survive long enough for it to fix
them.

### Observability and audit

The census is a generated artifact, reproducible by one command, not a prose list.

### Documentation and operations

`architecture/command.md` and `docs/tui.md` name the surviving surface. A deletion that
leaves a documented command in either file is a closure defect.

## 9. Verification strategy

- The census command reproduces the row table from source, and its output is compared
  against the plan's tables.
- The ownership guard passes and self-tests.
- Focused tests per cluster: the catalog/registry set equality test already exists; each
  milestone adds a test that a deleted id is absent from both the catalog and the effect
  table, and that a surviving form still dispatches.
- `scripts/verify.sh quick` is green, and CI is a subset of it, so the guard must be in
  `quick`.
- One live TUI receipt per surviving cluster command, captured with `tui-test`, stored
  under `plans/closure/command-surface-consolidation-corrective/`.

## 10. Risks and decision points

D1–D5 were accepted by the owner on 2026-11-28 as "apply §4.3 as written". They are no
longer open.

- **D1 — the seven `/lsp` workflow commands — ACCEPTED: fold, do not delete.** They become
  forms of the surviving `/lsp` identity. Deleting a working verb would trade a discovered
  capability for a prompt, and the target identity count (`/lsp` 8) counts identities, not
  forms.
- **D2 — `/shell-rerun` approval parity — ACCEPTED: verify, then keep or remove.** It is kept
  only if re-execution passes the same admission the first run did; a bypass is removed, not
  consolidated.
- **D3 — terminal form disposition — ACCEPTED: delete the six panel verbs.** `clear`,
  `resize`, `detach`, `terminate`, `remove` and `create` are panel operations with no
  keyboard-free use. The panel keeps the raw `InteractiveProcess*` route; the catalog stops
  claiming it. `/terminal`, `/terminal-list` and `/terminal-send` survive.
- **D4 — `/chat-*` deletion — ACCEPTED: apply §4.3.** The six protocol-verb rows are removed;
  the panel must still be able to do all of it, which is an acceptance check, not a hope.
- **D5 — the dialog and template rows — ACCEPTED: guard-enumerated exemption.** They stay
  outside the catalog and outside the guard's built-in scan, and the guard enumerates them
  from the recorded manifest instead, so there is no blind spot and no ownership-boundary
  change. No ADR is required.
- **Risk: deleting a command someone scripts.** Mitigation: the catalog is the discovery
  surface, and a removal is recorded per id in the closure record with the surviving
  route.
- **Risk: the plan becomes a redesign.** §3 forbids a new framework; the milestones are
  deletions, folds and reclassifications.

## 11. Completion definition

1. Every composer row resolves to one catalog identity, is classified by its actual path,
   and can execute in the shipped configuration.
2. The six clusters are 25 **names**, not 71 rows (26 if D2 keeps `/shell-rerun`):
   `/lsp` 8, `/terminal` 3, `/chat` 3, `/shell` 2, `/memory` 3, `/plugin` 6. "Identity" in D1
   means a surviving name, not a `command_id`: after
   `command-hierarchy-and-completion-roadmap.md` §7.3–§7.4 each cluster is **one** id, so the
   same six clusters are 6 ids with these 25 paths beneath them. Read the per-cluster numbers
   here as paths at this workstream's exit; the hierarchy workstream's closure counts ids. A
   record that mixes them will look like a regression when nothing regressed.
3. No command answers with a hardcoded not-available notice.
4. The guard proves 1–3 and self-tests on an injected defect.
5. Every composer row is enumerated by the guard step added in M005. The popup's own
   ordering and level behaviour belong to `plans/subsystems/command-hierarchy-and-completion-roadmap.md`.

## 12. Milestone status

| Milestone | Status | Implementation plan | Closure record | Blockers |
|---|---|---|---|---|
| M001 census and guard | closing | `plans/implementation/command-surface-consolidation-corrective/001-census-and-guard.md` | — | — |
| M002 classification truth | blocked | `plans/implementation/command-surface-consolidation-corrective/002-classification-and-ownership.md` | `plans/closure/command-surface-consolidation-corrective/002-status.md` | `/chat-send` needs an effect that is not one request; `/start` needs a frontend disposition that admits submitting a turn |
| M003 diagnostics clusters | conditionally closed | `plans/implementation/command-surface-consolidation-corrective/003-diagnostics-clusters.md` | `plans/closure/command-surface-consolidation-corrective/003-status.md` | hosted CI has never run for this worktree |
| M004 session and process clusters | ready | `plans/implementation/command-surface-consolidation-corrective/004-session-and-process-clusters.md` | — | M002; M003 (delete-then-fold) |
| M005 catalog exemptions | implemented locally; closure pending | `plans/implementation/command-surface-consolidation-corrective/005-catalog-exemptions.md` | — | M003/M004 dependencies; `scripts/verify.sh quick` and required closure evidence pending |
| M006 (withdrawn — superseded) | withdrawn | — | — | see `command-hierarchy-and-completion-roadmap.md` §7.2, §7.5 |
| M007 effect route coverage | ready | `plans/implementation/command-surface-consolidation-corrective/007-effect-route-coverage.md` | — | M002's classification rule, which has landed |

The deletion decisions D1–D5 are accepted (2026-11-28), resolving decision blockers only; they do not clear milestone dependencies. M002 remains blocked as shown above, so M004 and M005 are not dependency-ready for closure. M005's implementation is complete in the current worktree, but closure remains pending its M003/M004 dependencies, `scripts/verify.sh quick`, and required closure evidence. M001
has landed (commit `f6e0ec04`) and changed no user-visible command, but it is **closing**, not
`closed`: `plans/closure/command-surface-consolidation-corrective/001-status.md` does not exist,
and under `plans/003-planning-process.md` a landed commit is not closure evidence.

Every remaining milestone now has a handoff document, written 2026-11-29 against baseline
`cf2edc632`: M002's remainder as plan `002`, and M003, M004, M005 and M007 as plans `003`, `004`,
`005` and `007`. The prose in §7 stays as the milestone contract; the plans are the bounded
acceptance, and they carry five corrections this section's table could not produce on its own
(§4.3's `/shell` parent does not exist, `/memory consolidate` is already served, `/terminal` is
unserved, `/lsp`'s 'eight identities' is not derivable, and `/chat-history`+`/chat-sync` are
served rows being reclassified). Read the plan before the prose.
