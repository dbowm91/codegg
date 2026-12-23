# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **`/advisor` is a control now, and it is per checkout.** The bare form opens
  the shared model picker in an **advisor-target mode**, so choosing a model
  changes the advisor's model and leaves the session's alone; `/advisor on` and
  `/advisor off` set and clear the state of the checkout you are in, and
  `/advisor model <provider/model>` sets the model without enabling it.
  `/advisor status` reports the state, names the scope it read, and still
  prints the forwarding disclosure. The state is durable and keyed by the
  checkout's own identity rather than by anything a client supplies, so two
  worktrees of one project can disagree, and a restart keeps the answer.
  **Off stays the default**: a checkout with no preference behaves exactly as
  its `[advisor]` configuration says, and a preference can narrow that
  configuration but never widen it.
- **`/statusline` chooses what the footer row shows.** A new command opens a
  box over the footer with a **live preview** line at the top, so every edit
  is shown before it is committed. The elements are grouped into the left,
  middle and right thirds of the row, each with a checkbox; `space` toggles the
  highlighted row, `J`/`K` move it within its group, `Enter` saves, `Esc`
  cancels, and `i` filters the list. The status and the undo notice are
  **pinned** — they are the row's identity and its only handle on a
  destructive action — and everything else is yours to switch off. The
  selection is saved globally and comes back the next time you start,
  including when you attach to a daemon that is already running.
- **`/models` tells you what a model actually supports.** Opening the box asks
  the daemon for each model's reasoning capability, so the levels you see are
  the levels that model publishes instead of a dash on every row. A model the
  daemon published nothing for is shown on the known-label ladder and marked
  as a **fallback**, so the box says "this is a guess" rather than "this model
  accepts no levels". The `NOR`/`INS` badge also holds one column now, so it
  names the mode in the same place no matter how long the filter is.
- **Every dialog's verbs now sit on its bottom border.** The commands a box
  accepts used to be a line of text *inside* the box, which meant the box was
  taller the more it could do. They now live on the frame's own bottom edge,
  where they belong, and a new guard keeps every dialog honest about it.

- **`d` removes a worktree from `/worktree`.** Two presses, because it is the
  box’s only destructive verb: the first arms and names the checkout, the second
  sends `ManagedWorktreeCleanup` carrying the lease generation the row reported,
  and `Esc` cancels the arm without leaving the box. The row this session is
  running in is refused before anything is sent, and every other refusal is the
  daemon’s own — a stale generation, a live lease, a checkout whose health
  forbids removal — shown in its own words rather than translated into a guess. A
  successful removal re-reads the list instead of dropping the row locally, so the
  box shows what the store says. No catalog form and no new frontend action: the
  box issues the request the daemon already serves, and the writer disposition
  that covers it was already recorded for `module.worktree_service`.
- **The editor now has its own command palette.** `space ?` opens a centred
  box with a filter bar, a match count and the editor's commands — the same
  shape as Helix's, for the same reason: a list you have to scroll is a list
  you cannot search. Type to filter, `Enter` runs the selected command, and a
  command that takes an argument hands you the `:` line pre-filled. The
  palette also lists the editor's own key bindings, so `space ?` answers
  "what can I press here?" as well as "what can I do here?" — those rows
  explain themselves when you select them rather than pretending to run.
- **The space menu is now a window in the lower right** of the editor, and it
  lists the built-in Helix keys alongside whatever your configuration adds,
  so the keys on offer are on screen rather than in your memory. The window is
  titled with the level you are in (`Space`, `Space q`) and its bottom border
  carries the pop-back key, so a nested menu says how to leave it.
- **The editor's language-server features now work in an ordinary
  workspace.** Two things had been blocking every one of them. Diagnostics were
  never collected — the code that publishes them existed but nothing ever ran
  it — so every read came back "not ready" forever, which is indistinguishable
  from a broken integration. And in a workspace with **two** language servers
  running (say `rust-analyzer` and `gopls` in one repository), the editor gave
  up and reported "not ready" rather than answering. If you have more than one
  server in a project, F2–F7 and the new Helix keys will now actually answer
  instead of reporting a server that was running the whole time.
- **When several servers are running, the editor names them.** It asks you to
  pick rather than guessing — an answer from the wrong language server is worse
  than an honest question. Each suggestion opens the corresponding result.
- **New read-only language-server features in `NOR`.** `gd` (definition), `gi`
  (implementation), `space k` (hover), `space h` and `gr` (references), `space
  s` (document symbols), `space S` (workspace symbols) and `space d`
  (diagnostics). The existing F2–F7 keys do the same jobs and are unchanged.
- **Two keys now explain themselves instead of doing nothing.** `gy` (type
  definition) and `space F` (file picker) report that the underlying capability
  is not available, so you can tell a missing feature from a keypress that was
  dropped.
- **`]d` and `[d` step between diagnostics** and move the cursor there, wrapping
  at either end of the list.
- **A language server that does not support a feature now says so.** Previously
  this was reported as "not ready", which sent you looking for a server that was
  already running and had already answered. The panel names the missing
  capability.
- **Rename and format are previewed, and a preview you can apply is offered
  for review.** `space r` asks the language server what renaming the symbol
  under the cursor would touch, and `=` asks what formatting would change.
  When the whole change is known, the preview opens the **change review**:
  the diff you see is the change that would be written, `[a]pply` writes it
  through the daemon's checked apply path — the same one `/lsp-preview-apply`
  uses — and `Esc` rejects it. A preview that cannot be applied (a truncated
  change, one with no edits, one too large) stays a preview and says so.
  `space r` collects the new name on the `:` line — the same line the editor's
  other argument-taking commands use — and refuses an empty or over-long name
  without spending a request on it.
- **`space a` now asks the language server what code actions it would offer
  at the cursor.** It used to say that there was no code-action request to
  make; there is one now, and the editor asks **once** and works out each
  action's own diff locally — so the action you pick is the action that was
  previewed, and the server is not asked twice about a list that may have
  changed. A code action is a *choice*, so the panel is the picker: `j`/`k`
  move, and `Enter` opens the change review on the action you selected.
  An action the server attached a **command** to is never applied here — the
  LSP specification applies an action's edit *and then* its command, and
  applying half of an action is not applying it — and the panel says so
  rather than hiding the action.
- **Helix's insert-mode chords are available in `INS`.** `Ctrl+h` and `Ctrl+d`
  delete one character backward and forward, `Ctrl+j` inserts a newline, `Ctrl+k`
  and `Ctrl+u` delete to the end and the start of the line, `Ctrl+w` and
  `Alt+Backspace` delete the previous word, `Alt+d` and `Alt+Delete` delete the
  next word, and `Ctrl+x` opens the completion popup without leaving `INS`. The
  two word deletions stop at the line boundary, so `Ctrl+w` in column zero
  deletes nothing rather than reaching into the line above.
- **Everything you type in one go is one undo step.** Leaving `INS` closes the
  burst, so a single `u` takes back the whole run instead of its last
  keystroke. A run ends early if you delete something or move the cursor and
  type somewhere else, because those are separate edits. A reload throws an
  unfinished burst away with the rest of the local draft.
- **Two new history gestures in `NOR`.** `Alt+u` and `Alt+U` walk the edit
  history one entry back and one entry forward — Helix's `earlier` and
  `later` — and they **say so** when there is nothing to move to: "no earlier
  change" and "no later change" appear in the status row. `u` and `U` still
  do nothing at their boundaries, silently, as they always have.
- **The editor now shows where you are in your own history.** While the
  history cursor is not at the newest change, the status row says
  `history 1/3`; at the newest change it says nothing, so the ordinary case
  is unchanged.
- **Helix's match mode is available in `NOR`.** `m m` jumps to the mate of
  the bracket under the cursor; `m s`/`m d`/`m r` surround, unsurround and
  re-surround the selection; and `m a`/`m i` select a text object — a word,
  a WORD, a paragraph, a bracket pair or the innermost pair around the
  cursor. The status row shows which half of the grammar you are in, so
  `m r (` tells you that the first character of the replacement pair has
  already been taken.
- **A bracket match that cannot land now says which of the two things went
  wrong.** "No bracket under the cursor" and "no matching bracket" are
  different answers — one means *move the cursor*, the other means *the code
  is unbalanced* — and both appear in the status row instead of leaving the
  key looking dropped.
- **The surround gestures keep their selection.** `m s` leaves the
  surrounded text selected so you can go on to delete or replace it as one
  thing, and each surround is a single undo step.
- **The space menu is now a real menu.** `space f` opens the workspace file
  browser, `space ?` opens the editor's own command palette — the `:` list,
  filtered as you type — and `space p`, `space P`, `space R` and `space Y`
  complete the clipboard family in the place a Helix user looks for it.
  `space Y` copies **only** the main selection, where `space y` copies every
  region you are holding; with nothing selected it says "Nothing to yank"
  rather than putting an empty string on the clipboard.
- **Seven space keys now explain themselves instead of doing nothing.**
  `space F`, `space b`, `space j`, `space D`, `space c`, `space C` and
  `space '` each report the reason they cannot run — one workspace root, one
  attached document, no visited-position history, no workspace-diagnostics
  capability, no comment syntax for the buffer you are editing, and no fuzzy
  picker to recall.
- **New `scripts/check_tui_editor_leaf_authority.py` fails the build when a
  leaf table is wrong.** A duplicated glyph inside one table, a glyph that is
  not printable ASCII, one glyph claimed by two tables of the same prefix, a
  leaf behind a chord the dispatch already claims, and a table no prefix
  binds are all failures — each of which compiles cleanly and leaves a key
  that does nothing.

### Changed

- **`/agents` manages agents and subagents instead of selecting one.** Bare
  `/agents` opens the agents panel, where every agent is listed with its
  origin and its badges — `subagent`, `disabled`, `default` — **including the
  disabled ones**, which used to vanish from every list and could therefore
  never be re-enabled. `a` asks for a scope and opens a template that exposes
  every option an agent file accepts; `e` edits; `d` deletes a custom agent or
  **disables** a built-in, and removes that flag when pressed again; `r`
  restores an edited default; `s` moves an agent between the global, project
  and worktree roots. The project root is the catalog project's **primary
  checkout** — a third named authority, separately gated — so an agent can be
  shared by every worktree of a project without becoming global. The agent
  picker is gone: `Ctrl+A` still cycles the session agent, and nothing inside
  the panel can change it.
- **The footer row is composed from a table of elements, and each one says the
  shortest thing that is still clear.** `build` rather than `agent:build`,
  `minimal` rather than `reasoning:minimal`, `tasks 3` rather than `tasks:3`.
  The row used to hold a set of labelled fields and parse its own display
  strings back into them, so "what does this chip mean" had more than one
  answer. There is now one table of elements, and the box that lets you
  choose them and the row that paints them cannot disagree.
- **`/themes` is a plain list of names.** The colour codes and the filled
  colour chips are gone: a theme is chosen by its name and shown by the **live
  preview**, which repaints the whole interface as you move the highlight. The
  list **wraps** — from the last theme one step reaches the first, and from
  the first one step reaches the last — while a page clamps, because a page is
  a window rather than a step. It filters, like the other lists in the app.
- **Sixteen command spellings are gone, and two commands now hold their
  verbs.** `/agent`, `/tests`, `/thinking`, `/task`, `/task-del`,
  `/edit-undo`, `/edit-reapply`, `/edit-checkpoints` (with `/checkpoints` and
  `/history`), `/tool-backends` (with `/tools` and `/backends`) and
  `/tool-contracts` have retired. `/edit` and `/tool` replace them: type the
  bare name and the box prints the verbs it has. Every retired spelling is
  recorded, so none of them can come back unnoticed under a new alias.

- **Deleting a worktree now refuses while a session still stands on it.** The
  picker already refused the checkout it was running in, but that was a
  frontend behaviour: `ManagedWorktreeCleanup` carries no caller identity, and
  the lease the daemon checks belongs to a *running* agent run — an idle
  session deliberately holds none — so a session’s checkout stayed removable
  by any other client and that session’s next turn started in a directory that
  no longer existed. The daemon now refuses while any open session still stands
  on the checkout, names the count and the remedy, and refuses when it cannot
  read the session store at all: an unreadable store is not an empty one. This
  is the deletion-side use of the rule delegated reuse already applies to a
  checkout a session is bound to. No wire change — the request is unchanged, so
  every client inherits the refusal.

  **The identity is the checkout's path, and the first cut had it wrong.** A managed
  worktree records the *source* workspace a launch started from
  (`src/core/session_launch.rs:564`), never the checkout's own, so a rule keyed on
  `managed_worktree.workspace_id` reads zero for every launch-created checkout. The live
  receipt measured that before this entry could be trusted. The gate now asks by path —
  an open session whose `directory` is the checkout, or whose workspace is rooted there —
  and reads 4/1/1/1 where it read 0/0/0/0. The list keys on the project instead, because
  a worktree list has to show every checkout of the project rather than the one row the
  caller stands in: the same store's box went from empty to four rows from inside a
  checkout. Evidence:
  `plans/closure/command-surface-projects-and-worktree-corrective/live-receipts-2026-12-01.md`.
- **`/worktree new [<name>]` creates a worktree and switches to it.** The
  worktree manager grew the verb it was missing: `/worktree new` asks the
  daemon for a checkout on its own generated `codegg/worktree/<id>` branch and
  lands you on the session in it, and `/worktree new <name>` uses the branch
  name you typed. The box gained `n` for the same gesture, and `/worktree `
  lists `new` above the project's worktrees so the verb is the first row
  rather than a spelling to remember. There is one creation path —
  `SessionLaunch { NewManagedCheckout }`, the launch the session tree already
  uses — so the launch path's admission and the daemon's authorization stay
  the only authorities, and the frontend mints no name of its own. The catalog
  moves to version 18.
- **A refusal from the prompt is now visible.** `/worktree <unknown>` typed at
  the prompt recorded its notice on the picker's own line, which is only
  painted when the box is open — so a refusal from the composer said nothing at
  all. The box keeps its own line; a refusal with no box open is a toast. This
  also fixes the in-flight guard: it was a flag in the box, cleared only by a
  list answer the composer path never asks for, so one create disabled every
  later create for the rest of the session, and closing the box discarded the
  flag exactly when it had to hold. The guard now reads the launch tracker,
  which is armed by the launch and cleared by its own answer.
- **A frontend effect may request a daemon effect.** ADR-0052 rule 5 always
  said so; the declared action set had no way to express it, so a form that
  creates daemon state could not be declared at all. `CreateWorktree` is the
  first such declaration, serving `/worktree new`. It records who dispatches
  the form, not who performs the effect: the daemon still refuses a caller
  without `worktree_create`.
- **`/worktree` is a worktree manager, not an opener.** Bare `/worktree` now
  opens its own box listing the current project's managed worktrees; `Enter`
  switches by launching a session onto the selected one, `Esc` closes. It no
  longer navigates into the project surface — `/projects` is how that route
  is reached, and the deep link it used to be is gone. `/worktree <name>`
  switches directly, and a name the daemon does not report is refused in the
  box rather than launched at. The rows are one bounded
  `ManagedWorktreeList` answer: no cache, no second list, and the launch
  path's own admission remains the only authority. Rows the daemon does not
  call `ready` are listed and refused in words rather than launched onto.
- **The catalog can now declare where a form's argument values come from.**
  `CommandForm` gains `argument_source: Option<ArgumentSource>`
  (ADR-0077), defaulted to `None` so no entry changed shape, with
  `WorktreeNames` as its first variant. `/worktree`'s form declares it, which
  is what lets `/worktree ` list one row per worktree before any box is open.
  The catalog still holds no runtime data and still changes only with a build;
  the guard fails a declared source on a form with no argument hint — the form
  must *accept* an argument, not require one, or the bare spelling would be
  spent on the hint and could never open the picker. The catalog moves to
  version 17.
- **`check_command_catalog_ownership.py`'s self-test no longer names a
  retired command.** Three of its injections looked for `/models-refresh`'s
  catalog name, TUI row and description, which the fold into `/models refresh`
  had removed, so the self-test could not run at all while normal mode stayed
  green. The injections are now anchored on catalog structure — the last
  descriptor, the first described row, the last builtin row — so a rename
  cannot silently disarm them again.
- **`/workspace` is now `/projects`.** `workspace` and `worktree` read as near
  synonyms sitting beside each other as two commands, and `workspace` was
  standing in for the thing this project calls a **project**. The dashboard,
  the hotkey (`Ctrl+O` / `Shift+W`) and the route are unchanged; only the
  spelling moved, and `/workspace` is retired rather than kept as an alias,
  so a stale habit fails loudly instead of half working. The catalog moves to
  version 16. Internal identifiers keep the word where it still means one
  concrete checkout — `WorkspaceId`, `workspace_root` and `Route::Workspace`
  are untouched.
- **`/models-refresh` is now `/models refresh`.** The refresh is a form of the
  model command rather than a separate top-level name, so one command carries
  both jobs: bare `/models` opens the picker, `refresh` re-reads provider
  discovery. The hyphenated spelling and its `refresh-models` alias are
  retired, and the daemon still executes the refresh as the same
  `CommandExecute` request. The catalog moves to version 15, which is how a
  frontend pinned to the old spelling is refused instead of silently
  spelling a name that no longer exists.
- **The inline editor's prompt is a full-width band under the cursor, not a box
  in the middle of the screen.** `space q a` now opens the prompt on the row
  directly below the cursor's line, spanning the editor's whole width. The code
  below it moves down rather than being covered, and the band's rows carry no
  line numbers — the border takes the gutter — so it reads as an input rather
  than as part of the file. A cursor near the bottom of the window shifts the
  view just enough to keep the whole band visible.
- **The editor is a whole view: the main composer is hidden while a document is
  open.** The editor takes the reclaimed rows, and its mode — `NOR`, `INS` or
  `SEL` — is in the lower left of its bottom row, where Helix puts it. Keys no
  longer fall through to an input box that is not on screen. Switching back to
  the session tab restores the composer with its draft intact.
- **The completion popup sits at your cursor and is as wide as its contents.**
  It used to be a fixed-width panel in the middle of the screen; it now opens
  on the row below your cursor's line with its left edge at your cursor's own
  column, so it never covers the text you are editing. A candidate the editor
  cannot apply says **why** — `· snippet`, `· needs extra edits`, `· has a
  server command` — instead of a flat "unavailable".
- **The editor's keymap box is retired.** `space ?` used to open a floating
  catalogue of the editor's keys in the bottom-right corner. That catalogue
  now lives in the command palette as searchable rows, so the information is
  still there and can be found by typing.
- **Extended thinking now takes any reasoning label your provider uses, and
  the daemon remembers the one you chose.** The thinking control used to offer
  exactly four levels — `minimal`, `low`, `medium`, `high` — so a provider
  that names its own depth (`xhigh`, `max`, `none`, `default`) could not be
  asked for it at all: the label you wanted was rejected before it left the
  daemon. The vocabulary is open now, and the label you pick is carried
  verbatim to the provider instead of being folded onto one of the four. The
  four known levels are still there as a convenience order for cycling.
- **Your reasoning choice is now a durable setting rather than a per-keystroke
  one.** It used to live only in the frontend for the turn you were sending,
  so it silently did not apply to a prompt submitted through the API, to a
  prompt you had queued for later, or to a delegated follow-up turn — the
  same request behaved three different ways depending on how it arrived. The
  daemon owns that choice now, stores it against your own account, and
  applies it on every path that starts a turn. A choice you make for a single
  turn still wins over the stored one.
- **A client and the daemon now agree on which reasoning labels are
  accepted.** Because the label set changed shape, a client asks the daemon
  what it accepts before sending a label the daemon might not understand, and
  a daemon that does not accept an open label refuses the request with a
  clear error rather than quietly running the model at a different depth.
- **A reasoning choice the model cannot honour is refused at the door.** The
  thinking control takes any label your provider uses, but nothing said
  whether *this* model accepted it — so a selection the model refused was
  forwarded anyway and came back as silence: the request looked honoured and
  the model reasoned at whatever depth it liked. Every model family now
  carries a compiled record of what it accepts (which effort labels, whether
  reasoning can be turned off, whether a fixed thinking budget is accepted,
  and whether the model always reasons), and the daemon checks the turn's
  resolved selection against that record before the request leaves. An
  unsupported selection is refused with a typed error that names the model
  and the dimension, and no request is sent. A dimension that is only partly
  supported is dropped, and the drop is recorded as a notice that says what
  was dropped. The check is deliberately fail-closed: a model whose contract
  nobody has published refuses an explicit reasoning selection rather than
  forwarding it optimistically. See `architecture/provider.md` for the
  record's shape and `architecture/model-adapters.md` for the families that
  carry one today.
- **A stored reasoning choice that cannot be read is now reported instead of
  quietly dropped.** If the daemon could not read your saved reasoning setting,
  it fell back to the default without saying so — so the turn you sent ran at a
  different depth with no sign that your choice had gone. The turn still runs on
  the default, because a setting that cannot be read is not a setting, but the
  loss is now announced as a notice that says what was lost and carries the
  underlying error.
- **A provider's published thinking contract is no longer thrown away.** When
  a provider lists its models, the catalog response may also carry what those
  models accept on the reasoning dimensions — which effort labels, whether
  reasoning can be turned off, whether a fixed thinking budget is accepted.
  CodeGG used to read the response and drop all of it, keeping only the
  model's name. That contract is now retained, and it can only ever **take
  options away**: it may narrow what a model accepts, and an overlay that
  claims a label or a bound the compiled record does not already carry is
  rejected whole rather than partly applied. The content is bounded before it
  is used — at most 32 effort labels of at most 64 bytes each, and a thinking
  budget range that has to run low-to-high — and anything malformed or
  oversized falls back to "unknown" for that one dimension instead of
  breaking model discovery. The contract is kept **out** of the catalog
  digest on purpose, so the revision your stored model preferences are keyed
  against does not move; a capability change is detectable through a separate
  revision of its own. **No provider publishes this contract today**, so the
  effective behaviour is unchanged: this is forward-compatible groundwork,
  not a behaviour change. See `architecture/provider.md` for the details.
- **The thinking control now offers the choices your model actually accepts.**
  `/reasoning` used to cycle a fixed ladder of four levels whatever the model
  was, so a model that always reasons was offered an "off" that would have
  been refused, and a model that takes a thinking budget but not a named depth
  was offered depths it cannot express. The command now walks the selected
  model's own options: a model that always reasons has no off switch, a model
  that refuses an off says so instead of appearing broken, and a model whose
  provider has published no contract falls back to the familiar labels and
  says that too. The current selection is shown in the footer status bar, so you
  can see what a turn will run at without running it, and the choice is
  written to the daemon — the frontend no longer keeps its own copy.

- **The rename and format previews are now reachable from the keyboard.**
  Until now they existed only inside the language-server protocol: the daemon
  could answer them and the editor could display them, but no key asked for
  them. `space r` and `=` close that gap. They stay **previews** — a preview
  shows what would change and applies nothing — and when they grow the step
  that turns a preview into a reviewed edit, these two keys become the apply
  step instead. That change is registered here now, while the preview is what
  you learn, so it arrives as a documented upgrade rather than a surprise.
  **That step has since arrived** — see the next bullet.
- **`=` and `space r` now lead to the change review, and the review can
  write.** This is the change of meaning the previous bullet registered in
  advance. A preview that is complete enough now carries the material the
  apply path consumes — the patches, the base each was computed against, and
  the digest that binds them — so the chord opens the **change review** on it:
  the diff on screen is the change that would be written, `[a]pply` sends it
  through the daemon's checked apply path (the same path `/lsp-preview-apply`
  uses, with the same revalidation of the file it was computed against), and
  `Esc` rejects it. Nothing is written until you accept, and the daemon still
  refuses an apply over unsaved edits or over a file that changed since the
  preview was built. A preview that cannot be applied — a truncated change, one
  with no edits, one too large — stays a preview and says so. **The keys do
  not move**: they were "show me" before and they are "review and apply" now,
  which is why the change is called out here.
- **`space f` now opens the file browser instead of reading this document's
  symbols.** It was a second name for `space s`, so the file browser was
  unreachable from the editor and the symbols panel had two keys for one
  request. The browser names the workspace root it is browsing, and when the
  active tab has no workspace root — or no canonical project/workspace
  binding, which is what the daemon resolves the listing from — the editor
  says so rather than opening a browser with nothing in it.

- **The undo history is one list with a cursor in it, not two stacks.** Undo
  and redo are now the same movement in opposite directions, so an entry can
  never end up described one way and replayed the other. A redo restores the
  position the entry records, which is the same position an undo restores.
- **The editor keeps at most one history's worth of memory.** The bounds
  (256 entries and 4 MiB) were enforced once per stack, so the worst case was
  twice what the documentation promised. They are now a single cap over the
  history as a whole, and the code matches what the documentation says.

### Fixed

- **The footer no longer says the same thing twice.** It showed `build` for
  the agent *and* `agent build`, because a hand-kept list of the words the row
  already speaks had fallen out of date — and the unit tests could not see it,
  because their fixture carried no `agent` chip. Which words the row already
  speaks is now worked out from the row itself, so a new element cannot
  double a word that is already there, and removing one cannot orphan a chip
  that was only hidden because a list said so.
- **`/models` showed a dash on every row.** The box had never asked the daemon
  which levels each model supports, so it drew the fallback ladder as though
  the model published none. It asks now, when it opens.
- **The themes box could show an empty list.** Its row budget did not count
  the rows that wrapped, so at a small enough height it produced no themes and
  no message at all. One theme is one row now, and the budget cannot disagree
  with what is painted.

- **A command whose name another command starts with now runs.** `/models`,
  `/agent`, `/connect`, `/stop`, `/task` and `/test` were unreachable from the
  composer: the resolver counted an exact name as one of several prefix
  matches and swallowed Enter, so the popup stayed open and a second Enter did
  the same thing. An exact name, or a candidate's own alias, now outranks its
  prefix-sharing neighbours, while a genuine partial filter still only narrows.
  A command that requires an argument also no longer leaves the popup sitting
  over the hint it prints.
- **Inline editor generation works against OpenCode Go.** The request left the
  provider's session context empty, and OpenCode Go refuses such a request
  locally before any network I/O; the refusal reached the editor as a generic
  `provider_error` with no cause on screen or in the log. The request now
  carries the conversation the connection is attached to (or a stable id
  derived from the document when there is none), and a provider failure is
  logged with the provider, the model and the error class. Losing the session
  context is no longer a silent, local failure.
- **Select mode keeps its highlight, and `v`/`x` move from the head.** `Esc`
  (or `v` again) leaves Select without dropping the selection; the next
  `h`/`j`/`k`/`l` resumes from the head, which for `x` is the end of the last
  selected line. Previously a movement jumped back to where the selection
  started. Entering Normal mode no longer raises a toast.
- **`o` and `O` open a line again.** Both keys were bound and both took the
  keyboard, and neither opened anything: the code that opens the line was
  written, tested, and unreachable from the key path, so the keys silently
  dropped you into `INS` on the line you were already on. The documentation
  had been describing the working behaviour the whole time. `o` now opens a
  line below the cursor's line and `O` one above, with the cursor on the line
  they opened — the cursor used to land on the line *after* it, which put your
  typing in the wrong place. A read-only buffer refuses both and says so,
  rather than the `o` landing in the composer.
- **A word typed into a line `o` opened is one undo step again.** The open-line
  edit was being folded into the typing run it cannot continue, so the first
  keystroke broke the run and the word was split across two steps. The line
  and the word are now two steps — `u` takes back the word, a second `u` takes
  back the line — and the word is one step however many letters it took.
- **The completion popup and the diagnostics panel no longer eat your typing.**
  Both used to claim bare characters and `Enter` whether or not you were in
  `INS`, so typing into a file with a panel open lost the character to a panel
  that had no claim on it. In `INS` the popup's `Enter` is a newline, its `↑`/`↓`
  move the cursor, and its `Tab`/`Shift+Tab` move the candidate selection; the
  panel's `j`/`k`/`r` are Normal-mode gestures.
- **Diagnostics are now collected automatically.** The editor refreshes the
  diagnostic set on its own instead of only when you asked.
- **Language-server requests in a multi-project workspace no longer leak across
  projects.** Diagnostics were tracked by file name alone, so `src/lib.rs` and
  `tests/lib.rs` collided and a second open project recorded files it had never
  touched.
- **Capital-letter bindings (`space S`) now work on every terminal.** Some
  terminals report a capital directly and some report it as a shifted
  lower-case letter; only the first worked, so `space S` was dead on the others.

### Added

- **Helix's character-finding motions (`f`, `F`, `t`, `T`, and `Alt` + `.`) are
  available in `NOR`.** Each of the first four arms the shared pending-prefix
  grammar and waits for a character; the status row shows which one is armed,
  and the cursor lands on the target. The scan crosses line boundaries — unlike
  vi — and starts strictly past the cursor, so `f x` while already on an `x`
  finds the next one. Multi-byte characters work: `f é` finds `é` rather than
  walking past it.
- **A find that did not land now says why.** The status row distinguishes "no
  such character that way" (`no 'z' in that direction`) from "the character is
  past the scan bound" (`no 'z' within the 2 MiB scan bound`). Both leave the
  cursor where it was, and they need different answers from you. A find that
  landed stays silent.
- **Helix's unimpaired `[`/`]` prefixes are now part of the editor's key
  grammar.** Pressing `[` or `]` in `NOR` arms the prefix and shows it in the
  status row; any following key disarms it and is then resolved normally, so
  `[` followed by a letter still reaches the composer instead of being eaten.
  The leaves are being filled in by the later milestones: `[p`/`]p` and
  `[Space`/`]Space` arrived with unimpaired navigation, and `[d`/`]d` with LSP
  diagnostic delivery.
- **A pending `space` prefix is now visible.** `space y` previously armed a
  `bool` with nowhere to render to, so pressing `space` looked like nothing
  had happened. Every pending prefix now renders a distinct label in the status
  row (`g`, `space`, `[`, `]`).
- New `scripts/check_tui_editor_prefix_state.py` fails the build if the deleted
  prefix mechanisms reappear, and — the part a fixed name list cannot express —
  if `TuiDocumentPresentation` ever declares a second prefix field, which is
  how a new grammar regresses into needing its own flag.
- New `documentation` skill (`.opencode/skills/documentation/SKILL.md`) covering
  the repo's doc surface: the authority order from source through `architecture/`
  to `README.md`, the verify-before-you-assert discipline, the untagged-enum
  config trap that silently discards a whole config file, and the content that is
  deliberately frozen (`docs/validation/`, `plans/closure/`, archived rounds) and
  must not be "refreshed". Registered in the `AGENTS.md` skills index.

### Changed

- **The pending prefix machine now also carries data, not just commands.** `f`,
  `F`, `t` and `T` are arms of the same `EditorPrefix` grammar as `g` and
  `space`, and disarm at the same points — but their next key is a *target
  character* rather than a leaf glyph. No new field was added to do it.
- **The TUI editor's multi-key gestures run on one typed state machine.** The
  `pending_command: String` (the `g` of `gg`) and the separate
  `yank_prefix_pending: bool` (the `space` of `space y`) are both gone,
  replaced by `TuiDocumentPresentation::pending_prefix: EditorPrefix`. Both
  fields are deleted rather than bypassed, along with the `bounded_pending`
  string clamp and the byte-truncation of the pending label in the renderer.
  `gg` and `space y` keep the different unmatched-key behavior they already
  had — `g j` is consumed by the chord, `space j` retries as an ordinary
  verb — because they are different kinds of gesture, not one mechanism
  implemented twice. Adding a grammar now adds a leaf rather than a field.

### Fixed

- **Interactive terminals refused themselves for the wrong reason.** On the
  WebSocket-attach frontend, every terminal command — create, list, attach,
  detach, close, input, flush, resize, output — refused with "Daemon connection
  unavailable; …". The daemon was healthy; that frontend does not carry
  interactive terminals at all. The refusal now names the real cause and the
  operation that was refused, and points at `codegg` or `codegg daemon attach`
  on the machine running the daemon. The genuinely disconnected case keeps its
  existing wording, because on that one the connection really is at fault.
- **A refused terminal command could wedge the terminal for good.** `flush`
  claimed the input slot and drained the queued bytes *before* it checked
  whether it was allowed to send. On a frontend that cannot send, one flush
  threw away the keystrokes you had typed and left the slot marked in-flight —
  and since nothing was ever sent, nothing was ever going to complete and
  release it, so every later keystroke was dropped too. The refusal is now
  classified before the slot is claimed and the bytes go back on the queue. A
  resize refused after draining its size is re-armed the same way, and typed
  keys reach the composer either way.
- **A `space` prefix survived a reload and yanked in the wrong buffer.**
  Reconciliation (`resync`, `reload_from_disk`, `close`) disarmed
  `pending_command` via `clear_history`, but the `space` flag lived on the same
  presentation and was only cleared when a document was opened — so a `space`
  typed before a reload was still armed against the reloaded buffer. Every
  disarm point now clears both: opening a document, any reconciliation,
  leaving the editor route, and moving focus to the file tree.
- **The TUI editor had undo but no reachable redo.** `handle_normal_key`
  declared `(CONTROL, Char('r')) => editor_redo`, but `editor_buffer_key`
  resolves the mode-independent chords *before* dispatching on mode and had
  already claimed `Ctrl+R` for resync, so the redo arm was dead code. Normal
  mode offered `u` and nothing for redo, and the three tests covering redo
  called `editor_redo(&mut state)` directly rather than pressing a key, so the
  suite stayed green. Redo is now `U`, which is Helix's own chord (`u`/`U`;
  Helix binds `Ctrl+r` in *Insert* mode only); `Ctrl+R` stays resync in both
  modes, so neither chord has two owners. New
  `scripts/check_tui_editor_key_authority.py` fails the build when a mode table
  re-declares a chord an earlier dispatch stage already owns, and the
  dispatch-path tests now drive every Normal-mode binding through
  `editor_buffer_key` and assert its observable effect.
- **A dead `Char('d')` alternative in the editor's `D` arm.** `(m, Char('D')) |
  (m, Char('d')) if m == shift || m == none` followed `(m, Char('d')) if m ==
  none` (delete the held selection), so the `Char('d')` alternative could
  never match. The capital's two terminal encodings are still both accepted.
- **Subcommand diagnostics were written to stdout, breaking machine-readable
  output.** `src/main.rs` installed `tracing_subscriber::fmt()` with no writer
  for ordinary subcommands, and `tracing-subscriber` defaults to stdout. A
  fresh machine therefore got 14–17 `WARN codegg_providers::provider_core: NO
  KEY for provider '...'` lines *before* the result, so the documented CI
  pipeline `codegg exec --format json --quiet | jq` failed with a parse error,
  and `codegg providers > file` produced a file polluted with ANSI-coloured
  warnings. The `core-stdio`/`acp` branch already used stderr for exactly this
  reason; the general branch now does too. `codegg providers` stdout is now
  just the provider list, and the `exec` JSON parses.
- **`codegg completions` help text contradicted its own behaviour.** The flag
  was documented as "default: current directory", but with no `--output` the
  script goes to stdout (`cmd_completions`, the `None` arm). `--output`
  additionally requires the directory to already exist and fails otherwise.
  Corrected the help string plus `docs/install.md` and `docs/cli.md`.
- **`docs/install.md` wrongly claimed `cargo install` installs only `codegg`.**
  `codegg` and `codegg-sandbox-helper` are both unconditional `[[bin]]`
  targets, so Cargo installs both — verified by running
  `cargo install --path . --root <tmp>`, which reported
  `Installed package codegg v0.1.0 (executables codegg, codegg-sandbox-helper)`.
  The substantive point stands: the pinned `codegg-eggsearch` sidecar is still
  absent, so a source install is not a managed bundle.
- **`--cwd` is inert but was documented as selecting the workspace.**
  `src/main.rs` parses `cwd: Option<PathBuf>` and never reads it; verified by
  `codegg --cwd /nonexistent-xyz-123 validate`, which succeeds with exit 0
  exactly as a plain `codegg validate` does. The README and `docs/cli.md` no
  longer advertise it as working.
- **The README quickstart's non-interactive examples failed as written.** With
  no `model` configured the agent falls back to the `EMERGENCY_DEFAULT_MODEL`
  of `openai/gpt-4o`, so `codegg --run "..."` and the `codegg exec` payload —
  which follow step 2's credential-only setup — died with
  `Provider not found: openai`. Both examples now pass a model, and step 2
  states the default outright. Verified: with `-m`/a `"model"` field both
  commands resolve the provider and reach the model call.
- Three source comments that contradicted their own code:
  `crates/codegg-config/src/schema.rs` documented
  `daemon.shutdown_timeout_ms` as defaulting to 5000 ms while both call sites
  use 10,000; and `src/plugin/install.rs` stated twice that
  `validate_local_install_source` accepts `..`, which it rejects by default.
- **Doc accuracy sweep against source.** Roughly forty corrections across
  `docs/` and `README.md`, each verified against source and, for CLI claims, by
  running the command. Notable removals: a fabricated
  `SandboxResult::Applied { profile: "workspace_rw" }` in
  `docs/execution-ownership.md` (the real capability is
  `isolation.landlock.workspace-rw.v1`), a non-existent `"Failed to launch
  language server"` error string in `docs/TROUBLESHOOTING.md`, the wrong
  session-database path, and `~/.config/codegg` paths that are wrong on macOS
  (`~/Library/Application Support`). `docs/security-semantics.md` described a
  3-step escalation ladder where the policy resolves in 7 ordered steps.
  `docs/MCP.md` described codegg as only an MCP client, when it also runs an
  MCP server. `docs/providers.md` listed `opencode_zen` as an env-var naming
  exception, when `OPENCODE_ZEN_API_KEY` already follows the convention.

- **`--cwd` was inert.** `src/main.rs` parsed `cwd: Option<PathBuf>` and never
  read it: `codegg --cwd /nonexistent-xyz-123 validate` exited 0 exactly as a
  plain run did. It now calls `std::env::set_current_dir` during CLI bootstrap —
  permitted explicitly by `scripts/check_daemon_cwd_usage.py` — before anything
  reads the filesystem, so config discovery and project selection both resolve
  against it. A nonexistent path now fails loudly. Verified byte-identical
  output between `codegg --cwd <dir> validate` and running from `<dir>`.
- **`config.skills` was dead config** — the same defect class as the
  `merge_configs` drop above. `enabled` and `paths` were parsed and merged but
  read by no production path, so `skills.paths` was a silent no-op. Both now
  work through a single `asset_discovery_config_from` helper that every
  `AssetRegistry` construction site calls:
  - `skills.paths` adds extra skills directories via a new `SourceKind::Configured`
    (rank 90). Each entry is a skills directory **itself**, deliberately unlike
    the global roots which are parent directories that get `<vendor>/skills`
    appended, so `"/opt/skills"` discovers `/opt/skills/<name>/SKILL.md`.
    Ranked below every built-in root so it can never shadow a standard skill
    name; collisions are still recorded as shadowed diagnostics.
  - `skills.enabled = false` clears `enabled_sources`, disabling discovery.
  - `SkillsConfig.urls` was **removed** rather than left accepted-but-inert:
    remote skill fetching is unimplemented, and an accepted-but-dead key is the
    defect being fixed.
  `ProjectAssetSnapshotBuilder::new` now takes only `Arc<Config>` and derives
  its discovery config instead of accepting an injected `SnapshotBuilderConfig`,
  so a key cannot be honoured in one construction path and ignored in another.
  Pinned by four new tests in `src/skills/registry.rs`.
- **`scripts/check_provider_connections_m4_coverage.sh` checked the wrong file.**
  It asserted `ConnectionRotateBegin` appears in `src/server/ws.rs`, but WS only
  maps a handful of JSON-RPC methods onto `CoreRequest`; the Connection
  lifecycle is a CoreDaemon concern dispatched in
  `src/core/daemon_providers.rs`. It now asserts all ten lifecycle handlers are
  implemented there *and* routed to the Providers family in
  `src/core/daemon_family.rs`, which is strictly stronger. Both halves are
  negative-tested.
- **`check_execution_ownership.py` had a dead path entry.** `CANONICAL_FINITE_PATHS`
  listed `src/scheduler/executors.rs`, but the scan loop skipped all of
  `src/scheduler/` before reaching it, so that entry never ran. The skip now
  exempts only the annotation inventory, leaving the boundary checks live for
  paths they are configured to police. Verified the guard still passes and that
  an injected violation in `executors.rs` is now caught.
- **`docs/agents-skills.md` documented the double-join failure as the real
  path.** It listed the Linux global root as `~/.config/codegg/codegg/skills`;
  the global root is the config directory and `<vendor>/skills` is appended
  once, so it is `~/.config/codegg/skills`.
- **`architecture/security.md`** described `Ambient` as "observation only, no
  auto-deny" and showed `prompt_hints = false` / `max_findings_in_prompt = 10`.
  `deny_critical_commands` is omitted by default and critical classifications
  are advisory; the other real defaults are `true` and `5`.

### Known issues (not fixed here)

- `scripts/check_provider_connections_m4_coverage.sh` is still not part of
  `verify.sh quick` or CI, so it only runs when invoked directly.

### Fixed

- **Config layer merge silently dropped 13 sections.** `merge_configs`
  (`crates/codegg-config/src/paths.rs:164`) is an explicit whitelist and is the
  only path from a parsed config file to `Config` — both `Config::load` and
  `ConfigWatcher::reload_config` call it — so a `Config` field with no merge arm
  was discarded for *every* layer, not only multi-layer loads. `provider_connections`,
  `approval_reviewer`, `daemon`, `scheduler`, `tool_deferral`, `security`,
  `research`, `tool_backends`, `human_shell`, `shell`, `deterministic_tools`,
  `preflight`, and `command_intent` had no arm, so those config sections parsed
  without error and then did nothing. The ten all-`Option` sections
  (`approval_reviewer`, `command_intent`, `daemon`, `human_shell`, `preflight`,
  `research`, `scheduler`, `shell`, `tool_backends`, `tool_deferral`) now merge
  field-by-field via a `merge()` impl each; `security`, `provider_connections`,
  and `deterministic_tools` replace wholesale, because their fields are all
  non-`Option` and serde bakes the default into the struct, so "unset" cannot be
  distinguished from "set to the default". **Behaviour change:** those thirteen
  sections now take effect, where previously they were inert.
- Added `scripts/check_config_merge_coverage.py`, wired into
  `scripts/verify.sh quick` and CI, to stop the defect class recurring. It
  derives the `Config` field set from the struct and the merged field set from
  `merge_configs` and fails when they differ; it embeds no field names, so a
  future covered field passes without editing it and an uncovered one fails.
- Three pre-existing verification defects surfaced while validating the above,
  all unrelated to config layering:
  - `installation_m002_qualification::prebuilt_docs_do_not_require_separate_eggsearch_install`
    anchored on `### Prebuilt installer` / `### From source` headings that the
    README restructure removed, so it failed on a missing section rather than on
    the contract. It now anchors on the same headings in `docs/install.md`,
    where the prebuilt path is actually documented, and additionally asserts the
    README routes readers there.
  - `tool_program_m014_daemon_recovery` resolved the daemon binary as
    `current_exe().parent()/codegg`, i.e. `target/<profile>/deps/codegg`, which
    never exists, and relied on `CARGO_BIN_EXE_codegg` being populated (it is
    not for this target/feature combination). A shared `daemon_binary()` helper
    now walks up from `deps/` to `target/<profile>/codegg`.
  - `clippy::nonminimal_bool` in `server`-gated `src/server/http.rs`. The
    routine clippy sweep runs without `--features server`, so the lint was never
    reached; it is now expressed with `Option::is_none_or`.
- Global skill discovery: five registry construction sites
  (`src/tui/app/mod.rs` ×2, `src/tool/skill.rs`, `src/tool/skill_proposal.rs`,
  `src/skills/compat.rs`) passed an already-joined `<config>/codegg/skills` path
  where `AssetRegistry::build` expects the *parent* directory, so the root
  resolved to `<config>/codegg/skills/codegg/skills`. That path never exists and
  `resolve_source_roots` skips missing roots without a diagnostic, so global
  skills were silently dropped everywhere except the daemon. `default_global_skills_root()`
  is replaced by `default_global_discovery_root()` (exactly `dirs::config_dir()`),
  all sites pass the parent, and two regression tests pin both halves of the
  contract.
- `codegg upgrade` now performs native verified replacement of the managed
  three-runfile bundle on supported Linux/macOS targets through Eggup. It
  preserves CodeGG's release/target policy and Eggfetch trust profile,
  verifies the archive checksum before strict extraction, validates all
  candidates, and commits with rollback/recovery receipts. Unsupported
  targets retain pinned fresh-install guidance; normal upgrade never fetches
  or executes `install.sh`. Eggup is pinned to immutable revision
  `66813b3b94de3a9b2f270e0000dc339ef6f0b478`.
- `upgrade()`: retire the network-fetched installer-script execution path (M005 hardening). `upgrade()` no longer spawns external `curl`, never fetches or executes a shell script, acquires no candidate bytes, and attempts no executable replacement; a valid newer tag now fails closed with manual fresh-install guidance (`CODEGG_VERSION=v{latest}` + `install.sh` URL) via the pure `describe_upgrade()` disposition. `check_for_updates()` (Eggfetch, 10s timeout, bounded redirects) and `installer_invocation()` fresh-install pin contract are unchanged.
- `upgrade()`: export the installer version pin as `CODEGG_VERSION` (the name `install.sh` honors) instead of `INSTALL_VERSION`, which the installer ignored — the pin was silently dropped and latest installed. Point the installer at the GitHub-hosted script (`raw.githubusercontent.com/dbowm91/codegg/main/install.sh`; there is no `codegg.ai` domain) and print the full `curl ... | sh` upgrade command. Pin construction lives in the pure `installer_invocation()` helper with a regression test (`tests/config_provider/upgrade.inc`). `upgrade()` itself remains unwired from `codegg upgrade` (check-only CLI).

### Documented

- Skills and architecture third pass (`.opencode/skills/` + `architecture/` +
  `AGENTS.md`): re-verified all 23 module guides against source and corrected the
  claims that no longer held. The material ones — `architecture/mcp.md` showed a
  phantom `"mcp": {"servers": {...}}` nesting that parses as a single server named
  `servers` (corrected; the example now validates against the real parser);
  `provider-auth` wrongly claimed one config-defined provider suppresses env-var
  auto-registration for the rest; `human-shell` documented a `ShellOrigin::HumanPromoted`
  that is declared but never constructed and missed the `\!` escape hatch,
  `/shell-expand`, and the real warned-pattern set; `authorization` claimed CI
  coverage for three guards that are not wired; `architecture/approval_reviewer.md`
  carried a whole line-reference table shifted by +4; `bus-projection` still
  reported a projection guard failure that now passes; `projection.md` pointed at
  a test binary consolidated into `tests/session_family/`. `AGENTS.md`'s
  `verify.sh quick` guard list omitted eight guards it actually runs, and CI is a
  strict subset of `quick` — both now stated. Added the construction-site table to
  `architecture/skills.md`. `assets/agents/README.md` referenced
  `scripts/check_builtin_agents.py`, which does not exist; corrected to the real
  `generate_builtin_agents.py --check` and documented `runtime_kind`'s accepted
  values. `architecture-review`'s batch table was re-checked and does cover all 85
  docs. No production behavior changed.
- Removed `codeggers.example.jsonc`: it is an OpenCode config (foreign schema,
  `opencode_zen/*` models) left under the old plural branding, referenced by nothing,
  and it failed `codegg validate` with the same untagged-enum defect the canonical
  `codegg.example.jsonc` had. Fixed three broken path references found by a
  whole-surface link scan: `docs/cli.md` pointed at a nonexistent `docs/server.md`,
  `docs/dependency-maintenance.md` cited `src/memory/*.rs` instead of
  `crates/codegg-core/src/memory/*.rs`, and the `permission` skill pointed at a
  nonexistent `.opencode/skills/security-semantics/SKILL.md`. Historical
  cross-references inside `plans/closure/` and `plans/archive/` remain broken by
  design — they are immutable evidence and guessing a replacement would be worse.
- Skills refresh, second pass (`.opencode/skills/`): rewrote `architecture-review` (full 11-batch coverage for all 77 docs, counts defer to `overview.md` Verified Counts, added working-paper archival step); refreshed `skills` (10-variant precedence with Plugin rank 35, portable schema, `/reload` refresh lifecycle, proposal/publication boundary, `promotion.rs`/`publish.rs`); clarified `tool-program-harness` ACP placeholder vs the `codegg acp` frontend; documented the `upgrade()` installer-pin contract (also in `architecture/upgrade.md`); added a new `git` skill (ownership map, hard rules, forbidden-pattern guard). `AGENTS.md` pointers are now an index: Skills Index table plus `docs/` map. `architecture/skills.md` notes the canonical skill-guide location and its symlinks. No production behavior changed.
- Repository-surface housekeeping (M001): repaired `scripts/check_project_catalog_invariants.py` to assert the storage layout marker tracks the highest wired schema migration instead of pinning a volatile exact version; corrected stale storage-layout claims to reference `storage::STORAGE_LAYOUT_VERSION`; removed fragile TUI command-module and LSP server counts in favor of their owning registries; fixed `check-core-boundary.sh` invocations to use `bash`; corrected TUI source comments for multi-tab state and top-modal-only focus; reconciled README/AGENTS/skills/architecture with current source truth. No production behavior, schema, version, or release state changed.
- Skills refresh (`.opencode/skills/`): corrected stale claims in `context`, `core`, `jobs`, `server`, `skills`, `architecture-review`, `tool-program-harness`, and `shell_session` guides (full `CoreRuntimeDeps` field list, `NewJob` lineage fields, `TuiMessage` crate location, `run_server` daemon parameter, `ContextPolicyConfig` tool-palette fields, current storage layout reference). Added a new `tui` skill covering command registration, sync dispatch, the async spawn-and-complete guard pattern, and dialog invariants.
- `AGENTS.md`: fixed the `CoreRuntimeDeps` gotcha to list all 15 fields, documented both fake LSP server binaries (`egglsp-test-server` for egglsp crate tests, `codegg-lsp-test-server` for root-level tests), added a Skills Index mapping each skill to its architecture doc, and indexed the `docs/` directory.
- Moved the completed architecture-docs audit from `architecture/review-findings.md` to `plans/archive/architecture-doc-review-findings.md` with a closure note; updated `architecture/overview.md`.
- `architecture/core.md` and `architecture/workspace.md`: clarified that workspace tables arrived in migration v22; the current layout version is defined by `storage::STORAGE_LAYOUT_VERSION`.

### Added

- Phase 09 projection contract: `ProjectionResult` now carries `projection_id`, `source_spans`, `redaction_records`, and `rtk_metadata`. `ProjectionRecord` in run_store persists full projection metadata with promotion decisions. `evaluate_promotion()` provides budget/redaction/span-aware promotion. `preferred_projector_for_run_kind()` maps run kinds to optimal projectors. `PythonProjector` implements `CommandOutputProjector` for Python script output.

## Phase 13-17 Corrective Verification Pass (2026-06-27)

Docs/roadmap reconciliation plus test hardening for the Phase 13-17 surface. No new LSP protocol operations, no new workflow recipes, and no `workspace/applyEdit` / `workspace/executeCommand` execution were introduced. Plan: `plans/lsp_phase_13_17_corrective_verification_plan.md`. All eight workstreams meet final closure criteria.

### Added (52 new tests)

- `crates/egglsp/src/doctor.rs` (8): doctor scenarios — no service, outside root, unsupported language, no active server, active server with capabilities, observability snapshot, cache enabled/disabled, stale previews.
- `crates/egglsp/src/workflow_recipes.rs` (11): table-driven recipe coverage (all 12 named recipes), invalid-input rejection (missing path, max_depth=0, extreme line/column), no-auto-apply invariant (every composed workflow must NEVER include a preview id), tier-specific caps (Small/Workhorse/Frontier depth differences, security review forces Aggressive risk on every tier), sub-recipe provenance rendering.
- `crates/egglsp/src/context_policy.rs` (8): `LspContextDiagnostics` from empty/truncated/cache-hit packets; `StaleEvidencePolicy` and `LspUnavailablePolicy` behavior tests.
- `crates/egglsp/src/context_renderer.rs` (4): renderer feature-flag propagation (`include_cross_file` / `include_hierarchy` from policy); render-compact output stability.
- `src/tui/app/mod.rs` (6): dispatch tests for `/lsp-doctor` (missing-arg-shows-usage, with-path-produces-toast, without-tool-shows-unavailable) and `/lsp-context-diagnostics` (same three).
- `tests/ide_protocols/lsp.inc` (15): tool-level integration tests covering Phase 13-15 surface end-to-end.

### Fixed

- `crates/egglsp/src/workflow_recipes.rs` line 923: `end: request.line + 20` → `end: request.line.saturating_add(20)`. Bare addition could overflow `u32` with extreme line numbers.
- `crates/egglsp/src/workflow_recipes.rs` line 1167: `end: request.line + 10` → `end: request.line.saturating_add(10)`. Same class of bug.

### Documented

- `architecture/lsp.md`: added "Phase 13-17 Corrective Verification Pass (2026-06-27)" section with closure summary table, new test counts, and bug fixes.
- `.opencode/skills/lsp/SKILL.md`: bumped version 1.8.0 → 1.9.0; added "Phase 13-17 Corrective Verification Pass" section near the bottom.
- `AGENTS.md`: added a one-line corrective verification note after Phase 17 describing the 52 new tests and two bug fixes.
- `README.md`: clarified Phase 16/17 are explicitly deferred.
- `plans/lsp_phase_13_17_roadmap.md`: marked Phase 13-17 as verified.

### Verified

- All 12 Phase 13-15 commands are registered and dispatched.
- `/lsp-doctor` is read-only and never starts servers.
- Workflow commands never auto-apply previews.
- `/lsp-context-diagnostics` is on-demand and does NOT bloat normal agent prompts.
- Disk cache remains memory-only (`LspCacheMode::Disabled | Memory` only).
- `/lsp-start` and `/lsp-replay-docs` are NOT registered.
- `mark_preview_applied` is only called after `PreviewApplyWriteReport.all_succeeded == true`.

## Phase 15: Renderer-Policy Unification and Context Diagnostics

- Fixed impact-analysis cap-note bug (inverted comparison emitted note when references were NOT capped)
- Extended `LspContextRenderConfig` and `RecipeSettings` with `include_cross_file` and `include_hierarchy` fields
- Added `LspContextDiagnostics` struct for structured context-shaping diagnostics
- Added `/lsp-context-diagnostics` TUI command
- Added behavior tests for all `StaleEvidencePolicy` and `LspUnavailablePolicy` variants
- Documented renderer/policy feature-flag ownership model

### Added

- Built-in Language Server Protocol (LSP) support with capability gating,
  preview-only semantic edits, semantic context packets, semantic check
  previews, and security/hunk context operations. Authoritative
  implementation in `crates/egglsp/`; 39 language server configurations
  available. Phase 6 added `/lsp-status` command, `counts_from_packet`
  flag for accurate status rendering, support-tier documentation, and
  troubleshooting guide.
- Native crate extraction: `egglsp`, `egggit`, `eggsentry`, `eggcontext`,
  `codegg-config`, `codegg-protocol`, `codegg-providers`, `codegg-core`
  (see `architecture/native_crates.md`).
- Typed `AuthConfig`, `AuthResolver`, and user-level encrypted credential
  store at `~/.config/codegg/credentials.json` with `codegg auth status |
  set-key | logout` CLI.
- Security review workflow (`/security-review`) with diff-based preset
  selection, evidence-based finding synthesis, opt-in LSP enrichment,
  opt-in `hunkSourceContext` evidence, structured `SecurityReviewReceipt`,
  result panel (`/security-review-show`), and cancellation
  (`/security-review-cancel`).
- Theme system with 50 bundled Halloy-format themes and live-preview
  picker; SQLite-persisted active theme.
- Long-horizon goal runtime with four-axis budget enforcement
  (turns, tokens, tool calls, wall-clock), durable wall-clock across
  session restarts, and `codegg goal` / `/goal` surfaces.
- Cache-aware context packing (observe-only layer), hardened gated
  context-policy layer (tool-palette reduction, base-derived, with
  backoff/starvation detection and Warn dry-run), and volatile-tail
  compaction for late-context token reduction of old tool results with
  recovery handles.
- Server mode (Axum) with HTTP REST, WebSocket TUI protocol, SSE event
  stream, session CRUD, and token-based auth (feature-gated).
- MCP (Model Context Protocol) client with local and remote transports,
  exponential-backoff reconnect, OAuth device-flow scaffolding, and DNS
  re-validation on each connect.
- WASM plugin system with hooks (feature-gated).
- TTS module (macOS `say`).
- Goal budget slash command (`/goal budget show|raise <axis> <n>`).
- TUI slash commands: `/help`, `/tree`, `/model`, `/agent`, `/new`,
  `/compact`, `/connect`, `/status`, `/context`, `/cost`, `/usage`,
  `/themes`, `/tui`, `/sessions`, `/goto`, `/share`, `/unshare`,
  `/timeline`, `/undo`, `/redo`, `/export`, `/import`, `/timestamps`,
  `/thinking`, `/models-refresh`, `/variants`, `/mcps`, `/fork`,
  `/worktree`, `/editor`, `/loop`, `/lsp-status`, `/lsp-servers`,
  `/lsp-capabilities`, `/lsp-errors`, `/lsp-root`, `/lsp-restart`,
  `/lsp-stop`, `/lsp-preview-apply`, `/tasks`, `/task-del`, `/memory`,
  `/memory-search`, `/memory-list`, `/memory-remember`,
  `/memory-forget`, `/memory-consolidate`, `/checkpoint`, `/goal`,
  `/plan`, `/state`, `/pr`, `/issue`, `/review`, `/diff`, `/tests`,
  `/revert`, `/research`, `/research-runs`, `/research-open`,
  `/research-show`, `/search`, `/doctor`, `/tool-backends`,
  `/security-review`, `/security-review-show`, `/security-review-cancel`,
  `/commit`, `/init`, `/skills`, plus `/exit` aliases.
  Correction (2026-10-10): skills activate through the model-facing `skill`
  tool; there is no `/skill:<name>` TUI command.
- Phase 9 LSP lifecycle commands: `/lsp-servers` (list active servers
  with root, state, generation, capabilities, and supported features),
  `/lsp-capabilities <key>` (effective capability snapshot for a server),
  `/lsp-errors <key>` (error history and health info),
  `/lsp-root <path>` (diagnose workspace root detection without starting
  servers), `/lsp-restart <key>` (manually restart a server),
  `/lsp-stop [key]` (stop all or a specific server). `/lsp-preview-apply`
  now applies patches directly with hash revalidation instead of
  read-only export. Lifecycle-state warnings in agent context (indexing,
  degraded, restarting, failed states produce explicit notes).

  **Deferred:** `/lsp-start` and `/lsp-replay-docs` commands deferred to
  a future phase. Per-key server stop uses `shutdown_all` fallback (stop
  per-key requires service API changes).

- LSP semantic memory cache (Phase 12): optional bounded in-memory cache
  for LSP-derived evidence packets. Disabled by default; opt-in via
  `[lsp_semantic_cache]` config (`mode = "memory"`, `max_entries = 64`,
  `max_bytes = 4194304`, `ttl_seconds = 300`). Cache keys encode workspace
  root, server ID, operation, request fingerprint, file content hashes,
  capability fingerprint, and budget fingerprint. Cache hits preserve or
  downgrade freshness correctly (e.g., `RetainedAfterRestart` after server
  generation change). `collect_context_cached()` wraps `collect_context()`
  with cache lookup/insert. TUI commands: `/lsp-cache-status`,
  `/lsp-cache-clear [--all|<root>]`. Never caches across workspace roots.
  Disk persistence explicitly deferred.

### Hardening (Phase 9–12 closeout)

- Phase 9 preview apply is gated by `egglsp::tui_summary::validate_preview_apply`,
  a testable boundary that performs all checks (not-found, stale-base,
  no-patches, already-applied, hash mismatch, patch failure) in memory and
  returns a typed `PreviewApplyPlan` without writing to disk. The TUI
  handler performs the actual `std::fs::write` calls and only calls
  `mark_preview_applied` after every write succeeds; failed writes leave
  the preview pending. Write-side hardening via
  `write_preview_apply_plan_atomically_enough()` performs per-file SHA-256
  recheck before each write; `PreviewApplyWriteReport` tracks per-file
  successes/failures; `mark_preview_applied` only called on full success;
  partial failures reported without marking applied. 10 new tests prove the
  write-side invariant.
- Phase 10 known notes-text bug: `crates/egglsp/src/evidence_collector.rs:1633`
  emits the `"references capped"` note when references are **not** capped
  (inverted comparison). Underlying reference count and budget enforcement
  are correct. Tracked as a follow-up.
- Phase 11 known limitation: `LspContextRenderConfig` does not currently
  expose `include_cross_file` / `include_hierarchy` fields, so
  `to_render_config()` does not propagate those policy flags. The
  `RecipeSettings` path (`to_recipe_settings()`) is unaffected.
- Phase 12 production wiring: `LspTool::lsp_context_for_agent_with_input`
  now routes through the cache when enabled, via the sync
  `LspSemanticCache::get` / `insert` API (rather than
  `collect_context_cached`) because the cache guard is `!Send` and cannot
  cross `.await`. Production cache keys now include request-scoped file
  hashes via `collect_cache_file_hashes_for_request()` in
  `src/tool/lsp.rs` (cap of 16 files with debug logging). When the primary
  file is unreadable, cache is bypassed for that request. Pattern: lock,
  lookup, drop lock, await `collect_context` on miss, lock again, insert.
  Unit tests cover `with_cache_config` propagation, `lsp_cache_status`
  reporting, and `clear_semantic_cache` zero-clear behavior in disabled
  mode. Cache eviction is conservative: generation mismatch, file hash
  change, TTL expiry, and capability fingerprint change all remove entries.
- Phase 9–12 safety sweep: all 3 static searches passed with 0 disallowed
  matches. `workspace/applyEdit` is rejected by the dispatcher.
  `workspace/executeCommand` is never invoked. `mark_applied` is only
  called after all writes succeed.

### Security

- SSRF protection with IPv6 ULA/multicast blocking (`fc00::/7`,
  `ff00::/8`) and DNS rebinding protection in MCP client.
- Symlink validation before canonicalization in `security/sandbox.rs`.
- `env_clear()` and minimal safe `PATH` for subprocess invocations.
- AES-256-GCM encryption with Argon2id key derivation for the credential
  store (`src/crypto/mod.rs`).
- Landlock filesystem sandboxing for the bash tool.
- Error redaction (`redact_local_paths()`) so internal paths never
  leak into LLM-facing error messages.
- `#![deny(unsafe_code)]` at the crate root.

## [0.1.0] - 2024-01-01

### Added

- Initial release
- Pure Rust implementation
- Multiple LLM provider support (Anthropic, OpenAI, Google, Azure,
  Bedrock, and more)
- Built-in Language Server Protocol (LSP) support
- WASM-based plugin system
- Terminal user interface (TUI) with syntax highlighting
- Server mode for headless HTTP access
- Persistent session management with SQLite
- Context compaction for long conversations
- Tool system with bash, read, edit, and task capabilities
- MCP (Model Context Protocol) client support
- Security features including SSRF protection and Landlock sandboxing
