# Config-Declared Languages Milestone 003 — comment tokens in the editor

Status: proposed — blocked on M001; ADR-0090 authorizes M001 only

Status vocabulary: `plans/implementation/README.md` lists `ready for handoff`,
`active`, `blocked`, `implemented` and `superseded`, so `proposed` is outside that
five-word list. It is the registry's word for "exists but is not approved for
execution" and it is the accurate word here, because M001 landing does not
authorize this milestone: ADR-0090 authorizes M001 and nothing else. The
dependency is stated in the same line rather than left to be inferred. Seven
implementation plans on this tree carry `Status: proposed`.

Repository baseline: `58a98df44` — the baseline M001 is written against. Re-derive it
before handoff, because M001 lands first.

Source roadmap:

- `plans/subsystems/config-declared-languages-roadmap.md` §7, Milestone 3

Long-term requirements:

- `plans/000-long-term-specification.md` §4 — no execution moves. The editor edits a
  buffer it already owns; no server is consulted.
- `plans/000-long-term-specification.md` §24 — **no wire change**, which this
  milestone's delivery route is chosen to respect.

Applicable ADRs:

- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md` —
  **accepted** 2026-12-11. R2 accepts `comment-tokens` and
  `block-comment-tokens`; R8 lets the project layer supply them, because
  they name no executable.
- `plans/adrs/ADR-0034-editor-syntax-tree-dependency.md` — the syntax side.
  This milestone does **not** add a grammar, and must not appear to: a configured
  language still highlights as plain text.
- `plans/adrs/ADR-0066-editor-inline-generation-and-pending-region-contract.md` —
  the editor's other non-document-text route. Untouched.

Primary class: capability

## 1. Objective

The TUI editor can comment and uncomment a line, and a range as one undo step, in
a language the highlighter has no grammar for — using the tokens the language
declaration supplies — while every language the highlighter already knows keeps
behaving exactly as it does today.

## 2. Why this milestone is blocked

1. **M001 is not implemented.** The declaration file, its three layers, its
   problems list and its refusals are M001's. This milestone reads that file; it
   does not parse TOML a second time.
2. **It is not authorized.** ADR-0090's acceptance record authorizes M001 and
   nothing else.

And one design decision, made here rather than left open, because the accepted
contract already forecloses the alternative:

> **The frontend reads the token projection itself.** The roadmap's §8 states
> "no wire change" and ADR-0090 adds no request. `comment_tokens_for` is called
> from a synchronous verb path, so it cannot ask the daemon and cannot block. The
> TUI therefore reads `languages.toml` in-process, exactly as it already reads
> `editor.toml` through `codegg_config::load_editor_config`, and takes only the
> comment-token facts from it. The daemon remains the sole authority for which
> server handles a file; the frontend never answers that question, so the two
> readers cannot disagree about authority — only about tokens, which the daemon
> does not use at all.

If that decision is rejected, the milestone needs a new ADR for a wire or
projection surface, and it stops here.

## 3. Current implementation evidence

Read-only, at `58a98df44`.

**The verb.** `space c` and `space C` reach
`editor::HelixVerb::ToggleComments { block }`, dispatched in
`crates/codegg-tui/src/commands/editor.rs` to
`comment_toggle_outcome(state, block)`. That function resolves the target
from the attachment's own grammar and applies the edit through
`editor::toggle_comments(&snapshot, session.presentation(), style)`, one
transaction.

**The precondition that blocks a new language.** The token accessor is
`crates/codegg-tui/src/editor_highlight.rs::comment_tokens_for(path)`. Its first
statement is `syntax_for(path)?` — so an unknown syntax returns `None` **before**
any token lookup runs — and only then does it read syntect metadata:

```rust
let tokens = CommentTokens {
    line: metadata.line_comment().map(str::to_string),
    block: metadata.block_comment().map(|(s, e)| (s.to_string(), e.to_string())),
};
```

`CommentTokens` (`editor_highlight.rs:619`) is
`{ line: Option<String>, block: Option<(String, String)> }`, and the accessor
returns `None` when both are absent. **The consequence is the defect this
milestone removes**: for a language the highlighter has no grammar for, the
answer is "no tokens" regardless of what the declaration says.

**The refusal is already specific.** The toggle reports "toggle comment:
{extension} declares no comment syntax, so the buffer is unchanged", and the block
form says the extension "has no block comment pair".

**Existing tests that define the behaviour to preserve.**
`space_c_toggles_a_line_comment_and_the_second_press_restores_it`,
`space_c_comments_a_range_as_one_undo_step`, and
`a_buffer_with_no_comment_token_is_refused_and_names_the_extension`, whose
fixture is a `.txt` buffer: it has a grammar and no token, which is a
different case from having no grammar at all and is the case this milestone
splits.

**The frontend already reads a Helix-format TOML in-process.**
`EditorKeymap::load(project_root)` calls
`codegg_config::load_editor_config`, which layers shipped defaults, the global
file and the project file, and returns a problems list instead of raising. A
second in-process reader of the sibling file is the same pattern with the same
failure behaviour.

## 4. Invariants that must not regress

- **A language the highlighter knows keeps its grammar's tokens** unless the
  declaration names tokens for it.
- **The verb stays synchronous** and performs no IO on the path that handles a
  keystroke.
- **The frontend never answers which server handles a file.** Comment tokens are
  an editor fact; routing is not.
- **The three states stay distinguishable**: configured tokens, grammar tokens,
  neither. The message must say which, because "declares no comment syntax" is
  false for a configured language.
- **Block toggling requires a pair.** A language with line tokens only refuses the
  block form by name rather than inserting the line token twice.
- **One transaction per toggle**, so the existing undo test keeps its meaning.
- **No highlighting claim.** A configured language is still plain text until a
  grammar exists; documentation says so.

## 5. Scope

### In scope

- A token projection read from `languages.toml` in the TUI process, reusing
  M001's loader, layers and problems list.
- Precedence in `comment_tokens_for`: configured, then grammar;
  `syntax_for` demoted from precondition to fallback.
- Loading once per workspace and invalidating on a workspace switch.
- The three-way message, and the report line that says where a language's tokens
  came from.
- Docs for both owning modules.

### Explicitly out of scope

- Syntax highlighting, grammars, tree-sitter, injection scopes. ADR-0034 owns the
  syntax side.
- Any wire, projection or request change — excluded by the accepted contract.
- The daemon's catalog carrying comment tokens for M003's benefit. It may carry
  them for the report; the editor does not read them from there.
- Auto-commenting on newline, comment nesting depth, formatters, and the
  editor's other verbs.
- Hot reload while a buffer is open: a switch of workspace, not of file, is the
  invalidation point.

## 6. Required production changes

### Core and domain

A projection type: for a workspace root, the tokens each declared language
supplies, keyed by language name and resolvable from a file path by the same
file-type rules M001 established. It carries no server binding.

### Storage and migrations

None.

### Protocol and DTOs

None, deliberately. This milestone is the one place where that is a design
constraint rather than an absence of work.

### Runtime and concurrency

The projection is built once per workspace and held with the editor state the
toggle already reads. Build failure is a problems list, not an error: an
unreadable file leaves the grammar path in force.

### Frontend or operator surface

`comment_toggle_outcome`'s refusal names the language and the source it
checked. The editor's report surface (or the problems list where the operator can
see it) names which languages have configured tokens.

### Security and authorization

R8 permits the project layer to supply comment tokens, and this milestone keeps
that: a repository can change how `space c` edits a file, and the result is a
change the operator made with a keystroke and reviews in a diff. Nothing executes.
An empty token string, a token containing a newline, or a block start without an
end is refused at load rather than written into a buffer.

### Documentation and static guards

`docs/LSP.md` owns the declaration; `architecture/lsp.md` and the
`lsp-ide` skill describe the file, while `architecture/tui.md` and the
`tui` skill describe the verb. Both pairs change in the same commit, each with
a fresh dated `## Source verification` for what was re-checked. No guard is
weakened; no new guard is expected, because the visibility is the message and the
report.

## 7. Ordered work packages

### Work package A — the token projection

Intent: the frontend can answer "what tokens does this path's language declare"
without parsing TOML of its own.

Required changes: reuse M001's loader; expose language name, file types and the
two token fields; build it for a workspace root; keep every problem the loader
reports, including a refused project-layer key, without failing the build.

Acceptance evidence: unit tests for a declared language, a declared override of a
known language, a declaration with no tokens, and a file that fails to parse
leaving an empty projection plus a problem.

### Work package B — precedence

Intent: configured tokens win, grammar tokens remain the fallback, and neither is
a precondition for the other.

Required changes: consult the projection first; demote `syntax_for`; keep
`CommentTokens`'s shape so block handling is untouched; treat a declaration
that supplies only one of the two as exactly that.

Acceptance evidence: a syntect-unknown extension with configured line tokens
toggles; the same with a block pair toggles as a block; a known extension with a
configured override uses the override; a known extension with no declaration uses
the grammar; neither gives the refusal.

### Work package C — load once, invalidate on switch

Intent: the keystroke path stays free of IO.

Required changes: build the projection when the editor state for a workspace is
established, hold it there, and rebuild on a workspace switch. Name the
invalidation point in the code, because "reload on every toggle" is the obvious
wrong answer and would look correct in a test.

Acceptance evidence: a test that a toggle performs no filesystem read after the
projection exists — by construction (the accessor takes the projection, not a
path) rather than by timing.

### Work package D — messages, report, and the deliberate test change

Intent: an operator can tell the three states apart, and the one existing test
whose message changes is changed on purpose.

Required changes: the refusal names the language and says whether the declaration
was consulted; extend the report; **update
`a_buffer_with_no_comment_token_is_refused_and_names_the_extension`** and record
in the closure that its assertion changed because the message gained a
distinction, not because it was inconvenient.

Acceptance evidence: three message tests, and the updated test's diff quoted in
the closure record.

### Work package E — documentation

Required changes: `docs/LSP.md`, `architecture/lsp.md` and the
`lsp-ide` skill; `architecture/tui.md` and the `tui` skill; and an
explicit sentence that a configured language still has no highlighting.

Acceptance evidence: claims match behaviour; the "no highlighting" limit is
stated where a user will look, not buried.

## 8. Failure, cancellation, restart, and contention semantics

There is no async path in this milestone, and that is the point.

- **Unreadable or malformed declaration**: the projection is empty for that layer,
  the problem is reported, grammar tokens stay in force. A toggle never fails
  because a config file is broken.
- **No tokens anywhere**: the existing refusal, with a message that names the
  language.
- **A buffer with no attachment**: unchanged refusal.
- **Workspace switch while a buffer is open**: the projection rebuilds; the open
  buffer's next toggle uses the new one. No partial projection is observable
  because it is replaced as a whole.
- **Concurrency**: the editor state is already thread-affine to the frontend; this
  adds no shared mutable state and no lock.

## 9. Compatibility and migration

- No wire, file, database or protocol migration.
- With no `languages.toml`, behaviour is byte-identical to the baseline for
  every language the highlighter knows.
- The one user-visible change is a message that distinguishes "no grammar and no
  declaration" from "a grammar with no tokens".
- Rollback is deleting the projection wiring; the declaration file stays valid.

## 10. Required tests

### Focused unit tests

The precedence matrix from work package B; the three messages; block refusal with
only line tokens; empty and malformed token refusal at load.

### Integration tests

`space c` and `space C` on a scratch file whose extension only a declaration
knows, through the verb path, asserting the buffer text and the single undo step.

### Restart and recovery tests

Not applicable — no process, no durability. Say so in the closure rather than
leaving the section empty.

### Contention and cancellation tests

Not applicable for the same reason; state it.

### Security and negative tests

A project-layer declaration supplying tokens is honoured and the resulting diff is
the operator's own edit; an empty token, a newline inside a token, and a block
pair with a missing end are each refused at load.

### Migration and compatibility tests

Every existing comment-toggle test passes unchanged except the one message
assertion recorded in work package D.

## 11. Required verification commands

```bash
cargo test -p codegg-tui --lib -- comment
cargo test -p codegg-config --lib -- languages
python3 scripts/check_tui_editor_key_authority.py
python3 scripts/check_comment_budget.py
cargo fmt
scripts/verify.sh quick
```

A change to the verb table would also need
`scripts/check_tui_editor_key_authority.py`; this milestone adds no key, so a
failure there means something else moved.

## 12. Documentation updates

- `docs/LSP.md` — `comment-tokens` and
  `block-comment-tokens` with a worked example, and the split with the
  highlighter.
- `architecture/lsp.md` and the `lsp-ide` skill — the declaration side.
- `architecture/tui.md` and the `tui` skill — the verb's three states.
- The explicit limit: no highlighting for a configured language.

## 13. Acceptance criteria

1. A file whose extension only a declaration knows can be line-commented and
   uncommented with `space c`, as one undo step.
2. A language declaring a block pair comments a range with `space C`.
3. A language the highlighter knows, with no declaration, behaves exactly as at
   the baseline.
4. A declaration can override a known language's tokens.
5. A language with neither grammar nor declaration refuses with a message naming
   the language, and a language with a grammar but no tokens refuses with a
   message that says so — the two are distinguishable.
6. Block toggling on a line-only language refuses by name rather than inserting
   the line token twice.
7. The toggle path performs no filesystem read once the projection exists.
8. No wire, projection or request shape changed.

## 14. Stop conditions

Stop and report rather than improvise when:

- M001 is not closed, or the authorization for M003 is not recorded.
- The token projection cannot be reached from the editor state at toggle time
  without adding IO to the keystroke path.
- Honouring configured block tokens would require changing
  `CommentTokens`'s shape in a way that breaks the existing block path.
- The implementation starts needing a wire or projection change — that rejects the
  route §2 chose and needs an ADR.
- The work drifts into highlighting, grammars, or ADR-0034's subject.
- An existing comment-toggle test fails for a reason other than the one message
  change work package D records.

## 15. Closure evidence required

- M001's closure record and the recorded authorization for M003.
- A precedence matrix as case → expected → test name.
- The three refusal messages, quoted.
- The updated assertion's diff, with the reason it changed.
- The integration transcript for a declared-only extension, line and block.
- A statement that the no-highlighting limit is documented where a user looks.
- `scripts/verify.sh quick` output.

## 16. Handoff notes

- **`syntax_for(path)?` is the bug for a new language.** It is the first line of
  the accessor and it returns before any token lookup. Demote it; do not delete it,
  because it is the entire fallback for every language that has no declaration.
- **Do not add a second TOML parser.** M001's loader is the one; this milestone
  reads its projection.
- **The `.txt` case is not the new case.** A grammar with no tokens and no
  grammar at all are different answers, and the existing test covers the first.
- **Keep the verb synchronous.** The tempting implementation reloads the file on
  each toggle; it passes a test and puts a disk read on a keystroke.
- **Empty strings are not tokens.** Validate at load; a token with a newline in it
  corrupts a buffer in a way the undo stack will faithfully record.
- **Isolate the environment** (`HOME`, `CODEGG_DAEMON_HOME`) for any manual run.
  Do not run `scripts/verify.sh full`.
