# Integrated live receipt pass

Date: 2026-12-03. One artifact, one isolated lane, six captures written as six
SVGs. This report states what each frame shows, how the frames were checked,
and what was **not** captured. It is not a summary of intent.

## 1. The artifact

| | |
|---|---|
| Path | `/tmp/codegg-final` |
| sha256 | `9bb550620e47f4f4b73ffd292d4ea4fe446b2bb9d627afa2a417aaa3e306774b` |
| Size | 466,568,112 bytes |
| Built from | commit `ab89c98fc` (working tree at build time; the commit that
  followed contains the same source) |
| Built with | `cargo build -p codegg-cli --locked`, exit 0 |

Every frame below was rendered by that file. The first attempt at this pass used
a binary built before the M006 deletions landed, so its output was discarded and
its two SVGs deleted rather than mixed into this set.

## 2. Isolation

Lane root `/tmp/codegg-receipt-final`, with `HOME`, `CODEGG_DAEMON_HOME`,
`CODEGG_DATA_HOME`, `CODEGG_TUI_CONFIG`, `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and
`XDG_CACHE_HOME` all under it. The lane daemon was started on
`$lane/daemon/core.sock` and answered there (socket created 23:42:09).

The owner's daemon was read before and after, and was not touched:

| Reading | mtime | size |
|---|---|---|
| before the pass | `2026-12-03T05:56:41+0000` | 0 |
| after the pass | `2026-12-03T05:56:41+0000` | 0 |

`ps eww` on every `codegg` process showed the split explicitly: each TUI and
daemon this pass started carries `HOME=/tmp/codegg-receipt-final/home` and
`CODEGG_DAEMON_HOME=/tmp/codegg-receipt-final/daemon`, while the owner's own
long-running processes (daemon PID 93676, up 17h; `codegg` PID 35934) carry the
real home. Writes that appeared in the owner's data directory during the window
belong to those processes, not to this lane.

## 3. What was captured

### `m001-home-hint-150x45.svg` — the empty-state hint

150x45, lane repo, no session. The home hint line renders exactly:

    /new new session · Ctrl+L change model · /help help

This is the receipt for `0f28f6903`. Before it, the same line read
`Ctrl+N new session · Ctrl+L change model · ? help`; `Ctrl+N` is the resize
toggle and `?` types a question mark in the Insert mode this screen is shown in.
The frame is the evidence that the correction reached the screen, not only the
test.

### `m005-agents-80x24.svg` and `m005-agents-240x45.svg` — the description column

The same roster, `Agents (10)`, at two widths, each after `/new` then `/agents`.

- 80x24: every row is two elements — the agent name and `default default`. No
  description is painted at all, not even a truncated stub.
- 240x45: every row carries a third element: `Default session agent`,
  `Context compaction agent`, `Read-only search and evidence gathering: finds
  where behavi…`. The long one ends in an ellipsis, which is the 60-column cap.

That pair is the D2 claim, re-verified from the rendered output rather than from
the helper: the column is dropped below the readable floor and capped above it.

### `m005-context-80x24.svg`, `m005-cost-80x24.svg`, `m005-usage-80x24.svg` — D1

80x24, each opened by its own command after `/new`. Each frame's box body
contains exactly **one** em dash (`—`) and no explanatory prose; the words that
appear in those frames belong to the surrounding chrome (panel titles, the
composer placeholder, the mode indicator), not to the box. Counted mechanically
over the SVG text nodes, one per file.

## 4. The lane shows its own state, and the frames say so

These frames carry an `ERROR` strip: `Runtime policy: Policy preference read
failed (run_store_unavailable)`. That is the lane, not the product — the lane
repository is never registered as a project, so the runtime-policy read has no
run store to answer from. It is left visible rather than cropped, because a
receipt that hides what the screen actually said is not a receipt.

The claims above do not depend on it: the hint line, the roster rows and the box
bodies are all readable beside it.

## 5. What was not captured, and why

The pass inherited nine planned receipts. Six exist under the names the closure
records cite. The rest are recorded here as **not captured**, with the reason,
rather than quietly dropped:

| Planned | Status | Reason |
|---|---|---|
| `m001-goto-typed-80x24` | not captured | The goto surface is the editor palette's `GotoLine` (`editor_palette.rs`), so it needs an open editor buffer and a typed digit. No command id reaches it; the TUI's `GoToTop`/`GoToBottom` are transcript motions and are a different thing. |
| `m001-review-diff-scroll-150x45` | not captured | `/review` exists, but a scrollable diff needs a change set the lane has no way to produce without a daemon-side review record. |
| `m001-agent-filter-footer-150x45` | not captured, and **misnamed** | The claim it was meant to prove belongs to `components/dialogs/status_line.rs::hint_set`, whose footer follows its own filter mode (`footer_follows_filter_mode`). The agents dialog documents itself as "a plain list box: no composer, no filter of its own" (`agents.rs`), so a receipt of that dialog could never have shown it. |
| `m005-banner-above-prompt-150x45` | not captured | The banner needs a transient message. The lane's only transient message is the runtime-policy error above, which is lane state, so a capture would have proven the banner region exists but not that a real message lands there. |
| `m007-colon-uppercase-150x45` | not captured | Needs the editor's `:` command line with an uppercase argument, so it shares the editor-buffer prerequisite with the goto receipt. |
| `m008-sidebar-restart-150x45` | not captured | Needs two runs of the same lane with a persisted preference between them; the pass was cut short before the second run. |

## 6. How this pass was run

The first attempt was delegated and died on an upstream provider timeout
(`Codex SSE response headers timed out after 30000ms`) after exploring the
surfaces; the second used a pre-M006 binary. Both are recorded because both
explain the shape of this set: the captures below were scripted rather than
explored, so a provider failure cannot truncate them, and every frame comes from
the single artifact in §1.

## 7. What this pass does not establish

- It does not establish the light-theme claims M004 lists as outstanding (toast
  body and completion popup under the light theme, light theme at 150x45). No
  frame here changes the theme.
- It does not establish the large-file editor-search parity receipt M004 also
  lists.
- It does not establish M003's research behaviour: research is still a
  frontend-local read, and the daemon-side gap is unchanged and recorded in
  `003-status.md`.