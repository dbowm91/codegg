# The Terminal UI

The TUI connects to or starts CodeGG's local daemon and opens a session for the selected workspace. Use `codegg --cwd <directory>` to select an existing workspace. For all startup flags, see [docs/cli.md](cli.md).

## Contents

[Launching](#launching) · [Projects and sessions](#projects-and-sessions) · [Commands and keybindings](#commands-and-keybindings) · [Composer](#composer) · [Panels](#panels) · [Repositories panel](#repositories-panel) · [Transcript](#transcript) · [Notifications](#notifications) · [Prompt queue](#prompt-queue) · [Tasks and subagents](#tasks-and-subagents) · [Approval and sandbox](#approval-and-sandbox) · [Shell and terminal](#shell-and-terminal) · [Files and editor](#files-and-editor) · [Browsing files](#browsing-files) · [Editor language features](#editor-language-features) · [Themes](#themes)

## Launching

```bash
codegg
codegg -c
codegg -s <session-id>
codegg --fork <session-id>
codegg --no-session
codegg -m <provider/model-id>
codegg -a <agent>
```

The default TUI connects to or starts the local daemon. `--standalone` runs the core in the frontend process and does not use the daemon's global scheduler. See [docs/daemon.md](daemon.md).

Closing the TUI window does not stop an accepted run. Reopen the same session to reattach to that run; it may have progressed or completed while the window was closed.

## Projects and sessions

Use `Shift+F` or `F` in Normal mode to open the project picker. `Ctrl+Alt+N` and `Ctrl+Alt+B` move between project tabs. A project tab supplies the project for its session.

Nothing you do at startup needs a chat session to exist first. Pick a model and a reasoning
level, open the connection list, read the goal and control panels, list tasks and start the
terminal — all of it works in a freshly launched CodeGG with no session. Where an action genuinely
needs a session's identity, CodeGG creates one for the project on demand and then runs the action;
you are never asked to open a session first.

The terminal is part of this: a project gets a shell as soon as the project opens, so the panel is
never an empty box explaining that nothing is attached.

### Letting agents run in a project

The first time you open a directory, CodeGG asks whether agents may run there and remembers the
answer for that project. Answering **no** blocks agent turns in that project and nothing else: the
shell, the editor, the files, the panels and the session list all keep working, and a blocked turn
says which directory is blocked rather than failing quietly. The question returns on the next launch
until it is answered, and a directory you blocked says so and offers to allow it.

The **Agent Access** box says that agents can read, edit and run commands in
the directory and spells out its keys: `Enter` or `y` on **Yes** allows, `n`
denies, and `Esc` dismisses without granting trust. A previously blocked
directory says so and offers the same choices.

The answer belongs to the launch directory's repository, so a **new worktree of an allowed project
does not ask again**. Worktrees of a blocked or unanswered directory do ask.

The TUI uses the daemon's project catalog. For the separate project-local legacy store used by CLI session commands, see [docs/cli.md](cli.md). For the daemon, see [docs/daemon.md](daemon.md).

## Commands and keybindings

Type `/` to open the command palette. Press `?` or `Space` for in-app help and the active keybindings. Common commands include:

| Command | Purpose |
|---|---|
| `/help` | Show help |
| `Shift+F` | Choose a project (picker, not a slash command) |
| `/sessions` | Browse sessions |
| `/agents` | Manage agents and subagents: edit, add, scope, disable, restore, delete |
| `/advisor` | Pick the advisor's model for this checkout; `/advisor on`, `/advisor off`, `/advisor model <provider/model>`, `/advisor status` |
| `/connect`, `/connections` | Configure or select a provider connection |
| `/models` | Choose the session or advisor model; manage favorites, filter and collapse provider groups |
| `/approval`, `/sandbox` | Select policy settings |
| `/queue` | View prompts waiting for a later turn |
| `/retry` | Retry the last failed turn; unavailable while a turn is running |
| `/files` | Browse project files |
| `/repos` | Browse pinned sessions and repositories; rename, pin, archive, delete, fork and start sessions; add or remove repositories |
| `/git` | Open the Git panel: working-tree changes, history, diff, stage/unstage, commit preview and push options |
| `/debug` | Open the Debug panel, or run one of its forms: `launch`, `attach`, `sessions`, `continue`, `pause`, `next`, `step-in`, `step-out`, `stop`, `breakpoints`, `threads`, `stack`, `variables`, `watch`, `console`, `adapters`, `configs` |
| `/ssh` | List SSH hosts with status icons; filter, force connect, add or delete hosts |
| `/vim` | Switch the editor to the VIM keymap profile; saves the global `vim_mode` setting |
| `/helix`, `/hx` | Switch the editor to the Helix keymap profile; saves the global `vim_mode` setting |
| `/terminal` | Open an interactive terminal |
| `/theme` | Select a theme |
| `/doctor` | Run TUI diagnostics |
| `/toast` | Show this session's notifications without the daemon log tail |
| `/logs` | Show the daemon log tail followed by the notifications |
| `/snippet` | List, add, edit, delete, import and export daemon-owned snippets; `/snippet <title>` inserts the stored body into the composer at the caret, verbatim |

`/retry` retries the last failed turn instead of re-sending a prompt from the transcript. It refuses while a turn is running, starts a new turn from the daemon's recorded prompt using the session's current model selection (or the model the failed turn recorded when the session has no durable selection), and clears the stopped/failed badge when the retry is admitted. It does not restart subagents: failed child notices are delivered on the next turn boundary, including a retry or follow-up.

Several command families expose their operations as completion forms under one parent: `/memory list|forget|consolidate|search|remember`, `/chat actions|history|sync|read|send`, `/terminal attach|resume|show|focus|list|send`, `/shell list|show|expand|kill|rerun`, `/git changes|history|diff|stage|unstage|commit|push`, `/debug launch|attach|sessions|continue|pause|next|step-in|step-out|stop|breakpoints|threads|stack|variables|watch|console|adapters|configs`, `/plugin disable|doctor|enable|info|install|remove`, `/research open|runs|show`, `/skill promote|proposal|proposals`, and `/habit dismiss`. The `/lsp` family groups `cache status|clear`, `context diagnostics`, `repair local|test|cross`, and `review file` while retaining its single-segment forms. The parent spellings `/plugins`, `/skills`, and `/habits` are now `/plugin`, `/skill`, and `/habit`.

Keybindings depend on the focused surface and mode. These common bindings are available:

| Key | Action |
|---|---|
| `Enter` | Send the prompt or activate the selected item |
| `Shift+Enter` | Insert a newline in the composer |
| `Esc` | Leave Insert mode, dismiss the current surface, or return from a subagent tab to the main buffer without closing the tab; it does not quit |
| `Shift+N` / `Shift+P` | Move between center tabs (main conversation, subagent runs and open files) |
| `Shift+X` | Close the active center tab without stopping its subagent run |
| `Ctrl+T` | Open the tasks overlay |
| `Ctrl+B` | Toggle the sidebar |
| `Shift+S` | Open the panel manager in Normal mode |
| `[` | Toggle a temporary Repos panel on the left edge in Normal mode; press again to restore the previous left panel, including a hidden edge |
| `]` | Toggle a temporary Session panel on the right edge in Normal mode; press again to restore the previous right panel or no right panel |
| `\` | Toggle focus view in Normal mode: hide every panel edge, press again to restore the exact layout |
| `Ctrl+Alt+O` | Expand or collapse transcript details |
| `q` or `Ctrl+C`, twice within three seconds | Quit |

Use the live help for the full keymap. Two-modifier shortcuts use `Ctrl+Alt`.

Inside the searchable help box, `PageUp`/`PageDown` and `Ctrl+U`/`Ctrl+D` each page by the same ten-row step, including while filtering. The control chords do not add `u` or `d` to the query.

Boxes and filters. In a box, Esc closes from Normal mode in one press, discarding its active filter. If the box is in Insert mode, the first Esc returns to Normal and keeps the filter; a later Esc closes the box. Press i to enter a filter where the box has one. A visible NOR/INS badge reflects that box's actual input mode. q may be an additional close alias, but is never required to close a box and remains ordinary text in text-entry states. Permission and question boxes use Esc for their explicit deny/decline outcomes rather than silent dismissal.

### Model picker

`/models` opens the model picker in Normal mode. Rows are grouped under their provider and connection; the pinned `★ Favorites (N)` block at the top lists global favorite model/reasoning combos with their provider and marks any combo absent from the current catalog as `(unavailable)`.

| Key | Action |
|---|---|
| `↑`/`↓`, `j`/`k` | Move across model rows and provider headers |
| `h`/`l`, `←`/`→` | Change the thinking level for the highlighted model |
| `Ctrl+↑`/`Ctrl+↓`, `PageUp`/`PageDown` | Page |
| `f` | Add or remove the highlighted model/reasoning combo as a favorite |
| `Enter` | Select the highlighted model, or collapse/expand a highlighted provider header |
| `Ctrl+f` | Cycle favorite combos (wrapping; an unavailable favorite reports why without selecting another model) |
| `Ctrl+r` | Cycle the highlighted model's reasoning level |
| `Ctrl+p` | Cycle all filtered models |
| `i` or `a` | Enter the filter in Insert mode; `Esc` returns to Normal keeping the filter |
| `Esc` (Normal) | Clear a live filter, or close the picker when there is none |

Favorites are global daemon-owned user preferences and persist across sessions, projects and restarts. The picker does not update favorites optimistically: each toggle sends the last confirmed revision to the daemon, and a concurrent change (`preference_conflict`) shows a notice and reloads the daemon's current list. Provider collapse is local to the open dialog and never removes favorites. In Insert mode, `f`, `r` and `p` type into the filter; the `Ctrl+f`/`Ctrl+r`/`Ctrl+p` chords still cycle. The session panel and status line show the model the daemon actually has selected, including a runtime model the catalog does not list.

## Composer

The composer has Insert and Normal modes. The mode badge shows which mode is active. In Insert mode, text goes into the prompt. In Normal mode, keys control the composer and the focused panel. `Enter` submits; `Shift+Enter` inserts a newline. Press `Esc` to return from Insert mode to Normal mode. Pressing `Esc` does not quit the application.

### Slash-command completion

Type `/` to browse exactly the 89 top-level catalog command names, in alphabetical order; a bare slash never mixes in forms or navigation groups. Type a space after a parent command to browse its next level. The current segment filters prefix matches before substring matches. The popup border shows the resolved path. `↑`/`↓` wrap through the visible choices. While the slash popup is open, `Tab` completes the highlighted segment (adding a space for a parent) without running it; elsewhere, Tab keeps its existing composer behavior. `Enter` runs a command that declares a form of its own — the bare `/agents` opens the agents surface — and opens the level of a navigation group, which declares no form of its own. An exact spelling outranks a longer name that starts with the same letters: `/models` runs even though another command begins with it, while `/mod` only narrows the list. If a command needs an argument, the composer reports its accepted-argument hint instead of dispatching it. For `/lsp`, the first level mixes the four groups with the ten single-segment forms alphabetically; `/lsp cache ` narrows to `clear` and `status`. Group rows have no description and are navigation prefixes, not executable forms.

### Moving the caret in `[NOR]` mode

In `[NOR]` mode the caret is a thing you can move, and Helix's horizontal motions are the way to move it:

| Key | What it does |
|---|---|
| `h` | Move the caret one character left |
| `l` | Move the caret one character right |
| `←` / `→` | The same two moves, for people who prefer the arrows |
| `Home` / `End` | Jump to the start or the end of the line |

`h` and `l` work in both the default and vim layouts.

The word motions move it by word instead of by character:

| Key | What it does |
|---|---|
| `w` | Move to the start of the next word |
| `b` | Move to the start of the previous word |
| `e` | Move to the last character of the word at the caret |
| `j` / `k` | Move down / up a row of the composer when the composer content spans more than one row |

`j` and `k` move the caret only when the composer content spans more than one row. With one row, they scroll the conversation.

`Ctrl+u` and `Ctrl+d` page the composer when the composer content spans more than one row. Otherwise, they page the conversation, with the same page size in either mode.

### The composer's own keymap in `[NOR]` mode

This is the whole of the `[NOR]`-mode keymap, in one table. It is generated from the same source as the composer's space menu and the help box, so all three cannot disagree:

| Key | What it does |
|---|---|
| `w` | Move to the start of the next word, without selecting it |
| `b` | Move to the start of the previous word, and select the word it lands on |
| `e` | Move to last character of the word at the caret, and select the word it lands on |
| `j` / `k` | Move down / up a row of the box, only when the composer content spans more than one row |
| `v` | Toggle select mode; a caret motion then extends the selection |
| `x` | Select the whole line, and grow the selection a line at a time |
| `d` | Delete the selection |
| `p` | Paste the clipboard at the caret |
| `u` | Undo the last edit |
| `U` | Redo the last edit |
| `i` | Start typing before the caret |
| `a` | Start typing after the character under the caret |
| `o` | Open an empty line below and type in it |

Two rules cover the edges of that table:

- **`j` and `k` need a composer with more than one row.** When the composer holds one row they are the conversation's, and scroll it.
- **An edit that changes the length of the text drops the selection.** The selection remembers *positions* in the text, so once the text moves the selection would point at the wrong characters. Editing, undoing and redoing all drop it.

Text entered while a turn is running is retained for a later turn. Use `/queue` to review, edit, reorder, or remove queued prompts.

## Panels

Use `Shift+Arrow` or `Shift+H/J/K/L` in Normal mode to move between the composer and docked panels. The direction depends on panel placement. `Shift+Q` leaves a focused panel and returns to the composer. `Ctrl+B` closes the panel the keyboard is in, and the same key re-opens it with **the panel that was there** — the edge keeps its occupant. The edge keeps its panel across close and reopen. Placement and the arranged layout are saved when you dock, move or cycle a panel, so the next start lands where you left off; the default is the right column.

Use `Shift+S` (or `/panels`) to choose which panel is shown. The list holds the **full-interface panels** — Session, Chat, Terminal, Workspace, Files, Repos, Git, Debug, Sessions, Help, Agents, Tasks, Logs, Context, Review, Models, MCP, Plugins, Keys, Themes, Team and Control. Views of those are folded under them instead of taking their own rows: Goal, Plan and Memory belong to Session; Tree to Files; Cost, Usage and Stats to Context; Doctor to Logs; Shells to Terminal; Diff and Security to Review; Task View and Research to Tasks; Present to Team. Press `A` in the manager to list the folded views too (each row names its parent), or type a name into the filter — `diff`, `memory` — to reach one directly. Folding is a listing decision only: every folded panel still docks, still takes focus, and still opens from its `/` command and saved hotkey.

A command-opened box can be moved into its matching panel with `Shift+H/J/K/L`; placement moves the same view rather than opening a second one. `/toast` opens Notifications as a box, and placing it in Logs keeps Notifications selected. On `/projects`, `/chat` opens Chat for the selected project as a box; placing it in Chat docks that same view.

**Temporary panel toggles and focus view.** In the main composer's Normal mode, `[` temporarily puts the Repositories panel on the left edge and `]` temporarily puts the Session panel on the right edge. Pressing the key again restores what that edge showed before — the previous panel, a hidden edge, or on the right edge no panel at all. `\` hides every panel edge for a focus view of the conversation; pressing `\` again restores the exact layout, including where a temporary toggle was showing a panel. These are temporary overlays: they are not saved, do not change the saved layout, and are gone after a restart. While focus view is active, pressing `[` or `]` leaves focus view and shows that edge's temporary panel; pressing it again restores the edge's prior state. Ordinary panel changes — choosing a panel, docking a box, or cycling placement — clear the temporary overlays first, restoring the prior edge state before applying the change. Temporary toggles apply only while the main composer holds the keyboard in Normal mode: Insert mode types `[`, `]` and `\` as text, and a focused panel, an open dialog, the editor, or the Workspace view keep those keys for themselves. Modal dialogs stay above the hidden panels, and closing one returns to focus view. The project picker opens with `Shift+F` or `F`; bare `\` no longer opens it.

The project picker and panel manager have their own key hints. Press `?` to see the current bindings.

A hosted panel without an adopted box reports its state: loading, empty within a named scope after a completed load, or failed/unavailable with the reason. It never infers an empty result from the absence of a box.

The file tree follows the agent: a file the agent writes appears on its own, after a short quiet window, so a burst of writes produces one refresh rather than one per write. A refresh aimed at a workspace you have left is dropped instead of shown. The token and context numbers are turn-completion figures — they update when a turn reports them, not continuously.

### Session panel vitals

The Session panel starts with a read-only vitals block: status, recent-turn age, a shortened session ID, model/provider and thinking mode, context usage, cache read/hit counts, and whole-turn speed. `SPEED (turn)` is output tokens over the turn's wall-clock duration; it is not a decode-speed measurement. The context percentage is absent when no usable limit is known. Cache hit rate is absent unless input and cached-token counts are available and input is positive. `HIT / READ / NEW` means cached-token percentage / cached-token count / input-minus-cached count; the percentage is rounded to a whole number and capped at 100. A sparkline appears only with at least two valid completed-turn samples. The panel does not show a total turn count or a cache-write count because neither is measured by the available fields.

The ordered `sections` list in `[session_panel]` chooses which panel blocks appear and in what order. `vitals` is required and remains first; unknown IDs are ignored. A configured list seeds the display preference when no saved preference exists.

```toml
[session_panel]
sections = ["vitals", "session", "todos"]
```

The MCP servers section lists the daemon's server summaries and reported status. It
shows the number of rows on screen, indicates when additional rows are omitted,
and distinguishes an empty MCP table from an unavailable read. It is
informational and does not connect, disconnect, or change servers. `/mcps` uses
that same daemon-backed list; it says “MCP servers unavailable” when no
authoritative list is available, and marks tool/resource details absent from the
summary as unavailable rather than empty.

The Skills section lists the daemon's skill catalogue for the bound project and
labels each source. It distinguishes an unavailable catalogue from an empty one,
bounds the rows with an omitted-row note, and never reports a loaded-skill
count.

The Session panel's selectable sections share one collapsible presentation. In
the default order, Todos, Subagents, Jobs, MCP servers, Skills and Snippets
each have a focusable header that folds and unfolds its rows with Enter, Space
or `h`/`l`; a collapsed or empty section keeps its header, and the header
stays selectable. Rows keep their actions: Enter on a subagent opens its tab,
on a job opens job detail, on an MCP server opens the `/mcps` dialog, on a
skill activates that skill, and on a snippet inserts its title. Keyboard focus,
click targets and painting follow the same configured section order, and
navigation wraps at the first and last row. The former Agent Runs section is no
longer shown; Subagents is the panel's delegated-run surface.

### Editing Session panel sections

With the Session panel focused in Normal mode, press `e` to edit its visible
sections. Space toggles the highlighted row; `vitals` is required and cannot be
hidden, and the refusal is shown rather than silent. Uppercase `J`/`K` reorder
the selected sections within their flat ordered list — an unselected row cannot
be reordered. `h`/`l` page the editor, `i` opens its filter, and
Ctrl+U/Ctrl+D page any filterable list. Enter saves the selection; Esc cancels
and restores the exact order shown when the editor opened. The panel behind
the box reflects every toggle before you press Enter.

`e` is a Normal-mode panel gesture. The Session panel does not claim
Insert-mode keys, so `e` typed while the composer owns Insert stays composer
text; when the editor's own filter is in Insert, `e` is filter text.

### The agents panel

`/agents` opens the agents panel, which **manages** agents and subagents; it does not select the session agent. `Ctrl+A` still cycles the session agent, and nothing inside the panel changes it.

Every row carries the agent's name, where it comes from (built-in, global, project or worktree), its description, and the badges that describe its authority: `subagent`, `disabled` and `default`. A disabled agent is listed — it has to be, or it could not be restored.

On a narrow terminal, the description column is omitted rather than squeezed into stubs. An empty info box shows one dim em dash rather than an empty frame.

| Key | Action |
|---|---|
| `a` | Add an agent. You are asked for the scope first — global, project or worktree — and project is the default. The new file opens in the editor on a template that lists every option an agent file accepts: `name`, `description`, `mode`, `selectable`, `subagent`, `hidden`, `default`, `capability`, `permissions`, `model`, `tools` and the `role` field. |
| `e` or `Enter` | Edit the agent's file. A built-in opens an override instead. |
| `d` | Delete or disable. Press `d` twice to confirm. A custom agent's file is deleted. A built-in is **disabled** by writing `disable = true` — the built-in itself is never deleted. Pressing `d` on a disabled built-in removes the flag and re-enables it, with no confirmation. An agent with an override has that override deleted, and the message says which file was removed. |
| `r` | Restore: drop the override so the built-in definition applies again. |
| `s` | Move the agent between global, project and worktree. The current scope is marked. A built-in has no scope to move — it offers an override instead. |
| `j` `k` `g` `G` | Move the selection. |
| `Shift+Q` | Leave the panel and give the keyboard back to the composer. `Esc` is the mode switch, as everywhere else; while a scope question is open it cancels that question and leaves you in the panel. |

The three scopes are three real roots, not three names for one: **global** is the user's own agent directory, **project** is the catalog project's primary checkout, and **worktree** is the checkout this session runs in. A move creates the file at the target first and deletes it at the source second, so a failed move leaves the agent where it was.

## Repositories panel

`/repos` opens a keyboard-first repositories and sessions panel in Normal mode. It has a **Pinned** section (quick-switch slots) and a **Repositories** section listing each local repository by its folder name, followed by each active remote host (status icon, repository count and error detail) with its remote repositories nested. A repository or host row expands to its sessions; session rows carry the live status bubble and, while a turn is active, a single-line spinner at the right border. A host deleted in `/ssh` hides its remote repositories here (its projects, sessions and pins are kept) and re-adding the same endpoint shows them again.

Session rows support these keys:

| Key | Action |
|---|---|
| `j`/`k`, arrows | Move between rows |
| `g`/`G` | First or last row |
| `h`/`l`, Left/Right | Collapse/expand a repository or remote host; move to parent/child |
| `Enter` | Open the selected session, or fold a repository/host |
| `p` | Pin or unpin the selected session |
| `r` | Rename inline (`Enter` saves, `Esc` cancels, blank `Enter` keeps the old title) |
| `Delete`/`Backspace` | Delete the selected session (with confirmation) or remove a repository (with confirmation) |
| `a` | Archive the selected session (with confirmation) |
| `f` | Fork into the same worktree; titles increment (`Name 2`, `Name 3`, …) |
| `Shift+F` | Fork into a new managed worktree with the same naming |
| `n` | Open the new-session box |
| `Shift+A` | Add a repository: choose Local directory or Remote host |
| `Ctrl+d`/`Ctrl+u` | Page the list |
| `Ctrl+r` | Refresh the panel snapshot |
| `q`/`Esc` | Close the box |

The first 24 pinned sessions carry visible slot labels `1 2 3 4 5 6 7 8 9 0 - = ! @ # $ % ^ & * ( ) _ +`; later pins stay pinned without a label. Pin order is a stack: unpinning removes the slot and the later labels compact, re-pinning appends to the end. In the main composer's Normal mode, pressing a visible slot label switches directly to that pinned session; an empty slot does nothing. Pinned sessions keep every session key and stay owned by their repository.

**Adding and removing repositories.** `Shift+A` opens the add target choice. **Local directory** opens the directory picker at your home directory (`~`) through the daemon; **Remote host** opens the remote host picker listing saved hosts with status icons, repository counts and an **Add new host…** row. Choosing a host opens the remote directory picker (`Host: <name> <icon>` header); `a` or **Add new host…** opens the `/ssh` add form and a successful add continues straight to the new host's remote directory picker (closing `/ssh` cancels the hand-off). The picker keys are the same — `h`/`l` go to parent/open, `j`/`k`/`g`/`G` move, `Ctrl+d`/`Ctrl+u` page, `Ctrl+r` refreshes or retries, `d` opens a `New folder:` field, `Enter` or `a` selects, and `Esc` goes back (to the host picker for a remote host). Typed errors such as a disconnected host stay visible while `Ctrl+r` retries. Choosing a directory asks for confirmation and registers it as a repository; remote directories are registered on that host and sessions start at the remote root. Deleting a repository row asks for confirmation and removes the repository from the panel: its active sessions are archived under the project-removal cause and no files, workspaces or worktrees are deleted. Adding that repository (or remote directory) again restores it and unarchives only those project-removal sessions; sessions you archived yourself stay archived. Skipping confirmation with `Esc` or **No** cancels the pending action.

**New-session box.** `n` opens a three-column box for repository, worktree and branch. Column keys work in both browse modes:

| Key | Action |
|---|---|
| `h`/`l`, Left/Right | Move to the previous/next column |
| `j`/`k`, Up/Down | Move within the column |
| `g`/`G` | First or last item |
| `Ctrl+u`/`Ctrl+d` | Page the list |
| `i` | Filter the active column; the NOR/INS badge shows the input mode |
| `Enter` | Choose/advance; on the last column, start the session |
| `a` | Start immediately with the current selections from any column |
| `Esc` | Step back; close when on the repository column |

Worktree choices are **New worktree**, existing managed worktrees, and **Local root**; choosing an existing worktree or local root shows the current branch read-only, while **New branch…** opens an inline base/target field. Defaults resolve from the selected repository (or the last-worked repository when the box opens from a pinned row, then the configured default, then the first alphabetical repository), `[repos].new_session_worktree` (`new` default or `local`), and `[repos].new_session_branch` (`main` default). See [Configuration](configuration.md#repositories-panel-defaults). From a pinned row, `n` opens the default repository rather than the pinned session's repository. For a remote repository the repository column shows `· <host name>` after the name (the filter `i` also matches the host name), the worktree column offers **Remote root** only with a **Managed worktrees unavailable (R006)** note, and the branch column shows `unavailable (R006)`. Remote repositories always start at the remote root even if `[repos].new_session_worktree` is `new`; remote branches and managed worktrees require remote Git support (R006).

**Status bubbles.** Completed sessions show a green bubble, partially completed (subagent-in-progress) sessions blue, errored sessions red, and open or idle sessions gray. An active session shows a single-line spinner at the right border. Status is live: if the daemon restarts, previously completed, errored or partial rows show as open/gray until new turns run.

The Repositories panel is also a full-interface panel in `/panels`; `Shift+H/J/K/L` docks the box while you are not typing in an inline field (rename, filter, branch target or new-folder field keeps its letters as text). In the main composer's Normal mode, `[` temporarily puts Repositories on the left edge and a second `[` restores the previous left panel, including a hidden edge; see [Panels](#panels) for `]` and `\`.

## Git panel

`/git` opens the Git box; `/git changes` and `/git history` open it on that view, `/git diff [path]` opens the working-tree diff or the aggregate changes browser, `/git stage <path>` and `/git unstage <path>` stage or unstage that path in the Changes view, and `/git commit` and `/git push` open the commit preview and push-options boxes. A missing path or an invalid form leaves the panel open with its usage notice.

The Git panel is also listed in `/panels` as **Git**; selecting it docks the box into the side column without a modal overlay, and `Shift+H/J/K+L` moves it like any other panel. All Git reads and mutations remain daemon-owned: the panel asks the daemon for changes, history, diffs, staging, commits and pushes, and never runs `git` itself.

## Debug panel

`/debug` opens the hosted **Debug** panel (title `DEBUG`, config key `debug`); `/panels` also lists it as **Debug**, and selecting it docks the same surface. The TUI never spawns an adapter or derives debuggee state: every value is a daemon answer, read through `DebugRead` and changed through `DebugControl`.

**Before a session** the panel lists stored breakpoints (`path:line`, with unverified entries marked) or `No Breakpoints Set`, existing debug sessions, and the session launcher: **New Session** opens the configuration picker populated from the daemon's launch and attach configurations (`label · launch|attach · adapter`), **Edit debug.json** opens `.codegg/debug.json` through the project-document path, **Debugger Docs** points at `docs/debug.md`, and **Debugger Extensions** lists the daemon's adapters and whether each is available. In the picker, `j`/`k` select, `Enter` launches the selected configuration, `Esc` or `q` returns to the launcher, and `r` refreshes.

**With an active session** the panel shows the session label, state and stop reason; the controls line (`c` continue, `p` pause, `n` next, `i` step-in, `o` step-out, `s` stop); `Threads`; `Call Stack` for the selected thread; `Variables` for the selected frame's scopes; `Watches` (add with `w`, remove the highlighted watch with `d`); and `Console` (input with `:`, output tail plus scroll). `Tab`/`BackTab` cycle sections, `j`/`k` move within the focused section, `Enter` selects a thread or frame, `r` refreshes, `q` closes the box, and `Esc` cancels an open prompt or backs out of the picker; otherwise it closes the box from Normal mode. The console shows the newest eight rows and a bounded earlier-line count; within the Console section `k` scrolls toward earlier lines and `j` back toward newer ones.

**Failures and termination.** A failed read or control keeps the last daemon snapshot and shows a bounded notice naming the error code; it does not clear the active session. When the daemon terminates the session the panel returns to the launcher and states the reason.

**Editor gutter and F9.** The editor draws breakpoints from the daemon-populated panel state: `●` beside lines in the stored breakpoint list, `▶` beside the stopped execution line when its source path matches the open document, with the execution row highlighted. The execution marker wins when both apply. In Normal mode `F9` toggles a daemon breakpoint on the cursor line: when the breakpoint cache is stale it first loads the daemon's breakpoints, then sends the updated line set; non-project documents are refused with an editor notice. In Insert mode `F9` keeps the syntax-highlight refresh.

## SSH hosts

`/ssh` opens the **SSH Hosts** box listing saved remote hosts sorted by display name. Each host row shows a status icon, display name, endpoint (`user@host:port`) and status label: green `●` connected, red `✕` error, or gray `○` disconnected. The icon colours are fixed traffic-light colours independent of the active theme. While connecting, the selected row shows `connecting…`. Expanding a host (`l`/Right) shows its endpoint, auth mode, config source, typed error detail and — for an untrusted host key — each unauthenticated fingerprint with the `codegg remote trust …` CLI command; the box never trusts a key itself.

Host list keys (Normal mode):

| Key | Action |
|---|---|
| `j`/`k`, Up/Down | Move between hosts |
| `Ctrl+d`/`Ctrl+u`, PageDown/PageUp | Page the list |
| `h`/`l`, Left/Right | Collapse/expand host detail |
| `i` | Enter the list filter (INS); type to narrow, `Enter` returns to Normal keeping the query, `Esc` leaves filter mode |
| `Enter` | Force a connection attempt for the selected host |
| `a` | Open the add form |
| `d` | Delete the selected host immediately (stops its connection, removes its credential and tombstones the host; remote repositories and sessions are neither archived nor deleted and return when the same endpoint is added again) |
| `r`, `Ctrl+r` | Refresh the host list |
| `q`, `Esc` (Normal) | Close the box |

**Add form.** `a` opens `SSH Hosts · Add` with fields Name, Host (required), Port (default `22`), User, Password, Identity (`none`/`file`/`agent_socket`), Identity path, Config source (`codegg` default / `system`) and Node binary. `Tab`/`Down` and `BackTab`/`Up` move between fields; `Left`/`Right` or `Space` cycle Identity and Config source; `Enter` saves and `Esc` cancels. The password field is masked as `••••••••`, write-only, and cleared on submit or cancel; it is never shown in the list, transcript, toast, audit or logs. Validation errors stay in the form (for example `Host cannot be empty`); a daemon refusal keeps the fields, clears the password, and shows the typed error. Adding a host triggers the daemon's automatic connect with retry/backoff.

**Trust and security.** The TUI never spawns SSH or reads key files. Every operation is a daemon request, and the daemon owns host storage, credentials, connection state and audit. A host with an untrusted key shows its unauthenticated fingerprint and the CLI trust hint; trust is only established through `codegg remote trust`, never in the dialog.

## Workspace view

`/projects` is the central full-frame project → workspace → worktree surface.
It keeps the existing Chat panel docked on the right and paints the shared composer
at the bottom; the composer badge names its destination before typing. From the tree
in NOR, `Shift+H` focuses that composer, `Shift+L` focuses Chat, and `Shift+X` leaves
the route and restores the session composer. Those are tree keys: while a text
surface has the keyboard — the route composer, a panel draft, the filter, the member
form or a launch branch — a shifted letter is typed text and no route verb fires.
The route does not create a second chat buffer.

- `j`/`k` move, `g`/`G` jump, `Space` expands/collapses a project or workspace,
  and `h` collapses or returns to the parent.
- `Enter` on a project opens its project tab. `Enter` on a workspace or worktree
  reveals its worktrees and project membership in the main panel.
- `i` filters in INS; `Esc` returns to NOR, then clears the filter or closes the
  current inline section before it leaves the route. While filtering, `Enter`
  activates the selected row; `Tab` and other unsupported keys pass through, and
  the title hint is `type to filter · Enter reveal · Esc back`.
- `n` opens the full-height new-session flow for the selected workspace or worktree:
  an existing managed worktree, or a new checkout with a base branch and either the
  daemon's automatic `codegg/worktree/<id>` branch or a name you type.
- `d` opens project detail in the main panel. `a` registers a local project in
  the tree; in a revealed workspace/team section it opens add-member. `t` loads
  membership for the selected row's project, and the add-member form keeps that same
  project identity.
- `e` edits the selected project and `s` arms then archives/restores it. On an
  active row, `x` explains that archive comes first and sends no request — it does
  not open the confirmation and it never destroys from this surface. The destroy
  step lives in the global Project Picker (`Shift+F` / `F`): `Tab` includes
  archived projects, then `d` opens the counted destroy confirmation. The route has
  no archived-list mode of its own. These lifecycle forms remain in the main panel.
- `/worktree` manages this project's worktrees and never opens this route. On its own
  it opens a box listing them; `Enter` switches, `n` creates, `d` removes, `Esc` closes. `/worktree `
  lists the `new` subcommand first and one row per worktree under it, and
  `/worktree <name>` switches directly. `/worktree new` creates a worktree on the
  daemon's generated branch and switches to it; `/worktree new <name>` uses the name you
  typed. The rows are one bounded `ManagedWorktreeList` answer for the session's
  **project** — the daemon resolves the workspace to its project and lists every checkout
  of it, so the box lists them from inside any checkout rather than only from the
  workspace a launch happened to start in. An unknown name is refused in the box when the box is open and as a toast when it is
  not, so a refusal typed at the prompt is never silent. `d` removes the selected
  worktree after a second `d` confirms it; the row this session is running in is
  refused, the confirmation is cancelled by `Esc`, and any other refusal is the
  daemon’s own wording — a stale lease generation, a live lease, or a checkout whose
  health forbids removal.

The **Workspace** panel (`/panels`) lists the project catalog for a quick switch
without opening the whole view.

## Sessions list

`/sessions` shows the current workspace by default; `w` switches to the whole
project. A session launched into a managed checkout appears under the workspace that
launched it, even though it runs in the checkout's own directory.

`e` shows or hides sessions with no messages. Rows with no messages are hidden by
default, except the session you are in. `C` counts them first: press it once to see
how many would go, again to delete them. Nothing is deleted until the second press,
and the active session is never included.

## Transcript

Tool calls and reasoning details are collapsed by default. Select a row to expand it. Use `Ctrl+Alt+O` to expand or collapse all details.

While the model is thinking or streaming, an activity line sits at the bottom of the transcript beneath the streamed text: a spinner, a thinking phrase from a bounded pool that changes as the phase progresses and rotates about every three seconds, and the elapsed seconds. The same 100 ms spinner cadence drives the glyph and phrase. Waiting-for-approval, retry and running-tool lines keep their exact labels so a wait or retry is never hidden behind a phrase.

Opening a previous session reloads its saved messages from the daemon. The transcript is populated only from rows the daemon returns; if reading or decoding those rows fails, the TUI shows an error instead of presenting the failure as an empty conversation.

A persisted media transcript part renders as a bounded placeholder naming its kind, the available dimensions or size, and its artifact handle. The payload itself is never rendered inline.

`/advisor` is the advisor's control surface, and it acts on **this checkout**. The bare form opens the shared model picker in an advisor-target mode, where `Enter` writes the advisor's model and leaves the session's model alone; `/advisor on` enables it, `/advisor off` clears every advisor preference for the checkout, and `/advisor model <provider/model>` sets the model without enabling it. `/advisor status` reports whether consultation is off, resolved, or configured but unresolvable, names the scope it read, and —when configured —shows the resolved provider/model, the deadline, and that the entire conversation—including tool results—is forwarded. There is no per-turn limit on consultations. A checkout with no advisor preference follows the `[advisor]` configuration exactly; a preference can narrow what the configuration allows but never widen it. A running advisor row shows frontend-observed elapsed time; the call takes no arguments, so the row shows no target. `/stop` stops the turn. The row does not show the advisor model because `ToolStarted` and `ToolCompleted` do not publish it. Completed advice remains behind the ordinary collapsed tool-output disclosure.

## Notifications

A toast announces something you might have missed: a subagent that finished while you were reading
elsewhere, a job that failed, a message that arrived. It is not a receipt for a key you pressed, and
not a second copy of a panel you are already looking at — when you can see the change, the change is
the feedback.

A transient message floats at the top right of the frame, over any open panel column, and never covers the input box. It takes no row from the transcript or the composer, and it fades on its own.

Short command output — usage, lists, reports and structured results — opens in a scrollable info dialog rather than a toast, so it stays readable after a box would have faded. Toasts carry only the missable events above.

Prompt-state confirmations render where the state lives. While a shell-run question is armed, the composer names the run (`ASK #<id>`), says what the next submission asks, and the footer names `Enter` and `Esc`; the first stop press arms a second-press confirmation in the footer, and the sessions list shows the armed cleanup count and its confirming key.

An error is never only a toast. The same message is also in the transcript, in the panel that
failed, or in an info dialog, because a toast is gone in a few seconds and a fault you cannot read
is a fault you cannot report.

A refusal names what it needs. A command that requires a daemon, an active session, a session bound
to a workspace, or a non-empty prompt says which of those is missing instead of returning without a
word, and the goal starters report a refusal to you rather than only to the log. Where the missing
thing is the daemon, the message points at `/doctor`.

`/toast` shows what this session has notified you about: the level, how long ago it fired, and the
message, newest last. `/logs` shows the same records after the daemon log tail. The history is kept
in the running TUI — 50 records, most recent kept — so it starts empty when the TUI starts and is
never written to disk.

While you are attached to one session, an agent question, stop, failure or subagent stop in another session shows a toast naming the class and the origin's project and session (for example `Agent question: Project / Session`); it never switches the session you are viewing, and your own session's event is not duplicated as a crossing toast. Set `notifications.cross_session` to `false` to suppress these toasts; it defaults to `true`, is read when each notification arrives, and nothing is replayed when you turn it back on.

## Prompt queue

Open `/queue` to manage prompts submitted while a turn is running. Use `j` and `k` to move, `a` to add, `e` to edit, `[` and `]` to reorder, `d` to delete, and `s` to send a selected prompt to the running turn when possible. If no turn is running, the prompt remains queued for the next turn.

## Snippets

`/snippet` opens a box over the daemon's own snippet store. `j` and `k` move one row, `h` and `l` jump to the first and last row, and `Ctrl+U`/`Ctrl+D` (or PageUp/PageDown) page. `a` opens an empty editor, `e` opens the highlighted record, and `d` arms a visible confirmation: `y` deletes and `Esc` cancels. `i` enters the shared filter; while the filter is in Insert mode, `h`, `j`, `k` and `l` are ordinary text.

`Enter` in the editor writes through the revision compare-and-set. A conflict re-lists and says the record changed elsewhere; the box never retries the write on its own, and a refused write leaves the box open with its content. `Tab` and `BackTab` move between the title and the body, `Alt+Enter` (or `Ctrl+J`) inserts a newline in the body, and `Enter` saves. An empty title or body is refused by name; an over-bound body is refused with the daemon-reported limit and is not truncated.

`/snippet ` and `/snippet edit ` offer a bounded list of prefix-filtered titles from the same daemon-backed list. Choosing a row inserts or edits that title; typing an exact title remains available even when it is not among the completion rows. `Enter` on a listed box record or an activated Session panel row inserts its body into the composer at the caret, using the same title-resolution path. The insertion is literal: nothing is expanded, nothing is executed, and no turn starts.

Snippets live in the daemon's own store and survive a restart. A snippet's title is a label, not an identity: if two snippets share a title, `/snippet <title>` refuses and names the count and every id rather than picking one. Unknown, loading, verified-empty and unavailable panel states are distinct; a failed read paints `snippets unavailable` — never an empty list.

`/snippet import <path>` reads a snip-it library file and writes every record it accepts into the
daemon's store. `/snippet export <path>` writes every stored record, tombstones included, as one
snip-it library file.

Both forms run through the daemon, because the daemon owns the store and the file. The box refuses
an empty or relative path before sending anything, so the daemon never resolves a library path
against its own working directory. A missing path is refused with a sentence. An export refuses a
path inside a checkout and names the checkout. `export <path>` also refuses to replace an existing
file and names it; `export <path> --overwrite` is the explicit confirmation that replaces it.

An import commits the records it accepts and names every record it refused: the field (`id`,
`command`, or the store's own bound) and the sentence that refused it. A refused record is absent,
never half-written, and a failure to read the file commits nothing. The summary says how many
records were imported, skipped and refused; the skipped count is an identical record the store
already held. The daemon reports at most sixteen refusal rows and says how many more it did not
list. The import report renders as its summary line plus one row per refused record naming the
field and the sentence; a file-level refusal renders the sentence alone and leaves the box's list
untouched, so a refused file is never painted as an empty library.

What is refused: a file that mixes `[[Snippets]]` with `[[snippets]]` (`snp 1.3.2` fails on such a
file silently, so this reader refuses it with a sentence instead of reporting an empty library); a
file that is not valid TOML; a record with no id; a record that repeats an id an earlier record in
the same file carries; a command over 16 KiB or carrying a NUL. A description longer than 256 bytes
is stored, not refused — the box truncates it for display and never in storage. An unknown key
is ignored.

An imported id is stored verbatim, including a `legacy-` digest, and export re-imports to the same
record set. The export is a snip-it library file, not this daemon's store. An export that cannot
write reports the path it refused.

## Tasks and subagents

Press `Ctrl+T` to see todos, active subagents, and live jobs. Center tabs use `Shift+N` and `Shift+P` to move between them and `Shift+X` to close the active one. Opening a subagent from the sessions panel or the task overlay selects its center tab. `Esc` in a subagent tab returns to the main buffer without closing the tab or stopping its run; the tab remains open until `Shift+X` closes it. The strip above the transcript carries the main conversation, every open subagent run and every open file, so a reader can move between a run and the file it is changing without leaving the center. A subagent view longer than its viewport shows a scrollbar in a one-column gutter and scrolls with the viewport keys and `PageUp`/`PageDown`; content that fits uses the full width and shows no scrollbar. Use the tab or task view to inspect work without treating its display name as a durable identifier.

Use `/subagent-send` to address a running subagent through the current turn. The message is sent to the agent running that turn, which decides whether to relay it; it is not delivered directly to the child.

A failed subagent is reported as a durable notice on the next turn boundary, including after `/retry` or a follow-up turn. `/retry` never restarts a child; continuing a failed child requires an explicit task action from its parent.

## Approval and sandbox

Approval and sandbox are separate settings. Approval controls how a request is reviewed. The sandbox controls filesystem authority and does not by itself isolate network access.

| Setting | Behavior |
|---|---|
| `interactive` approval | Ask the user to answer escalations |
| `automatic` approval | Use the configured automatic reviewer; explicit denies remain final |
| `yolo` approval | Skip approval prompts; explicit denies and sandbox restrictions still apply |
| `read-only` sandbox | Deny filesystem writes through the selected containment backend |
| `workspace-write` sandbox | Allow writes within the authorized workspace roots when supported |
| `full-host` sandbox | Opt out of CodeGG filesystem containment |

Use `/approval` and `/sandbox` to choose these settings. The CLI equivalents are `--approval-mode` and `--sandbox`. If a required filesystem sandbox cannot be applied, CodeGG refuses to start the target. See [docs/security-semantics.md](security-semantics.md).

A mid-turn change takes effect on the active turn as soon as the daemon confirms it. The status line shows the confirmed mode and sandbox profile (for example `yolo · workspace-write`; Automatic without a configured reviewer adds `(reviewer unavailable)`). Read-only tools and workspace reads and writes inside the authorized roots proceed without prompting when the sandbox profile permits the operation; paths outside the roots, destructive or host-mutating shell operations, sensitive paths and stored denials still escalate or deny under the configured approval mode. Switching to `automatic` or `yolo` dismisses pending approval dialogs because the daemon re-evaluates those waits under the new mode; Automatic re-prompts when the reviewer defers or is unavailable. Switching to `interactive`, or an unrelated policy update while interactive, keeps the mounted dialog and its queue. Approvals that arrive while one is on screen wait in a queue, and answering or denying the visible one promotes the next queued request. A failed or stale policy update leaves the cached policy and pending approvals untouched and reports the error.

## Shell and terminal

Selecting the Terminal panel loads and paints its shell but leaves the keyboard in
NOR; press `i` to type into the process and `Esc` to read again.

The terminal runs in the active workspace and does not require a chat session.
Selecting the Terminal panel starts its shell through the local daemon; if a
session is attached, its workspace binding takes precedence. A workspace without
a canonical daemon binding is refused rather than redirected to the process's
current directory. The empty panel does not ask you to press a key to start a
shell because selecting it starts shell creation.


Prefix a command with `!` to run it as a human shell command. A single bang keeps its output out of the model context. Double bang, `!!command`, stages bounded output for a later submitted turn. Use `/shell list`, `/shell show <id>`, `/shell expand <id> stdout|stderr [range]`, and `/shell kill <id>` to inspect recent runs. In a shell detail view, `i` includes output, `a` arms the composer to ask about that run (Enter submits; Esc cancels), `r` reruns, `k` kills, and `e` expands output; these panel actions replace the former `/shell-include` and `/shell-ask` wrappers. `/shell-rerun <id>` remains available.

Use `/terminal` to open an interactive terminal. Its `attach`, `resume`, `show`, and `focus` forms share the `/terminal` identity. It uses the local daemon and can be docked as a panel. See [docs/cli.md](cli.md) for remote server and attach commands.

## Files and editor

Use `/files` or `Ctrl+T` to browse the active workspace; the keys are in [Browsing files](#browsing-files). The editor has its own Normal and Insert modes. Press `Space` in the editor to toggle the menu of keys it offers, and `Space ?` for its command palette. LSP setup and diagnostics are covered in [docs/LSP.md](LSP.md).

The editor tab survives a restart. Closing the TUI and starting it again in the same home reopens the file you were editing and puts the cursor and the viewport back where they were. The remembered value is a workspace-relative path plus the cursor position — never the file's contents and never an absolute path — and it is restored only for the project and workspace the file was opened in. The TUI does not decide which directory that is: the daemon still authorizes the open, so a file that has since been moved or is no longer inside the workspace opens nothing.

## Browsing files

`Ctrl+T` opens a tree pane beside the editor; `/files` opens the same navigator as a box you can dock into the side panel with `Shift+L`. Both read the same navigation and the same selection, so the keys below mean the same thing in both. The **filter** is the one thing they do not share: the Ctrl+T pane's filter lives in the app's tree state and the `/files` box keeps its own.

| Key | What it does |
|---|---|
| `j` / `k`, `↓` / `↑` | move the cursor |
| `Ctrl+d` / `Ctrl+u` | page down / page up (two thirds of the pane) |
| `Enter` | **toggle**: a directory opens when closed and closes when open, and the **cursor never moves**; a file is opened in the editor. Stepping in and out are `l` and `h` |
| `l` / `→` | **peek into** that directory: a closed folder opens in place and the **cursor stays on the folder**; an open one is entered. On a file it opens the file |
| `h` / `←` | **close** the open directory the cursor is on; otherwise go up one level |
| `i` | type a filter into the pane, the rows narrow as you type |
| `n` | **new file** in the selected directory: type the name inline by its icon |
| `d` | **new directory** in the selected directory: type the name inline by its folder icon |
| `r` | **rename** the selected file or folder inline: the name field replaces the row |
| `u` | **undo** the last rename in this workspace |
| `Shift+U` | **redo** the last undone rename in this workspace |
| `Shift+D` | **duplicate** the selected row in its directory |
| `Shift+C` | **copy name** to the clipboard and mark the row as the paste source |
| `Shift+P` | **paste** the marked source into the selected directory |
| `Delete` | move the selected row to the system **trash** (confirmed, undoable) |
| `Shift+Delete` | **delete permanently** (confirmed, not recoverable, never undoable) |
| `Ctrl+r` | **refresh**: re-list the current directory |
| `Esc` | leave the filter mode, keeping the filter; cancel an inline create or rename; in Normal mode, clear the filter |
| `q` | close the **box**, in the docked panel it does **nothing** |
| `Shift+Q` | close the box / **leave** the pane |

`l` **peeks** rather than re-rooting. A closed folder opens in place and the **cursor stays on the folder**, so the parent and its siblings stay on screen and the selection does not drift down a row. Press `l` again on a folder that is already open and the cursor steps into it, onto its first child. `Enter` is the same motion. Only when the listing has run out of room does the scope slide, and it slides to the directory's **grandparent**, the shallowest scope in which the directory's children fit back inside the listing; the cursor stays on the folder there too. The workspace root never changes: the scope is a view of the workspace, not a working directory. `h` is the mirror, so the pair reads as a horizontal motion: `l` goes right (deeper), `h` goes left (shallower). `h` closes the open directory the cursor is on, wherever it is, and the cursor stays on it; a row that is not an open directory goes up one level instead, and a top-level row of a scoped listing slides the scope back up.

The filter is **panel-local**: `i` opens it, the rows narrow as you type, and `Esc` leaves the filter mode while **keeping** the filter.

**Creating and renaming stay inside the daemon's authority.** `n`, `d` and `r` open a one-name field by the file or folder icon: a new file or directory sits as the first child row of the selected directory, and a rename replaces the selected row's name in place. Type the name (a space is text), `Enter` applies it, and `Esc` or an empty `Enter` cancels without changing anything — an empty rename never deletes the row. A name that is `.` or `..`, contains `/` or `\`, or contains a control character warns and leaves the field open to correct; the daemon still validates every name and path. On success the listing refreshes and selects what was created or renamed; a refusal or a daemon that does not support file changes shows the daemon's message and leaves your files alone. Nothing is written on the TUI host.

`u` undoes and `Shift+U` redoes a rename through the daemon's history. The history lives **in memory on the daemon**: it holds up to 32 operations per project workspace, redoing is cleared by a new change, and it is forgotten when the daemon restarts or the workspace is archived. A rename that cannot be reversed safely (for example because a file now exists at the destination) is refused with its message and the rest of the history is kept. The keys always ask the daemon: whether undo or redo is available is the daemon's answer, never inferred by the TUI. `Ctrl+r` refreshes the listing now that `r` renames.

`Shift+D` duplicates the selected row in its directory; the daemon chooses the name with the free ` copy` suffix rule (`foo.txt` → `foo copy.txt`, directories and dotfiles follow the same rule, collisions advance ` copy 2`, ` copy 3`, and so on). `Shift+C` copies the selected row's name to the clipboard and marks it as the paste source, and `Shift+P` pastes that source into the selected directory (a selected file's parent, or the current scope root when nothing is selected). Pasting into the source's own directory behaves like duplicate; pasting into another directory keeps the original name and refuses rather than overwriting an existing entry. With no marked source `Shift+P` does nothing. A clipboard failure is reported honestly and still marks the row; the marker is cleared when the workspace changes or the app restarts, and repeated pastes keep it.

`Delete` asks before moving the selected row to the system trash, and confirms that undo can restore it while the daemon is running (`u` / `Shift+U` undo and redo the trash move; a restore refuses when the original path is occupied or the trashed entry is gone). `Shift+Delete` asks before deleting permanently, with a confirmation that says it is **not recoverable and cannot be undone**; permanent deletion never enters undo/redo. Cancelling either dialog changes nothing, and a confirmation whose selection or active checkout changed while the dialog was open is cancelled instead of acting on something else. On a platform without a supported trash adapter the daemon refuses recoverable delete and never falls back to permanent deletion. Duplicate, copy, trash and permanent delete all run in the daemon; the TUI writes no files.

**Changed files are marked from the daemon's view of the workspace.** Files with uncommitted changes — including untracked files — show their name in the changed-file highlight colour in both the `Ctrl+T` tree pane and the `/files` or docked `Files` surface, and a folder is marked when it contains one of them. Opening a changed file highlights only its changed line numbers in the editor's gutter with the same colour; the code text and the current-line background are untouched. The marks come from the daemon's read-only `WorkspaceChanges` git read, never from the TUI. They clear on the next refresh after a commit or revert — the tick while a files surface or editor is open, `Ctrl+r`, reopening or refocusing the panel or editor, or saving the file. Unsaved edits are not compared locally: the gutter reflects the last daemon answer and refreshes after you save. When the daemon reports a truncated change set or line range, the included entries are still marked; older daemons without the read simply show no marks and the TUI never probes git itself.

**Where you are, three ways.** The title is a breadcrumb (`workspace › src › tui`) and every row is drawn one level further in for each component of that trail, with a `├─` / `└─` guide to the directory it belongs to. The indent is drawn **relative to the scope**, not to the workspace, so a deep scope does not flatten into a wall of guides.

### Where the keys are

**The line just above the input is where a panel's keys live, including the keys of a panel you have docked but not yet entered.**

When `/files` is running in the side panel, that line reads

```
▌ Files · Shift+→/Shift+L in · j/k move · ^d/^u page · l/→ peek · …
```

## Editor language features

Opening a file puts you in `NOR`, not `INS`. It is a surface you read before you
type into, and `i` is one keystroke away. `NOR` gives the keyboard to the Helix
verbs: `hjkl` and the arrows move, `Ctrl+d`/`Ctrl+u` page, `e`/`b` jump by word,
`W`/`B`/`E` jump by WORD, `v` selects by character, `x` selects the whole line, `d`
deletes the selection, `c` deletes it and drops you into `INS`, `y` copies it into
the selected register, and `p`/`P` paste it back.

`m` is the match mode: `m m` jumps to the mate of the bracket under the cursor, `m s`
surrounds the selection, and `m a` and `m i` select a text object. `i`/`a`/`I`/`A`/`o`/`O`
enter `INS`, where typing goes into the file and `Esc` returns. `u` undoes and `U`
redoes along the branch you are on, and `Alt+u`/`Alt+U` walk the same history in
creation order. `Ctrl+s` saves and `Ctrl+r` resyncs the replica after a transport
failure. Each of those chords has exactly one owner.

In the editor, `Alt+o` expands the selection to the next enclosing syntax range and
`Alt+i` contracts it to the previous range. `Alt+.` repeats the last find or motion.

### Editor profiles: Helix and VIM

The editor has two keymap profiles. **Helix** is the default; **VIM** is an
opt-in profile with its own Normal and Visual grammar. `/vim` from the composer,
or `:vim` from the editor's command line, switches to VIM. `/helix` or `/hx`
from the composer, or `:helix` / `:hx` from the editor, switches back to
Helix. The switch is immediate and global: the open editor, its bindings, the
TUI bindings, the help rows and the panel bindings all follow the active
profile. The choice is saved to the global `vim_mode` setting and restored on
the next launch; it is not per file or per workspace. If the setting cannot be
saved, the switch still takes effect and a toast and editor notice report that
the save failed.

The editor's bottom row names the active profile — `VIM` or `HELIX` — beside the
document status, and help opens with `Editor profile: VIM` or `Editor profile:
Helix`. A transient editor notice (for example the profile-switch confirmation)
can take the row instead, and the profile label returns after the next edit
clears it. Switching while the editor is in Insert mode returns it to Normal on
the character you just typed; switching from a Visual selection clears the
selection. A document opened or restored after the switch follows the active
profile.

In the VIM profile, Normal and Visual keys belong to VIM. The editor's global
tab chords do not take a key from VIM Normal or Visual mode, and the Helix
space menu is not opened there. Insert mode still types ordinary text, and
`Esc` returns to Normal.

VIM supports counts and the stock motions `h j k l` and arrows, `w b e W B E`,
`ge`/`gE`, `_`/`g_`, `0 ^ $`, `gg G`, `g0`/`g$`/`gj`/`gk`, `f F t T` with
`;` and `,`, `%`, `{ }`, `( )`, `H M L`, `Ctrl+d`/`Ctrl+u`/`Ctrl+f`/`Ctrl+b`,
and `Ctrl+v` block selection. Operators `d`, `c`, `y`, `>`, `<`, `g~`, `gu` and
`gU` take motions, counts, doubled forms (`dd`, `cc`, `yy`, `>>`, `<<`, `g~~`,
`guu`, `gUU`) and text objects: words (`iw`/`aw`, `iW`/`aW`), pairs
(`i(`/`a(`, `i[`/`a[`, `i{`/`a{`, `i<`/`a<` and their closing aliases including
`b` and `B`), quotes (double, single and backtick pairs), sentences
(`is`/`as`) and paragraphs (`ip`/`ap`). `J` joins with one space and `gJ` joins
without a space. The other Normal edits are `x X D C Y S s r ~ p P`, `Ctrl+a`
and `Ctrl+x` to increment and decrement the number under the cursor, `u` and
`Ctrl+r` for undo and redo, `.` to repeat the last insert, `/` and `?` search
with `n N * #`, `:` command lines, `zz`/`zt`/`zb` view alignment, and `i I a A
o O` to enter Insert. Visual mode has character (`v`), line (`V`) and block
(`Ctrl+v`) selections; `o`/`O` swap the selection ends, and `d x D X c s C S y
Y > < r ~ u U p P` operate on the selection, with text objects selecting the
object directly. Indent operators use the document's detected indent unit (four
spaces when the file has none); a `>`/`<` operator with an empty range indents
the cursor line. `Ctrl+a`/`Ctrl+x` preserve the digit width of hexadecimal and
leading-zero octal numbers and leave decimal output unpadded; a leading-zero
number containing `8` or `9` is decimal.

All VIM edits use the editor's single undo/redo history, edit funnel and
register store. Registers are the unnamed register (`""`), named registers
(`"a`–`"z`), the blackhole register (`"_`), and the read-only search register
(`"/`); writing to the search register is refused with a notice, and reading an
empty or unknown register reports the refusal. The search register holds the
last accepted search pattern. A read-only attachment refuses VIM edits and
pastes with the editor's read-only notice, while yanks still copy without
changing the document.

The Helix profile's keys, space menu and configured `editor.toml` bindings are
unchanged when the profile is Helix, including the default configuration.
In VIM Normal mode, a configured `editor.toml` editor binding — including a
multi-key prefix — runs before VIM motions; an armed VIM gesture, operator,
visual selection or count keeps priority, and a key no binding claims falls
back to VIM. `editor.toml` keymap bindings also apply to the global, composer
and panel maps.

### Parity and deliberate divergences

Both profiles were audited against stock Helix 25.07 and Vim 9.1; the audit
matrix and local comparisons live in
`/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`.
Helix Normal mode adds `Home`/`End` line bounds, `Ctrl+b`/`Ctrl+f` full-page
motion and `Ctrl+a`/`Ctrl+x` number increment/decrement (sharing the VIM
helper and rules); Insert mode adds `Home`/`End`/`PageUp`/`PageDown`.

These stock behaviors remain deliberate divergences and are not implemented:

- Shared-profile conventions: Helix `End`/`$`/`gl` park at the line content
  boundary (stock Helix selects the last character; insertion at the boundary
  appends at line end); Helix `Ctrl+a`/`Ctrl+x` increment the number token
  under the cursor with VIM's rules (stock Helix increments the current
  selection, so a one-character selection changes one digit); VIM indent
  operators use the detected indent unit rather than `shiftwidth`; VIM `gq`
  reflow is unbound.
- Vimscript, plugins, Helix crates/plugins, VIM macros (`q`/`@`) and marks
  (`m`/`'`), and VIM's numbered/special registers beyond the named (`a`–`z`),
  unnamed, blackhole and read-only search registers.
- VIM replace mode (`R` is unbound in VIM; Helix `R` still replaces from the
  register), `.` repeating only the last insert rather than an operator change,
  increment/decrement in Visual mode, the full ex command language beyond the
  editor's own `:` commands, and window commands such as `Ctrl+w`.
- Jumplist stepping `Ctrl+o`/`Ctrl+i` (terminal input cannot distinguish them
  from existing bindings), and in Insert mode `Ctrl+r` register insertion
  (reserved for replica resync; `Ctrl+x` opens completion).
- Helix `Ctrl+s` saves the buffer rather than selecting all matches; `g|` (go to
  column), sticky view `Z`, horizontal-centre `zm`, `gw` labels, tree-sitter
  navigation (`Alt+p/n/a/I/e/b` and the unimpaired families beyond the
  documented diagnostics), the changed-file picker `space g`, global search
  `space /`, window mode `space w` and debug `space G` are not bound.
  Unsupported space-menu leaves report why rather than acting.
- Multi-selection and tree-sitter features stay Helix-only; VIM runs one cursor
  and does not run Helix tree-sitter motions.

### History gestures

`Alt+u` and `Alt+U` are `NOR` gestures. In `INS` they are inert: the `INS`
catch-all covers unmodified and `Shift`-modified keys only, so an `Alt` chord
reaches the input box rather than vanishing.

### Insert-mode chords

| Chord | What it does in `INS` |
|---|---|
| `Ctrl+h` | delete one character backward |
| `Ctrl+d` | delete one character forward |
| `Ctrl+j` | insert a newline |
| `Ctrl+k` | delete to the end of the line |
| `Ctrl+u` | delete to the start of the line |
| `Ctrl+w`, `Alt+Backspace` | delete the previous word |
| `Alt+d`, `Alt+Delete` | delete the next word |
| `Ctrl+x` | open the completion popup, staying in `INS` |

The two word deletions stop at the line boundary: `Ctrl+w` in column zero
deletes nothing rather than reaching into the line above, and `Alt+d` at the
end of a line does not eat the newline.

To reload from disk and throw the local draft away, use `:e`. It used to be `R`,
which now means something else, see [Change verbs](#change-verbs).

### Change verbs

| Key | What it does |
|---|---|
| `"` + name | select the register the next `y`, `p`, `P` or `R` uses, see [Registers](#registers) |
| `p` / `P` | paste after / before, from the selected register |
| `y` | copy the selection into the selected register, and the system clipboard |
| `d` / `Alt-d` | delete the selection, `d` yanks into the unnamed register, `Alt-d` yanks nothing, and neither touches the clipboard |
| `c` / `Alt-c` | delete the selection, or the character under the cursor, and start typing, the same `d`/`Alt-d` split |
| `r` + char | replace the selection, or the character under the cursor |
| `R` | replace the selection, or the character under the cursor, with the selected register's text |
| `~` | flip the case of the selection, or of the character under the cursor |
| `` ` `` / `` Alt-` `` | set that text to lower / upper case |

**The delete does not touch your clipboard.** Helix's `d` yanks into a
register and `Alt-d` is the spelling that does not, and that is now the whole
truth here: `d` and `c` write the **unnamed register** (so `d` then `p` moves
the text you just cut) and `Alt-d` and `Alt-c` write nothing at all. Neither
pair ever reaches the system clipboard, so a delete cannot overwrite what you
copied for the edit you are making. Copying on every delete would clobber
it, so the two pairs were bound ahead of time. `"_d` and `"_c` are the
blackhole's spelling of "delete and yank nothing" for anyone reaching for
Vim's gesture.

`y` over several selections copies them in reading order into the clipboard as
one piece of text, so the order you see on screen is the order you get.

**Paste reads the selected register**, and the unnamed register is seeded from
the system clipboard when a document opens and kept in step by every `y`. That
means `p` pastes what you copied in another application *and* `d` then `p`
pastes the deletion, see [Registers](#registers) for the full model. The
buffer never reads the clipboard itself: the seed is one App-layer read at
open, so the paste path stays synchronous.

### Registers

| Register | What it is |
|---|---|
| `a` to `z` | a named slot; a yank writes one |
| `"` | the unnamed register, what bare `p` reads |
| `_` | the blackhole: writes are discarded and a read is refused |
| `/` | the last accepted search pattern, read-only |

**Which verbs honour a register.** `y`, `p`, `P` and `R` do, and nothing else.
`d` and `c` are deliberately **not** register-targeted (Helix's delete yanks
into the unnamed register whatever `"` selected) with one exception: `"_d` and
`"_c` are the blackhole's spelling, so a delete can be made to yank nothing.
`Alt-d` and `Alt-c` write nothing at all. The `space` family is **not**
register-aware: `space y`, `space p`, `space P` and `space R` always mean the
system clipboard, whatever `"` selected, because that family is the
cross-application path and redirecting it would make the gesture depend on
state the reader cannot see.

**The bound.** A register keeps at most **16 KiB**. A larger yank stores the
first 16 KiB (stopping on a character boundary, never inside a multi-byte
character) and says so in the toast: a paste from a truncated register is
still a paste, and the truncation was disclosed when it happened. The store is
at most 27 slots, so it is bounded at 27 × 16 KiB and can never grow into a
copy of the document.

**Clearing.** Registers are per-document presentation state, and they are
cleared by the same transitions that clear the undo history: opening a
document, a reload, a resync, a reconnect, and closing. `"ap` after one of them
is refused ("register `a` is empty") rather than pasting text from a document
you are no longer looking at.

**The blackhole refuses a read.** `"_p` says the blackhole holds nothing (`_`
discards by design) rather than inserting an empty string that would look like
a dropped keystroke. `"_y` and `"_d` discard silently, because discarding is
what they were asked for.

**The search register.** `"/p` pastes the last accepted search pattern. It is a
projection of the `/` line, not a copy: refining the line changes what the
register reads. Before a search has been accepted, `"/p` refuses and says so. A
write to `/` is refused, the search register cannot be set by hand.

**Bare `p` reads the unnamed register**, which is seeded from the system
clipboard when a document opens and kept in step by every `y`. That is what
lets `p` paste what you copied in a browser while the buffer never reads the
clipboard itself. It also means `d` then `p` pastes the deletion, the
behaviour Helix users expect, and the reason registers exist. For a `d` that
leaves the unnamed register alone, spell it `"_d` or `Alt-d`.

`y` still writes the system clipboard on every yank, so copying here and
pasting in another application is unchanged; `d` and `c` never write it.

**Insert-mode register insertion is not bound.** Helix gives `Ctrl+r` the
insert-register gesture, and `Ctrl+r` here is the mode-independent **resync**
chord. Resync is a recovery affordance that has to work from any mode, and
every register is already reachable from `NOR` with `"` followed by its name,
so the Insert-mode chord is the one Helix register gesture this surface does
not reach.

### Line-shape verbs

These reshape what you hold, and two of them rewrite the lines it covers.

| Key | What it does |
|---|---|
| `X` | widen every selection to the whole lines it touches |
| `Alt-x` | narrow every selection to its lines' own bounds |
| `_` | trim leading and trailing whitespace from every selection |
| `J` | join the lines each selection covers with a single space |
| `Alt-J` | the same join, leaving the inserted space selected |
| `>` | indent every covered line by one unit |
| `<` | unindent every covered line by one unit |

**The indent unit is read from the document, not from configuration.** The
editor scans a bounded prefix of the file and takes the smallest positive run
of leading spaces; a file whose indented lines are mostly tab-led is treated as
tab-indented; a file with no indentation at all falls back to four spaces. When
`<` finds nothing to remove it says so, and the notice names the unit and
whether it was detected from the file or defaulted: so you are never left
guessing which width the editor chose.

### Selecting more than one region

Once you can build a set, every verb above applies to all of it at once. These
are the keys that build and reshape the set.

| Key | What it does |
|---|---|
| `C` / `Alt-C` | add a cursor on the next / previous line |
| `%` | select the whole file |
| `S` | split each selection into one selection per regex match |
| `s` | the same shape, from Helix's `select_regex` spelling |
| `Alt-s` | split each selection into one selection per line |
| `K` / `Alt-K` | keep / drop the selections whose text matches a regex |
| `;` | collapse to a single cursor at the main selection's head |
| `,` / `Alt-,` | keep only / remove the main selection |
| `(` / `)` | move which selection is the main one |
| `Alt-(` / `Alt-)` | rotate the selections' **contents** around the set |
| `Alt-minus` | merge every selection into one |
| `Alt-_` | merge only selections that touch; gaps stay |
| `&` | pad every selection out to the widest one's width |
| `Alt-;` | flip each selection's start and end |
| `Alt-:` | make every selection run forwards |

`Alt-minus` and `Alt-_` differ the same way: `Alt-minus` bridges the gaps
between your selections, `Alt-_` only merges selections that are already
touching.

### The regex keys

`s` and `Alt-s` enlarge what you hold, so on a read-only buffer they are
refused with a notice, exactly as `v` and `x` are.

### The preview keys

`=` and `space r` ask the language server what it **would** change, and (when
the whole change is known) offer it for review.

| Key | What it does |
|---|---|
| `=` | the format preview for this document: the diff, and how many edits that is |
| `space r` | the rename preview for the symbol under the cursor: the old and new names, the files that would change, and the edits in each |

**A preview you can apply opens the review.** The diff in the review is the
change that would be written, and the review is where you decide:

- `[a]pply` sends the change through the daemon's checked apply path, the
  same path `/lsp-preview-apply` uses, with the same revalidation of the file
  it was computed against;
- `Esc` rejects it. Nothing is written.

After a successful apply the editor reloads the file it wrote, unless your
buffer holds edits the editor has not saved; then it keeps them and tells you
that the file changed on disk.

### Code actions: the picker is the panel

| Key | What it does |
|---|---|
| `space a` | ask the server for the code actions it would offer at the cursor |
| `j` / `k` | move the selection through the offered actions |
| `Enter` | open the change review on the selected action |
| `Esc` | close the panel |

The review is the same one the preview keys open, and the change in it is the
change that would be written. `[a]pply` sends it through the daemon's checked
apply path; `Esc` rejects it.

**One request, many previews.** The editor asks the server once, and computes
the diff of each action's own edit locally. It does not ask once per action,
and it does not ask for a list and then ask again for the one you picked: an
action's position in a list is only meaningful for the list the server
returned in that moment, and a second request may return a different list. The
action you pick is therefore the action that was previewed.

**Not every action can be applied, and the panel says which and why.**

| The action… | What the panel says |
|---|---|
| carries an edit | *ready to apply* |
| carries a command | the server attaches a command, and this editor does not run commands |
| carries no edit at all | the server offered no edit, so there is nothing to apply |
| is disabled by the server | the server disabled this action, with the server's own reason |
| has a change too large to apply | the change is too large to apply |
| has a change that could not be previewed completely | the preview is incomplete, so there is nothing to apply |
| arrives after the result reached its preview bound | the result reached its preview bound, so this action has no preview |

### Multi-key gestures

### Counts

What honours a count: `h`/`j`/`k`/`l` and the arrows, `w`/`b`/`e`,
`W`/`B`/`E`, `]p`/`[p`, `PageDown`/`PageUp`, `Ctrl+d`/`Ctrl+u`, `G`, `gg`, and
the goto leaves that move the cursor.

### The bottom row

The editor has **one** row of chrome, at the bottom. It starts with the mode —
`NOR`, `INS` or `SEL` — so the editor's mode sits in the lower left, where
Helix puts it. The file's path follows it; the status cluster is on the right.

While a document is open the main composer is **not drawn**: the editor takes
the whole column, and the mode badge on its bottom row is the surface's
mode. Switching back to the session tab brings the composer back with its
draft intact.

The cluster reads left to right:

| Part | What it says |
|---|---|
| the persistent signals | whether the file has unsaved changes, the language server's state, which root the edit is confined to (`[project]` or `[global]`), whether the file is writable, and any caveat about the rendering itself |
| the transient disclosure | what your last keystroke did, the find that landed, the search that matched, where the undo cursor is standing |
| the notice | an error, if one is being surfaced |
| the pending count and the armed prefix | the gesture you are halfway through (`3`, then `g`) at the far right of the row |

### The `:` line

```
:goto 50
```

- `:50` and `:goto 50` are the same command. The bare number is the spelling
  you reach for; the named one is there when you want to be explicit.
- The line number is one-based, `:1` is the first line. `:0` is refused
  rather than quietly taken to line one.
- As you type, the row above lists the commands that match. `Tab` or `Enter`
  takes the highlighted one.
- The match list is drawn **over** the text rather than in a row of its own,
  so opening the line does not reflow the document and move your cursor out
  from under you.

### Scrolling and pages

| Key | What it does |
|---|---|
| `PageDown` / `PageUp` | a **full** page down / up |
| `Ctrl+d` / `Ctrl+u` | **half** a page down / up |
| `zc` / `zt` / `zb` | centre the view on the cursor / put its line on the top row / on the bottom row |
| `zj` / `zk` | scroll the view a line down / up, leaving the cursor where it is |

### Select mode

`v` starts a character selection and puts `SEL` in the bottom row. Movement
extends it. `Esc` (or `v` again) leaves Select but **keeps** the highlight,
and the next `h`/`j`/`k`/`l` resumes from the selection's head — the end you
moved to — not from where the selection started. A movement is what drops the
highlight.

`x` selects the line as one action, with the cursor at the line's end; a
second `x` extends the selection by a line, and a movement after it resumes
from the end of the last selected line. That is the same rule as `v`: the
cursor is always the selection's head.

### Goto mode

`g` is a mode, not one chord. Its status row reads `g` while it is armed:

| Key | What it does |
|---|---|
| `gg` | start of the file |
| `gs` | first non-whitespace on the line |
| `ge` | end of the file |
| `gh` | start of the line |
| `gl` | end of the line |
| `gj` / `gk` | down / up one line |
| `gt` / `gc` / `gb` | top / middle / bottom **of the screen** |

`gs` is the one worth learning: `0` is the only key that reaches a line start, so
in an indented file every placement went through column zero.

Not bound, on purpose rather than by omission:

<!-- unbound: the keys below are deliberately not bound -->

- `gf`, `ga`, `gm`, `gn`, `gp`, files and alternate buffers. One document is
  open at a time.

The language-server jumps are bound, through the space and `g` menus:

| Key | What it asks the language server |
|---|---|
| `space k` | hover at the cursor |
| `space s` | this document's symbols |
| `space S` | workspace symbols, searched for the word at the cursor |
| `space d` | open active-file diagnostics |
| `space D` | open bounded workspace diagnostics from the existing project pull/stream |
| `space h`, `gr` | references |
| `gd` | go to definition |
| `gy` | go to type definition |
| `gi` | go to implementation |

### The space menu

`space` is a menu, and every key in it either does something or says why it
cannot. Nothing in it is dead.

Pressing `space` **toggles** one shared menu in the **lower right** corner of
the screen, on top of every panel. In the editor it lists the editor's keys;
on the composer it lists the composer's live Normal-mode verbs, `y copy
selection` (enabled while text is selected), `? help`, and the turn stop/start
key when a turn is active or stopped; in the files panel it lists the
file-tree keys; in a docked side panel it lists that panel's keys. A surface
with no contextual actions says `(no actions)`. While the menu is open,
`Shift+H/J/K/L` or `Shift+Arrow` still moves between panels and the menu
switches to the newly selected panel's entries. `space` closes the menu again,
and `Esc` also closes it.

In Normal mode `?` opens the read-only help box; bare `space` no longer opens
help. In Insert mode and in filter fields `space` types a space. No composer
hint row sits above the input: the facts it used to carry — an armed exit,
resize mode, a pending shell question, queued prompts, blocked agents, the
turn stop/start control and a latched failure — are always visible in the
footer.

A key that opens a menu of its own shows that menu instead, titled with the
level you are in (`Space`, `Space q`). The files panel's menu has two nested
submenus: `p` (`path`) opens `f` (copy the selected row's full path) and `r`
(copy its workspace-relative path), while `g` (`git`) opens `i` (add the row
to `.gitignore`) and `e` (add it to the repository's `.git/info/exclude`).
The actions require a selected row and are dimmed otherwise; the full-path
copy is also dimmed when no workspace root is bound, while the relative copy
stays available. Choosing an action runs it and closes the menu, choosing a
dimmed entry only closes the menu, and `Esc` closes it. The editor's menu is
yours to extend: see [Configuring the editor](#configuring-the-editor). The
other panels' menus come from their own keymaps and are not configured in
`editor.toml`.

`space q a` asks a model for an insertion at the cursor. Its prompt opens as a
**full-width band directly under the cursor's line**: the code below it moves
down rather than being covered, and the band's rows carry no line numbers, so
it reads as an input rather than as part of the file.

| Key | What it does |
|---|---|
| `space f` | open the workspace file browser |
| `space ?` | open the editor's own command palette: a centred box with a filter bar |
| `space r` | open the rename prompt (the `:` line, pre-filled) and preview the rename |
| `space a` | ask what code actions the server would offer at the cursor, and pick one |
| `gy` | jump to the type definition of the symbol under the cursor |
| `space D` | open the bounded workspace diagnostics view |
| `space y` | copy every selection |
| `space Y` | copy **only** the main selection |
| `space p` | paste from the clipboard after the selection, or after the character under the cursor |
| `space P` | paste from the clipboard before the selection, or before the character under the cursor |
| `space R` | replace the selection, or the character under the cursor, with the clipboard |
| `space j` | open the jumplist picker, the positions your last jumps started from |
| `space c` | toggle comments over the covered lines, in the buffer's own syntax |
| `space C` | the same, forcing the block pair |

These three say why they cannot run rather than doing nothing:

| Key | Why |
|---|---|
| `space F` | this build has one project root, and `space f` opens it |
| `space b` | one document is open at a time, so there is no list to choose from |
| `space '` | the pickers are not fuzzy, so there is no query to recall |

### The editor command palette

`space ?` opens the editor's own command palette: a box in the middle of the
screen with a filter bar, a match count, and the editor's commands.

Type to filter. `↑`/`↓` move the selection, `Enter` runs the selected command, and
`Esc` closes the box. A command that needs an argument — a line number to jump
to, a pattern to search for — opens the `:` line with the command already
written for you.

The list holds two kinds of row:

| Row | What it is |
|---|---|
| a command | runnable; `Enter` runs it |
| a key | one of the editor's own bindings, listed so you can look it up; `Enter` says so rather than pretending to run it |

Commands are filtered by their own name — `goto` finds `goto_line`. Keys are
filtered by the binding itself or by what it does — `word` finds *next word
start*.

While the palette is open it owns the keyboard, so the filter never types
into the document behind it.

### Configuring the editor

The editor's keys are configurable in the file format Helix uses: a TOML file
whose tables nest, one table per mode and one table per nested menu.

Copy the shipped defaults and edit them:

| File | Applies to |
|---|---|
| `<config dir>/codegg/editor.toml` | every project |
| `.codegg/editor.toml` | the project it sits in |

A project file is laid over the global one, so it may add a key without
restating the rest.

```toml
[keys.normal.space.q]
a = "llm_insert"
```

That reads: in Normal mode, `space` opens the space menu; inside it, `q`
opens a menu of its own; inside that, `a` runs the command named
`llm_insert`. The same binding written inline means exactly the same thing:

```toml
[keys.normal.space]
q = { a = "llm_insert" }
```

A key is written as the character you press (`a`), as a named key (`space`,
`esc`, `ret`, `tab`, `left`, `right`, `up`, `down`, `home`, `end`,
`pageup`, `pagedown`, `backspace`, `del`, `ins`), or with a modifier
prefix (`C-x`, `A-x`). A capital letter is the shifted spelling, so `A`
and `S-a` both mean shift held down with `a`.

### Focus-scoped tables

The same file configures every input surface. Tables nest under
`[keys.<focus>.<mode>.<key sequence...>]`, where the focus is `global`,
`editor`, `composer` or `panel`. The editor configures `normal` today;
`global` and `composer` accept `normal` and `insert`; `panel` accepts
`normal`.

```toml
[keys.global.normal]
"C-t" = "toggle_tasks_list"

[keys.editor.normal]
x = "select_line"

[keys.editor.normal.z]
d = "delete_selection"

[keys.composer.normal]
"C-k" = "toggle_sidebar"

[keys.panel.normal]
j = "navigate_down"
```

An editor Normal-mode binding is a single key (`x`) or a multi-key sequence
starting at any key (`z`, then `d`). A configured binding replaces the
built-in Helix binding for the same key or prefix; a key the file does not
name keeps its built-in behaviour. `z` above therefore opens the configured
sequence instead of view mode, while `space` still opens the minor-mode menu,
and configured leaves inside that menu extend it.

The legacy spelling `[keys.normal...]` is still read as the editor's Normal
mode. Precedence is fixed: a project file over the global file, a canonical
`[keys.editor.normal...]` table over a legacy `[keys.normal...]` alias, and
both over `codegg.jsonc` `keybinds`, which stays the lowest overlay.

The commands a key may name are the editor's colon commands in snake_case:

| Name | What it does |
|---|---|
| `llm_insert` | ask the model for an insertion at the cursor |
| `complete` | ask the language server for completions at the cursor |
| `write` | write the buffer to disk |
| `write_all` | write every open document |
| `quit` | close the document |
| `reload` | reload the buffer from disk |
| `rename_preview` | preview renaming the symbol under the cursor |
| `split_regex` | split the selection on a regex pattern |
| `keep_regex` | keep the selections that match a regex |
| `remove_regex` | remove the selections that match a regex |
| `select_regex` | select the matches inside the selection |
| `write_quit` | write the buffer and close the document |
| `force_quit` | close the document without writing |
| `new` | open a new document |
| `open` | open a document by path |
| `goto_line` | move the cursor to a line |

An editor Normal-mode binding may also name a Helix motion (`move_char_left`,
`move_next_word_start`, `goto_line_end`, `page_down`, …), a selection or edit
verb (`select_line`, `extend_to_line_bounds`, `delete_selection`,
`change_selection`, `yank`, `paste_after`, `join_lines`, `indent`,
`toggle_comments`, `align_selections`, `merge_consecutive_selections`, …), a
mode verb (`insert_mode`, `append_mode`, `open_below`, …), or a global action
by its global name (`toggle_sidebar`, `help`, `quit`, `toggle_tasks_list`, …).

A binding that names an action the editor or focus does not know, a mode that
is not supported for its focus, or a key that is both an action and the prefix
of a longer sequence is reported when the file loads: it is shown as a startup
toast and is not bound, while the previous binding stays in force. Startup
problems never stop the TUI.

The `[editor]` section carries the editor's own switches:

```toml
[editor]
completion-popup = false
```

### Help reflects the active keymap

The help box and the docked help panel list an **Active bindings** section
after the built-in tables: one row per configured binding from the active
`editor.toml` layers, with its key sequence, its action and its focus
(`global`, `composer`, `panel`, `editor normal`). The section is searchable
like every other help row, so filtering by the bound action — or by `active` —
finds it. Rebindings appear without a restart.

### The jumplist

A jump that moves the cursor to a **named destination** records where it
started: an entry that recorded where the jump *landed* could not take you
back.

- **Records** `gg`, `G`, `:goto <n>`, `]d`/`[d` and `Enter` on a diagnostic,
  and `/`, `?`, `n`, `N`.
- **Does not record** the motions that walk the buffer: `j`, `k`, `w`, `e`,
  `Ctrl-d`, `0`/`$`, `gs`, and `gt`/`gc`/`gb`, there the screen moves to the
  cursor, and the destination depends on the viewport rather than on the text.
- An LSP result that opens **another** document is a document switch, not a
  cursor move. Only one document is attached at a time, so the new attachment
  starts its own history and the old one goes with the document it named.

| Key | What it does |
|---|---|
| `space j` | open the picker on the newest entry |
| `j` / `k` (or the arrows) | move the highlight |
| `Enter` | jump to the highlighted position |
| `Esc` | close the picker |

`space j` with nothing recorded says so, and names the gestures that fill the
list. An empty picker would be a key that appears to do nothing.

**The list is bounded at 32 positions.** A push past the bound drops the
*oldest* entry, and the picker says so: its title carries the count as `n/32`,
and at the bound it adds that the oldest entry is dropped. The disclosure is in
the title rather than under the rows because a short editor window clips a row
off the bottom of the box, and a disclosure nobody can see is not a disclosure.
A history that truncated silently would be a picker whose rows are not the
jumps you actually made.

**An entry that cannot be honoured is refused, never approximated.** The entry
is checked against the text attached *now*. A position past the end of the
document (the file is shorter than it was when the jump was recorded) is
reported as stale and the cursor does not move. Landing on a nearby line would
be worse than saying so: a reader moved to a plausible place believes they are
already there. An entry recorded against a different document is refused for
the same reason, and a refusal leaves the picker open so you can pick another
row.

**The list is frontend presentation state and nothing else.** It holds byte
offsets and a document identity, never text. It is not durable, it does not
survive a restart or a reconnect, and it is **cleared by the same transitions
that clear the undo history**: opening a document, reload, resync and close. A
reload replaces the text the entries address, so keeping them would be keeping
offsets into a document nobody is looking at any more.

**`Ctrl-i` and `Ctrl-o` are not bound to this, and that is a decision rather
than an omission.** Helix steps the jumplist with `Ctrl-i` (forward) and
`Ctrl-o` (back). This TUI never pushes the terminal's keyboard-enhancement
flags, so `Ctrl-i` is the byte `0x09` and always arrives as `Tab`, which is
already `ToggleComposerMode`; `Ctrl-o` is already `OpenWorkspaceDashboard`,
with `Shift+W` as its other spelling. An arm for either would compile and never
fire. The picker is the whole delivered gesture, and the stepping pair is
deferred with that reason on the record.

### Comment toggling

- A line token goes **after the line's existing indentation**, not at column
  zero, and not at the cursor's column.
- A block pair wraps the covered range: the start token before its first
  non-whitespace byte, the end token after its last. The text between them is
  not rewritten: no reflow, no re-indentation, no trailing whitespace.
- Blank lines are skipped. An empty line has nothing to comment, and a token
  written into one would be whitespace the toggle invented.
- A range is uncommented only when **every** non-blank line in it already starts
  with the token. A half-commented range is commented rather than
  half-uncommented, and removal takes away exactly the token that was inserted,
  so two presses restore the file to its exact bytes.
- The whole gesture is **one undo step**, however many lines it covers.

The function keys do the same jobs and keep working: F2 diagnostics, F3 hover,
F4 definition, F5 references, F6 document symbols, F7 workspace symbols, F8
completion, and F9 toggles a daemon breakpoint on the cursor line in Normal mode
(refreshing syntax highlighting in Insert mode).

### Match mode and text objects

| Gesture | What it does |
|---|---|
| `m m` | jump to the mate of the bracket under the cursor |
| `m s (` | surround the selection with a pair |
| `m d (` | remove the pair around the selection, keeping the contents |
| `m r ( [` | replace the outer pair around the selection with another pair |
| `m a w` | select **around** the word under the cursor |
| `m i w` | select **inside** the word under the cursor |
| `m i (` | select the inside of the pair under the cursor |
| `m i m` | select the inside of the innermost pair under the cursor |

A character outside that vocabulary is not an object, so it is handed back to
the input box rather than swallowed. `m i z` types a `z`.

**`m m` is a delimiter match, not a syntax match.** It counts brackets over the
bytes around the cursor, so it finds the mate of `(`, `[`, `{`, `<`, `'`, `"`
and `` ` ``, and it does not know what your language calls a string. When it
cannot answer it says which of the two things went wrong, **no bracket under
the cursor** when there is no delimiter there, and **no matching bracket** when
the delimiter has no mate. The two are different answers and both are worth
saying: the first means *move the cursor*, the second means *the code is
unbalanced*.

**`m r` replaces the outer pair.** On `(a(b))`, `m r ( [` gives `[a(b)]`, not
`[a(b])`, the inner pair is left alone, so the nesting you wrote survives the
edit. `m d` is the other way round: it removes the pair **immediately** around
your selection, so unwrapping `b` in `(a(b))` gives `(a)`.

### Unimpaired navigation

`[` and `]` are modes with the same arm-and-resolve behaviour as `g`. While one
is held, the status row reads `[` or `]`.

| Key | What it does |
|---|---|
| `]p` | first non-whitespace byte of the next paragraph |
| `[p` | first non-whitespace byte of the previous paragraph |
| `]Space` | insert a line below the cursor's line |
| `[Space` | insert a line above the cursor's line |

Both motions either move or say why they did not, `]p` at the last paragraph
reports that rather than standing still, because a key that quietly does nothing
is indistinguishable from a dropped keypress.

Not bound, because nothing in this codebase can answer them yet:

<!-- unbound: the keys below are deliberately not bound -->

- `[q`, `[Q`, `[F`, `[f`, `[n`, `[%`, `[i`, `[c`, `[s`, `[t`, `[b`,
  unimpaired's find family: definitions, type definitions, workspace search,
  occurrences, todos, files, configuration.
- `[a`, `[v`, `[w`, `[e`, quotes and words. A half-built bracket-word gesture
  would be worse than none, since it would look like the capital spelling was
  simply broken.
- `[D`, `]D`, project diagnostics. There is no server capability behind a
  separate "all diagnostics" request, so these would only be a second name for
  the diagnostics panel the space menu already opens.
- `[g`, `[G`, `]g`, `]G`, change navigation. This has no reachable data source:
  the VCS layer reports which files changed, not which lines.

`[d` and `]d` **are** bound: they step to the previous and next diagnostic and
move the cursor there, wrapping at either end.

### Long words

| Key | What it does |
|---|---|
| `W` / `B` / `E` | next / previous WORD start, next WORD end |
| `w` / `b` / `e` | next / previous word start, next word end |

### Holding your column

### Repeating the last insert

| Key | What it does |
|---|---|
| `.` | repeat the last **insert** at the cursor |
| `Alt` + `.` | repeat the last **motion**, a different verb, see [Finding a character](#finding-a-character) |

The two dots are separated by the modifier and never by what happens to be
recorded: `Alt` + `.` is Helix's *repeat last motion*, and `.` is the insert.

### Finding a character

| Key | What it does |
|---|---|
| `f` + char | jump to the next occurrence of that character |
| `F` + char | jump to the previous occurrence |
| `t` + char | as `f` |
| `T` + char | as `F` |
| `Alt` + `.` | repeat the last find |

### Searching inside the file

| Key | What it does |
|---|---|
| `Enter` | accept, keep the highlight |
| `Esc` | abandon the search and clear the highlight |
| `n` / `N` | next / previous match (after `Enter`) |
| `?` | the same search, walking **backwards** |
| `*` | search for the selected text, as literal text |
| `Alt-*` | search for the selected text, read as a regex |
| `Backspace` | remove a character and re-search |

**The grammar changed, and it changed once.** `/foo.bar` used to look for the
four literal characters `foo.bar`; now the `.` is a wildcard, so it matches
`fooXbar` too. A literal dot is spelled `/foo\.bar`. This is a behaviour change
rather than an addition, and it is documented here rather than papered over
with a second grammar: a reader who has to know which mode they are in cannot
predict what a pattern means.

`?` opens the line with the pattern you last accepted, so reversing a search
never means retyping it; with no pattern accepted yet the line opens empty
rather than the key doing nothing.

In `INS` a slash is just a slash, otherwise you could not type a URL.

### Syntax highlighting

Very large files (more than 5000 lines) drop built-in highlighting rather than
freeze a frame while re-scanning; the text still edits normally.

Navigation opens only locations carrying the daemon-validated
workspace-relative target; other results remain display-only. The TUI does
not start language servers itself and does not claim live diagnostic push
updates.

### Completion

As you type, the editor asks the language server what could follow and shows
the answers in a small list **at your cursor** — its left edge is your
cursor's own column, and it opens on the row below your cursor's line,
flipping above only when there is no room below. The list is as wide as its
widest entry, so it never becomes a panel across the middle of the screen. It
never takes a row of its own, so the document does not move under you.

The list appears only when the server actually has something to offer. An empty
answer draws nothing at all rather than a box saying that there is nothing.

An answer the editor cannot apply says **why** — `· snippet`, `· needs extra
edits`, `· has a server command` — so you can tell it apart from one that is
ready to take.

Accepting an answer inserts it at your cursor, on your cursor's line.

If you would rather have no popup at all, switch it off in the editor
configuration:

```toml
[editor]
completion-popup = false
```

With it off, no completion request is made at all.

### Inline assist

`space`, then `q`, then `a` asks the model for an insertion at the cursor. The
menu says so as you go: `space` shows the menu, `q` shows the capabilities it
holds, and `a` asks for the insertion. A small prompt appears over the text;
the document's rows do not move.

The prompt has its own `[NOR]` / `[INS]` badge, its own multi-line text,
and its own model and thinking level for that request only. `Enter` sends
the instruction, `Shift+Enter` starts a new line, `Tab` cycles the model
and `Shift+Tab` cycles the thinking level. `Esc` leaves insert mode for
the prompt's normal mode, where the Helix motions and the selection verbs
apply; a second `Esc` clears the instruction and dismisses the prompt.

The answer arrives as a marked region at the cursor. It is **not** document
text: the bytes, the file on disk and the language server see nothing until
you accept it.

| Key | What it does |
|---|---|
| `space q a` | ask the model for an insertion at the cursor |
| `Ctrl+Alt+u` | accept the generated region as one undoable edit |
| `Ctrl+Alt+v` | discard the generated region |

Move the cursor onto the region — onto the point the answer was asked for —
and a small menu appears beside it. The menu is derived from where the
cursor is, so it is there whenever the cursor is in the region and gone
whenever it is not.

| Key | What it does |
|---|---|
| `a` | accept the generated region as one undoable edit |
| `d` | deny the generated region and discard it |
| `e` | discard the region and re-open the prompt with the same instruction |

Every other key still belongs to the editor, so moving the cursor away
dismisses the menu. The menu never takes a row of its own: the document's
rows stay exactly where they were.

Neither the model nor the thinking level you pick changes the daemon's
stored selection; both are facts about that one request.

### Semantic highlighting limits and truncation

### Very long lines and large file trees

### Editing in the buffer

The Editor route owns its own keys rather than routing them through the global
binding table, because what a key means depends on whether the buffer has focus
and which mode it is in.

| Key | What it does |
|---|---|
| `Ctrl+E` | focus the buffer (`Esc` returns to the composer) |
| `Esc` | leave insert mode, then drop buffer focus, then leave the view |
| `Ctrl+S` | save the document through the controller |
| `Ctrl+R` | resync the replica after a transport failure |
| `U` | redo the last undone local edit |
| `R` | replace the selection, or the character under the cursor, with the selected register's text |
| `h` `j` `k` `l` | move by character or line |
| `0` / `$` | start or end of line |
| `gg` / `G` | start or end of buffer |
| `w` / `b` | move by word |
| `PgUp` / `PgDn` | move by half a page |
| `i` `a` `I` `A` | enter insert mode at the cursor or line end |
| `o` / `O` | open a line below or above |
| `x` | select the current line (repeat to extend by one line) |
| `d` | delete the selected text |
| `D` | delete to the end of the line |
| `u` | undo the last local edit |

## Themes

Use `/theme` to choose a theme. Theme files and customization are described in [docs/themes.md](themes.md). The uncommitted-change highlight in the files panel and editor gutter follows the theme's modified-diff colour.

## See also

- [CLI reference](cli.md)
- [Providers and credentials](providers.md)
- [Tools](tools.md)
- [Security semantics](security-semantics.md)
- [Daemon](daemon.md)

## Source verification

Checked 2026-12-18 the shared contextual space menu, `?` help, and removed
composer hint row against `crates/codegg-tui/src/components/space_menu.rs::render_space_menu`,
`crates/codegg-tui/src/app/space_menu_dispatch.rs::App::{space_menu_view,composer_space_entries,panel_hint_entries,status_notices}`,
`crates/codegg-tui/src/app/state/space_menu.rs::SpaceMenuState`,
`crates/codegg-tui/src/layout.rs::FrameClaims`,
`crates/codegg-tui/src/input.rs::space_is_not_help_and_question_mark_remains_help`,
and `crates/codegg-tui/tests/tui_render/tui_main_buffer.inc::no_composer_hint_row_is_reserved_or_painted_in_any_mode_or_route`.

Checked 2026-12-18 the files-panel keys, inline create/rename and undo/redo limits against `crates/codegg-tui/src/components/dialogs/files.rs::HINT`, `crates/codegg-tui/src/app/state/file_tree.rs::{FileTreeState,InlineEdit,InlineEditKind,FileMutationFence}`, `crates/codegg-tui/src/commands/file_tree.rs::{handle_panel_key,handle_inline_edit_key,submit_inline_edit,apply_workspace_file_mutation}`, `crates/codegg-protocol/src/workspace_files.rs::MAX_WORKSPACE_FILE_UNDO_DEPTH`, and `src/core/daemon_workspace_files.rs::{WorkspaceFileJournal,CoreDaemon::handle_workspace_file_undo,CoreDaemon::handle_workspace_file_redo}`.

Checked 2026-12-18 the files-panel duplicate, copy/paste, trash/permanent-delete keys and the `p`/`g` space submenus against `crates/codegg-tui/src/components/dialogs/files.rs::{HINT,FilesDialog::handle_key}`, `crates/codegg-tui/src/commands/file_tree.rs::{duplicate_selected,copy_selected_name,paste_into_selected,confirm_trash_selected,confirm_permanent_delete_selected,apply_pending_delete_confirmation,report_workspace_file_completion}`, `crates/codegg-tui/src/app/space_menu_dispatch.rs::{App::files_space_entries,App::files_submenu_entries,App::handle_files_space_menu_key}`, `crates/codegg-tui/src/app/state/file_tree.rs::{FileTreeState,FileMutationFence}`, `src/core/daemon_workspace_files.rs`, `src/core/daemon_workspace_trash.rs::WorkspaceTrashAdapter`, and `plans/adrs/ADR-0101-daemon-owned-workspace-file-mutations.md`.

Checked 2026-12-18 the uncommitted-change highlighting, refresh and clearing behaviour against `crates/codegg-tui/src/components/file_tree.rs::FileTreeView::with_changes`, `crates/codegg-tui/src/components/dialogs/files.rs::{FilesDialog::adopt_changes,HINT}`, `crates/codegg-tui/src/components/editor.rs::EditorWidget::changed_lines`, `crates/codegg-tui/src/app/state/workspace_changes.rs::WorkspaceChangesState`, `crates/codegg-tui/src/commands/workspace_changes.rs::{refresh,service_refresh,tick_interval,apply_loaded}`, `crates/codegg-tui/src/theme.rs::Theme::changed`, `src/core/daemon_reads.rs::CoreDaemon::workspace_change_facts`, `crates/egggit/src/diff.rs::changed_line_ranges`, and `plans/adrs/ADR-0102-daemon-owned-workspace-change-projection.md`.

Checked 2026-12-18 the cross-session notification wording and the `notifications.cross_session` default against `crates/codegg-tui/src/app/mod.rs::{apply_config_notifications,apply_core_event}`, `crates/codegg-config/src/schema.rs::NotificationConfig`, and `src/core/attention.rs`.

Checked 2026-12-18 the command-output and prompt-affordance notification wording against
`crates/codegg-tui/src/app/modal.rs::{show_short_or_info,open_info_dialog}`,
`crates/codegg-tui/src/app/render.rs::render_prompt`,
`crates/codegg-tui/src/app/mod.rs::composer_hint_text_bounded`,
`crates/codegg-tui/src/commands/shell.rs::begin_shell_ask`,
`crates/codegg-tui/src/components/dialogs/session.rs`, and the render tests
`tui_main_buffer.inc::a_pending_shell_ask_arms_the_composer_badge_placeholder_and_hint` and
`dialog_frame::the_armed_empty_cleanup_renders_its_count_and_confirming_key`.

Checked 2026-12-17 the project-vocabulary copy updates: the `/files` description, the `space F` unavailable-leaf row, and the `[D` / `]D` diagnostics row against `crates/codegg-tui/src/command.rs::built_in_commands`, `crates/codegg-core/src/command_catalog.rs`, `crates/codegg-tui/src/editor.rs` (space-leaf refusal hints and key hints), and `crates/codegg-tui/src/commands/editor.rs` (`/open` usage and project-relative path diagnostics).

Checked 2026-12-21 `gy` and `space D` against `crates/codegg-tui/src/editor.rs::SPACE_LEAVES`, `crates/codegg-protocol/src/lsp.rs::LspReadOperation::TypeDefinition`, `crates/egglsp/src/operations/navigation.rs::type_definition_for_warm_client`, `crates/codegg-tui/src/commands/editor.rs::EditorPendingEffect::OpenWorkspaceDiagnostics`, and `crates/codegg-tui/src/editor_lsp.rs::EditorLspState`.

Checked 2026-12-16 for mid-turn `/approval` and pending-approval behavior against `crates/codegg-tui/src/app/mod.rs` (`show_permission_dialog`, `dismiss_pending_permissions_for_live_policy`, `promote_next_permission`), `crates/codegg-tui/src/commands/policy.rs` (`apply_policy_updated`, `compact_policy_line`), `crates/codegg-tui/src/app/input.rs` (`TuiMsg::SubmitPermission`), and `src/permission/approval.rs` (`ApprovalRouter::request_human_approval`).

Checked 2026-12-16 for `/retry`, stopped/failed turn state, and failed-subagent notices against `crates/codegg-tui/src/commands/turn_control.rs`, `crates/codegg-tui/src/app/mod.rs::llm_buffer_key_hints`, `crates/codegg-protocol/src/core.rs::CoreRequest::SessionRetry`, `src/core/daemon_turns.rs::resolve_prompt_submit_composition_with_fallback`, `src/core/daemon_commands.rs` (the `retry` command form), and `src/agent/job_notification_recovery.rs`.

Checked 2026-12-10 the startup guarantees stated above against
`crates/codegg-tui/src/commands/session_seam.rs` and
`crates/codegg-tui/src/app/modal.rs::ensure_model_capabilities`, which takes
no session branch.

Checked 2026-11-23 against `crates/codegg-cli/src/main.rs`, `crates/codegg-tui/src/input.rs`, `crates/codegg-tui/src/command.rs`, `crates/codegg-core/src/command_catalog.rs`, and `crates/codegg-tui/src/commands/exit_control.rs`. Session store locations were checked against `crates/codegg-core/src/storage/mod.rs`.

Re-verified 2026-12-03 against `crates/codegg-tui/src/editor.rs` and
`crates/codegg-tui/src/commands/editor.rs`: `U` redoes the last local edit,
`Ctrl+R` resyncs the replica, `R` replaces from the selected register, `x` selects
a line, `d` deletes the selection, and `D` deletes to line end; editor history
restores cursor and selection state.
Also checked the panel placement/arrangement wording against
`crates/codegg-tui/src/app/state/snapshot.rs` and `crates/codegg-tui/src/app/mod.rs`;
no sidebar-visibility persistence claim was added. The file-tree guide's relative-scope
indent was checked against `crates/codegg-tui/src/app/state/file_tree.rs`; no wording
change was needed.

Checked 2026-12-03 against `crates/codegg-tui/src/components/dialogs/agents.rs`
(`MIN_DESCRIPTION_WIDTH`, `MAX_DESCRIPTION_WIDTH`),
`crates/codegg-tui/src/components/dialogs/info.rs` (the dim, muted empty marker),
and `crates/codegg-tui/src/layout.rs` / `crates/codegg-tui/src/app/render.rs`
(`FramePlan::toast`): the column, empty-info-box, and transient-message guidance
matches the rendered behavior.

Re-verified 2026-12-03 for the refusal paragraph: the messages were read from
`e58a45c6d` and their current sites confirmed in
`crates/codegg-tui/src/commands/{tasks,team,goals,chat,memory}.rs` and
`crates/codegg-tui/src/app/mod.rs`. The paragraph names only preconditions those
sites actually refuse on, and points at `/doctor` because that is the wording the
daemon-unavailable message carries.

Checked 2026-12-20 for the Helix/VIM parity audit: `crates/codegg-tui/src/commands/editor.rs::{handle_normal_key,handle_insert_key}`, `crates/codegg-tui/src/commands/editor_vim.rs::{VimPending,VimOperator,VimMotion,transform_case,apply_char_operator,apply_line_operator,motion_result,increment_number_at_cursor,step_operator_pending,step_visual,step_normal,step_key,join_lines}`, `crates/codegg-tui/src/editor.rs::{IndentUnit,detect_indent_unit,view_align_line}`, the K003 tests in `crates/codegg-tui/src/commands/editor_tests.rs`, and the stock Vim 9.1 / Helix 25.07 comparison receipt `/Users/davidbowman/projects/screenshots/workorder6/receipts/k003-parity/`.

Checked 2026-12-04 against `crates/codegg-tui/src/panels/hosted.rs`
(`PanelBody`): a hosted panel without an adopted box reports loading, empty
within a named scope after a completed load, or failed with the reason, and it
never infers an empty result from the absence of a box.

Checked 2026-12-04 against `crates/codegg-tui/src/command_route.rs`
(`scope_for`) and `src/core/daemon_commands.rs`
(`command_workspace_root`): the sessionless project-scoped reads are available
once the daemon workspace/project binding is active, and the daemon refuses an
unbound or unresolvable binding with a reason instead of falling back to the
process working directory.

Checked 2026-12-04 for the sessionless terminal wording against
`crates/codegg-tui/src/commands/panels.rs::select_panel`,
`crates/codegg-tui/src/commands/interactive_terminal.rs::resolve_terminal_workspace`,
and the terminal panel's empty-state rendering: selecting the Terminal panel starts
shell creation, so the empty panel advertises no start key.

Checked 2026-12-04 for the session panel vitals against the same source symbols
and `KEY_SESSION_PANEL_SECTIONS` / `parse_session_panel_sections` in
`crates/codegg-core/src/storage/preferences.rs`. The config key, example, catalog,
and merge behavior are verified, and `App::with_config` seeds the configured
selection while `App::apply_persisted_preferences` restores the stored value.

Checked 2026-12-04 for the accepted-run wording against the same C006 receipt and
closure record. The sentence describes the tested graceful-close and same-session
reopen path; it does not claim survival across a daemon restart.

Checked 2026-12-04 for the boxes-and-filters wording against
`crates/codegg-tui/src/components/component.rs::DialogEscDisposition`,
`crates/codegg-tui/src/components/list_filter.rs::ListFilter::handle_key`, and the
question and permission dialogs' `Esc` handlers. The live authorization receipts are
outstanding; the wording describes the implemented contract.

Checked 2026-12-04 for the MCP servers and Skills section wording against
`crates/codegg-tui/src/commands/mcp_sidebar.rs::refresh_for_session` and
`crates/codegg-tui/src/commands/skills_sidebar.rs::refresh_for_binding`,
`crates/codegg-tui/src/components/sidebar.rs::set_mcp_servers` and
`set_skills_catalogue`, and the daemon handler
`src/core/daemon_reads.rs::handle_skill_catalogue_request`. The Skills wording
describes the daemon's skill catalogue, not the agent asset snapshot.

Checked 2026-12-04 for the section editor wording against
`crates/codegg-tui/src/components/dialogs/session_panel_sections.rs::SessionPanelSectionsDialog`
(`handle_key`, `dialog_esc_disposition`, `move_highlighted`),
`crates/codegg-tui/src/components/list_filter.rs::ListFilter::handle_key`,
`crates/codegg-tui/src/components/session_sections.rs::SPECS`, and
`crates/codegg-tui/src/panels/session.rs::SessionPanel::composer_hints`. The
Insert-mode statement follows the Session panel's default non-claim of
Insert-mode keys.

Re-verified 2026-12-04 for the snippet milestone: the box's keys and states were read from `crates/codegg-tui/src/components/dialogs/snippet.rs` (`SnippetDialog`, `SnippetListState`), the gestures from `crates/codegg-tui/src/commands/snippet.rs` (`SnippetIntent`, `insert_body`), the literal insertion from `insert_body`'s single call to `PromptWidget::paste`, and the panel row from `crates/codegg-tui/src/panels/session.rs::PanelKey::Intent`. The daemon-side request and response variants for the snippet corpus are still in flight and are not described here. Checked 2026-12-05 against `SidebarWidget::toggle_focused` and `activate_focused`, `App::dispatch_sidebar_activation`, `App::argument_source_rows` and `App::accept_completion`, `SessionPanel::handle_key`, `SnippetDialog::handle_key` and `paint_state`, `apply_snippets_loaded`, `resolve_title`, `apply_resolution`, `insert_body` and `apply_write_finished`. The focused regressions verify keyboard/pointer insertion, title completion rows for both forms with the 64-row bound, and literal insertion without submitting a turn.

Checked 2026-12-04 for the media transcript placeholder against
`crates/codegg-tui/src/commands/sessions.rs::transcript_part` and
`crates/codegg-tui/src/components/media_placeholder.rs::MediaPlaceholder::text`:
the placeholder names the media kind, the available dimensions or size, and the
artifact handle, and the transcript row never carries the payload bytes.

Checked 2026-12-04 for the snippet import and export forms against
`crates/codegg-core/src/snippet_codec.rs` (`read_library`, `read_library_str`,
`write_library`, `MAX_COMMAND_BYTES`, `RefusedField`, `RefusalReason`),
`crates/codegg-core/src/snippets/interop.rs` (`import_library`, `export_library`,
`refuse_inside_checkout`, `ReportField`, `MAX_REPORTED_REFUSALS`),
`crates/codegg-core/src/snippets/mod.rs` (`SnippetStore::import_record`,
`MAX_SNIPPETS`, `MAX_TOTAL_COMMAND_BYTES`, `MAX_DESCRIPTION_BYTES`),
`crates/codegg-tui/src/commands/snippet.rs` (`library_path`, `split_overwrite`,
`import_summary`, `describe_refusal_row`, `apply_library_finished`) and
`crates/codegg-tui/src/components/dialogs/snippet.rs` (`SnippetDialog::paint_state`).
The two forms are slash commands reachable only through the daemon:
`crates/codegg-cli/src/` carries no snippet surface, so `docs/cli.md` is
unchanged by this note.

Checked 2026-12-15 for the Session panel six-section collapse and activation wording against `crates/codegg-tui/src/components/sidebar.rs` (`content_lines`, `line_targets`, `focus_targets`, `order_sidebar_rows`, `collapsible_header_for`, `toggle_section`, `move_focus`), `crates/codegg-tui/src/components/session_sections.rs::SPECS`, `crates/codegg-tui/src/panels/session.rs::SessionPanel::handle_key`, and `crates/codegg-tui/src/app/input.rs` (`TuiMsg::OpenMcpDialog`). Agent Runs removal is covered by the sidebar and section-registry regressions; external UI receipts are recorded in plan 001's closure record.

Checked 2026-12-05 for the Session panel MCP dialog and section-ordering wording
against `crates/codegg-tui/src/app/modal.rs::App::open_dialog`,
`crates/codegg-tui/src/components/sidebar.rs::SidebarWidget::mcp_server_list`,
`crates/codegg-tui/src/components/dialogs/mcp.rs::McpDialog::set_server_list`,
`McpServerInfo::from`, and `SessionPanelSectionsDialog::move_highlighted` in
`crates/codegg-tui/src/components/dialogs/session_panel_sections.rs`. The dialog
uses the same daemon list as the panel; missing summary fields are not presented
as empty data, and reordering is a flat selected-list operation.

Checked 2026-12-15 for plan 002 display polish against
`crates/codegg-tui/src/components/status_segments.rs` (`compose`,
`place_reasoning_after_model`),
`crates/codegg-tui/src/components/dialogs/project_agent_trust.rs`
(`ProjectAgentTrustDialog::{preferred_area, render, handle_key}`),
`crates/codegg-tui/src/components/spinner.rs` (`THINKING_PHRASES`,
`PHRASE_HOLD_FRAMES`, `thinking_phrase`),
`crates/codegg-tui/src/components/messages.rs` (`ActivityIndicator::line_at`,
`MessagesWidget::{begin_activity, end_activity}`),
`crates/codegg-tui/src/app/mod.rs` (Esc on an active subagent tab selects
`CenterTabRef::Main`), `crates/codegg-tui/src/app/render.rs`
(`render_subagent_view`, `render_vertical_scrollbar`), and
`crates/codegg-tui/src/app/state/center_tabs.rs` (`subagent_scrollbar_geometry`).

Checked 2026-12-16 for the `/models` command row and model picker keys/favorites against
`crates/codegg-tui/src/components/dialogs/model.rs` (`handle_key`, `favorite_section`,
`toggle_selected_favorite`, `toggle_header_collapse`, `cycle_favorite`,
`cycle_reasoning_shortcut`, `cycle_all_models`), `crates/codegg-tui/src/app/mod.rs`
(`reconcile_durable_selection`, `toggle_model_favorite`,
`apply_model_favorites_loaded`, `apply_model_favorites_set_finished`), and
`crates/codegg-tui/src/runtime/command_dispatch.rs` (`SessionSelectionLoaded`,
`ModelFavoritesLoad`/`Loaded`/`Set`).

Checked 2026-12-19 the repositories panel section, keys, status bubbles and
new-session box against
`crates/codegg-tui/src/components/dialogs/repos.rs::{ReposDialog,handle_key,hint_line,docks_as_viewer,activity_bubble_color}`,
`crates/codegg-tui/src/commands/repos.rs::{quick_switch,is_quick_switch_label}`,
`crates/codegg-tui/src/app/state/repos.rs::{ReposState,ReposConfigDefaults,resolve_default_project_id}`,
`crates/codegg-tui/src/command.rs` (`/repos`),
`crates/codegg-tui/src/panels/mod.rs::SidePanelId::Repos`,
`crates/codegg-config/src/schema.rs::ReposConfig`,
`crates/codegg-protocol/src/dto.rs::REPOS_PIN_LABELS`,
`src/core/daemon_repos.rs` and `src/core/repos_activity.rs::ReposActivityRegistry`.

Checked 2026-12-19 the temporary panel toggles and focus view against
`crates/codegg-tui/src/panels/mod.rs::{SidePanelHost::layout_map,SidePanelHost::toggle_left_repos,SidePanelHost::toggle_right_session,SidePanelHost::toggle_focus_view,SidePanelHost::settle_temporary_layout,FocusViewSnapshot}`,
`crates/codegg-tui/src/commands/panels.rs::{toggle_left_repos,toggle_right_session,toggle_focus_view,select_panel,set_panel_placement,cycle_panel_placement}`,
`crates/codegg-tui/src/input.rs::{ActionKey::ToggleLeftRepos,ActionKey::ToggleRightSession,ActionKey::ToggleFocusView,default_help_entries}`,
`crates/codegg-tui/src/app/mod.rs::App::main_composer_normal_context`, and
`crates/codegg-tui/tests/tui_render/tui_panel_placement.inc`.

Checked 2026-12-20 the SSH hosts box section, keys, add form, status icons and
trust hint against
`crates/codegg-tui/src/components/dialogs/ssh.rs::{SshDialog,status_glyph,host_detail_lines,trust_command,SshAddForm,handle_browse_key,handle_input_key}`,
`crates/codegg-tui/src/commands/ssh.rs`, `crates/codegg-tui/src/app/state/ssh.rs::SshState`,
`crates/codegg-tui/src/theme.rs::traffic_light`, `crates/codegg-tui/src/command.rs` (`/ssh`),
and `crates/codegg-core/src/command_catalog.rs` (`/ssh`).

Checked 2026-12-20 the remote repositories additions to the repositories panel,
the host picker, remote directory picker and remote new-session flow against
`crates/codegg-tui/src/components/dialogs/repos.rs::{ReposMode::RemoteHosts,ReposDialog::handle_remote_hosts_key,ReposDialog::open_remote_directory_picker,ReposDialog::new_session_repos,ReposDialog::default_worktree_kind_for,ReposDialog::new_session_start_shortcut,render_remote_hosts,repo_column_lines,worktree_column_lines,branch_column_lines}`,
`crates/codegg-tui/src/commands/repos.rs::{register_remote_repository,request_directory,create_directory,apply_directory_created,request_directory_selection,request_remote_add_confirmation,open_add_remote_host,open_remote_directory_picker}`,
`crates/codegg-tui/src/commands/ssh.rs::apply_add_finished`,
`crates/codegg-tui/src/app/state/repos.rs::{ReposState::all_repositories,ReposState::apply_directory,ReposState::pending_remote_add}`,
`crates/codegg-tui/src/app/mod.rs::{App::apply_core_event,App::close_dialog}`,
`src/core/daemon_repos.rs::repos_panel_snapshot` and
`src/core/remote_hosts.rs::handle_workspace_register_remote`.

Checked 2026-12-20 the editor keymap configuration against crates/codegg-config/src/editor.rs::{KeymapFocus,ScopedKeyBinding,EditorConfigFile::flatten_focus,parse_editor_config,load_editor_config,merge_config}, crates/codegg-tui/src/editor_keymap.rs::{EditorKeyAction,KeymapPath,BindingNode,KeyLookup,EditorKeymap::apply,EditorKeymap::help_rows}, crates/codegg-tui/src/editor.rs::EditorPrefix::Keymap, crates/codegg-tui/src/commands/editor.rs::{resolve_pending_prefix,execute_key_action,editor_buffer_key}, crates/codegg-tui/src/app/mod.rs::{App::run_keymap_global_action,App::with_config} and crates/codegg-tui/src/components/dialogs/help.rs::HelpDialog::with_keymap.

Checked 2026-12-20 the VIM profile and global switch against
`crates/codegg-tui/src/commands/editor_vim.rs::{VimState,VimPending,VimOperator,VimVisual,vim_buffer_key,step_key,switch_vim_profile,apply_vim_profile_with}`,
`crates/codegg-tui/src/commands/editor.rs::{editor_buffer_key,dispatch_editor_key}`,
`crates/codegg-tui/src/app/mod.rs::{App::with_config,App::dispatch_frontend_action,App::on_key_inner}`,
`crates/codegg-tui/src/editor.rs::{EditorCommandName::VimMode,EditorCommandName::HelixMode}`,
`crates/codegg-tui/src/input.rs::{build_help_lines,build_bindings}`,
`crates/codegg-tui/src/components/editor.rs::EditorWidget`,
`crates/codegg-tui/src/components/dialogs/help.rs::searchable_help_rows`,
`crates/codegg-core/src/command_catalog.rs` (`/vim`, `/helix`),
`crates/codegg-core/src/frontend_action.rs::{FrontendAction::EnableVimMode,FrontendAction::DisableVimMode}`,
`crates/codegg-tui/src/command.rs::{BuiltinSlashAction::Vim,BuiltinSlashAction::Helix}`.

Checked 2026-12-21 for GP004 (ADR-0107) the `/git` and `/panels` Git entry points against `crates/codegg-core/src/command_catalog.rs` (`/git`), `crates/codegg-core/src/frontend_action.rs::FrontendAction::OpenGitPanel`, `crates/codegg-tui/src/command.rs::{BuiltinSlashAction::Git,BuiltinSlashAction::Panels}`, `crates/codegg-tui/src/commands/git_panel.rs::{dispatch_git,toggle_stage}`, `crates/codegg-tui/src/commands/panels.rs::{dispatch_panels,open_panel_box,select_panel}`, `crates/codegg-tui/src/app/state/git_panel.rs::GitPanelOverlay`, `crates/codegg-tui/src/components/dialogs/git.rs::GitDialog::adopt`, and `crates/codegg-tui/src/dialog_map.rs`.

Checked 2026-12-21 for DBG002 the hosted Debug panel, `/debug` forms, launcher and active-session keys, failure handling, editor gutter marks and F9 against `crates/codegg-core/src/command_catalog.rs` (`/debug`), `crates/codegg-core/src/frontend_action.rs::FrontendAction::OpenDebugPanel`, `crates/codegg-tui/src/command.rs::{BuiltinSlashAction::Debug,BuiltinSlashAction::Panels}`, `crates/codegg-tui/src/panels/mod.rs::SidePanelId::Debug`, `crates/codegg-tui/src/dialog_map.rs`, `crates/codegg-tui/src/commands/debug_panel.rs::{dispatch_debug,toggle_editor_breakpoint,issue_operation,apply_loaded}`, `crates/codegg-tui/src/app/state/debug_panel.rs::DebugPanelState`, `crates/codegg-tui/src/components/dialogs/debug.rs::{DebugDialog,adopt,handle_key}`, `crates/codegg-tui/src/app/render.rs::{App::refresh_debug_surfaces,App::render_editor_view}`, `crates/codegg-tui/src/components/editor.rs::EditorWidget`, and `crates/codegg-tui/tests/tui_render/tui_debug_panel.inc`.

Checked 2026-12-22 for R005 VIM Normal configured bindings against `crates/codegg-tui/src/commands/editor.rs::{editor_buffer_key,vim_normal_keymap_key}` and `crates/codegg-tui/src/commands/editor_tests.rs::vim_mode_honors_configured_editor_binding_and_falls_back_to_vim_motion`.
