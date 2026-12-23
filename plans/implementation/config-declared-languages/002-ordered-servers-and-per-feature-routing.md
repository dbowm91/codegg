# Config-Declared Languages Milestone 002 — ordered servers and per-feature routing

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

- `plans/subsystems/config-declared-languages-roadmap.md` §7, Milestone 2

Long-term requirements:

- `plans/000-long-term-specification.md` §4 — the node that owns the workspace runs
  its servers. Routing decides which of *those* servers answers; it starts none
  elsewhere.
- `plans/000-long-term-specification.md` §24 — no new request shape.

Applicable ADRs:

- `plans/adrs/ADR-0090-helix-compatible-language-configuration-contract.md` —
  **accepted** 2026-12-11. **R7 is this milestone's contract**: an ordered
  `language-servers` list, `only-features`/`except-features`
  narrowing, and order-based resolution where an order is declared.
- `plans/adrs/ADR-0056-daemon-lsp-command-and-runtime-control-surface.md` and the
  ADR-0012 / ADR-0088 read surfaces — the requests exist; this milestone changes
  which server answers one, never the request or its authorization.

Primary class: capability

## 1. Objective

Let one language be served by several servers, with each feature answered by the
first declared server that supports it, and the five merged features answered by
all of them — while a language that declares one server, or none, behaves exactly
as it does today.

## 2. Why this milestone is blocked

Two separate reasons, and neither is a formality.

1. **M001 is not implemented.** Every work package here reads M001's catalog: the
   parsed `language-servers` list, the per-language server binding, and the
   identity split. There is nothing to route on until that lands.
2. **It is not authorized.** ADR-0090's acceptance record states that acceptance
   "authorizes **M001** … and nothing else". A drafted plan is not permission. A
   handoff needs the owner's word, or an acceptance note widening the
   authorization, before the first code change.

It becomes `ready for handoff` when M001 is closed **and** that authorization is
recorded.

## 3. Current implementation evidence

Read-only, at `58a98df44`. M002 rewrites the decision this chain makes, so each
step is named.

**One client is chosen per read.** `src/core/daemon_lsp.rs::resolve_warm_client`
asks the service for `existing_client_keys_for_root(root)` and delegates to
`resolve_warm_client_from_candidates(root, target, server_id, candidates)`,
which answers `WarmClient::Ready { key }`, `WarmClient::Cold`, or
`WarmClient::Ambiguous { candidates }`. Its own documentation already
distinguishes the cases that matter here: a named-but-cold server is
`Cold` and **not** `Ambiguous`, because "there is" a server and it simply has
no answer yet.

**Ambiguity is a first-class answer, not an error.** It reaches the wire as
`LspReadStatus::Ambiguous` with `LspReadPayloadDto::AmbiguousClients { candidates }`
(`crates/codegg-protocol/src/lsp.rs`), and both call sites in
`daemon_lsp.rs` return it early rather than guessing. That is the behaviour
`servers_for_extension`'s doc comment argues for at the crate level.

**Capability predicates already exist per server.** The client's capabilities
struct carries `supports_hover`, `supports_completion`,
`supports_diagnostics`, `supports_document_symbols`,
`supports_workspace_symbols`, `supports_code_actions`,
`supports_rename` and the rest (`crates/egglsp/src/capability.rs`). "The
first server that supports this feature" is therefore a query over existing data
rather than a new capability model.

**One merged feature already merges.** `crates/egglsp/src/diagnostics.rs`'s
all-clients collection does `all.entry(uri).or_insert_with(Vec::new).extend(fds)`,
so diagnostics union across servers today on that path. The other four merged
features do not, because only one client is chosen for them.

**Two ambiguities must not be confused.** `LspError::AmbiguousSourceAction`
(`crates/egglsp/src/operations/code_actions.rs`) is ambiguity between two
code-action *edits* on one server. It is unrelated to routing and M002 must not
collapse it.

**No real second server is installed on this host.** The review that produced
this line found rust-analyzer, pyright and clangd present, and `gopls` and
`typescript-language-server` absent. A two-server qualification therefore
cannot be assumed; §10 says what that costs.

## 4. Invariants that must not regress

- **A single-server language answers exactly as before**, for every operation.
  This is the milestone's first test, not its last.
- **An undeclared order still answers `Ambiguous`**, naming candidates. M002
  narrows when ambiguity applies; it never widens a guess.
- **A declared order is honoured even when a later server is warmer.** If the
  first declared server supports the feature and is cold, the answer is
  `Cold` — not a silent fall-through to a server the declaration ranked
  lower. Falling through on *capability* is Helix's rule; falling through on
  *readiness* would make the answer depend on timing.
- **A merged result obeys one bound.** Where a cap is enforced per client today,
  it is re-pointed at the merged set, so two servers cannot double a model-facing
  bound.
- **No new request, capability or descriptor.** `AmbiguousClients` keeps its
  shape; only the conditions that produce it change.
- **`AmbiguousSourceAction` stays separate** and keeps its test.

## 5. Scope

### In scope

- Parsing and validating `only-features`/`except-features`, with
  feature names taken from Helix's documented list.
- A per-feature routing decision replacing the single warm-client choice.
- Fan-out and merge for diagnostics, code action, completion, document symbols and
  workspace symbols.
- Order-based resolution retiring M001's "first entry wins, the rest reported
  unused".
- The report's per-language view gaining each server's feature set and whether it
  was selected.
- Docs: the protocol's status semantics, `docs/LSP.md`, and
  `architecture/lsp.md` with its skill.

### Explicitly out of scope

- Starting a server to answer a read. Reads stay warm-only.
- Load balancing, health-based reordering, or failover on error. The declaration
  is the policy; a failed server is a failed server.
- Merging *edits*. Rename, formatting and code-action application stay
  single-server, because two servers' edits cannot be merged safely and ADR-0008's
  preview/apply authority is one write.
- `workspace-lsp-roots`, per-server timeouts, hot reload.
- Any change to `LspRule` in the daemon configuration. Server *launch*
  overrides stay there; ordering is a language fact.

## 6. Required production changes

### Core and domain

The catalog's server binding grows from one entry to an ordered list of entries,
each with an included/excluded feature set. Effective selection is a query, not a
stored choice: given a language and a feature, which declared server answers.

### Storage and migrations

None.

### Protocol and DTOs

No shape change. Two semantics change and must be documented where the DTO lives:
`Ambiguous` is now produced only for a language with no declared order, and
`Cold` can name a server that the declaration prefers even though another
warm server exists.

### Runtime and concurrency

The routing decision is a pure function over catalog data plus the set of warm
client keys. Fan-out for the five merged features issues the operation on each
supporting server and merges; each per-server call keeps its own timeout and its
own failure handling, and one server's failure must not fail the merged answer —
it must be reported alongside it.

### Frontend or operator surface

The report names, per language, each declared server, the features it contributes,
and whether it was selected for a feature or skipped and why.

### Security and authorization

The request's authorization is unchanged: a read is authorized for the project,
and routing cannot widen what the caller may see. A server that the project layer
could not have declared is still not reachable, because R8's refusal ran at load.

### Documentation and static guards

`docs/LSP.md`, `architecture/lsp.md` and
`.opencode/skills/lsp-ide/SKILL.md` in one change. The protocol module's
own doc comment on `LspReadStatus` must state the narrowed ambiguity rule,
because that comment is what a reader trusts. No guard is weakened; no new guard
is expected, because the visibility this milestone needs is the report.

## 7. Ordered work packages

### Work package A — the entry grammar

Intent: a declaration can narrow a server's features, and a bad feature name is
reported rather than ignored.

Required changes: parse the table entry form alongside the bare string; validate
feature names against a named constant; map the names CodeGG implements onto its
operations and report the rest as unsupported rather than dropping them; a
server may not appear twice in one language's list.

Acceptance evidence: unit tests for the string form, both table forms, a mutually
exclusive pair on one entry, an unknown feature name, and a repeated server.

### Work package B — the routing decision

Intent: one function answers "which servers serve this feature for this language",
and it is the only place that decides.

Required changes: replace the single-choice resolution with a decision that
consults the declared order, each server's include/exclude set and its capability
predicates; keep the existing single-choice answer for a language with no declared
order so undeclared behaviour is untouched; return `Cold` when the preferred
server supports the feature but is not warm.

Acceptance evidence: unit tests over a synthetic candidate set — first supports →
first; first lacks capability → second; first cold → `Cold`; none support →
the existing not-supported answer; no declared order → unchanged `Ambiguous`.

### Work package C — the five merged features

Intent: the features Helix merges merge here too, and only those.

Required changes: fan out for diagnostics, code action, completion, document
symbols and workspace symbols; define each merge (ordered by declared order,
deduplicated where the payload has an identity, bounded once after merging); make
one server's failure a reported partial result rather than a failed read.

Acceptance evidence: a fake-harness pair of servers where each answers half of one
merged feature, and the merged payload contains both halves within one bound; a
pair where one server errors and the result reports the error beside the half it
got.

### Work package D — the report and the protocol comment

Intent: a reader can see why their second server was not used, and the wire's
documented semantics match what it now does.

Required changes: extend the per-language report; correct the
`LspReadStatus` doc comment in `crates/codegg-protocol/src/lsp.rs`.

Acceptance evidence: report tests for a selected server, a skipped server with its
reason, and a language with no order.

### Work package E — qualification

Intent: the routing is proved, and the limit of that proof is stated.

Required changes: a fake-harness qualification with two scripted servers that
differ in capability, covering each of the five merged features and at least two
non-merged ones; and, **if and only if** a second real server for one language is
installed, a real-server leg. If no second real binary exists, say so in the
closure record and name the gap; do not script a "real" leg around a fake.

Acceptance evidence: the harness qualification runs deterministically under the
existing `lsp-test-support` feature; the real-server leg is either recorded
with its commands or recorded as not run with the reason.

### Work package F — documentation

Required changes: `docs/LSP.md` (the ordered list, narrowing, and what
merging does and does not cover), `architecture/lsp.md` and the skill in
the same change, each with a fresh dated `## Source verification` for what was
re-checked.

Acceptance evidence: claims match behaviour, including the explicit statement that
edits are not merged.

## 8. Failure, cancellation, restart, and contention semantics

- **Preferred server cold**: `Cold`. Not a fall-through, per §4.
- **Preferred server fails to start**: the existing start-failure path; routing
  does not retry on a lower-ranked server.
- **A merged server errors mid-fan-out**: partial result plus a named failure. The
  read does not fail as a whole unless every server failed.
- **Client restart during a fan-out**: the answers that arrived stand; the one that
  did not is reported. The existing stale-response handling is unchanged because
  each call is still one request to one client.
- **Cancellation**: each fan-out call is cancelled with the read; no shared state
  is left because the merge is built per call.
- **Concurrent reads**: no new lock. The catalog is immutable; the warm-client set
  is read as it is today.

## 9. Compatibility and migration

- No file, database or protocol migration.
- A declaration with one server behaves as M002's absence; the report stops
  calling the remaining entries "unused" and starts calling them "not selected for
  this feature".
- A declaration with no order keeps `Ambiguous`, so a user who wants the old
  behaviour can have it by declaring nothing.
- Rollback is reverting the resolution change; the grammar added in work package A
  is harmless without it.

## 10. Required tests

### Focused unit tests

The routing matrix from work package B; the four entry forms from A; merge
functions per feature; the capability predicate used for each feature name.

### Integration tests

Two scripted servers through the daemon read path, one merged feature and one
non-merged feature, asserting which server answered.

### Restart and recovery tests

A preferred server that dies between the warm-client query and the request
answers through the existing failure path, not a panic and not a silent switch.

### Contention and cancellation tests

Two concurrent reads routing to different servers of one language; a cancelled
fan-out leaves no partial merge published.

### Security and negative tests

A project layer that tried to narrow a globally declared server's features is
refused at load (R8 covers `command`; this milestone must state whether
narrowing is allowed from the project layer and, if not, refuse it the same way).
A feature name that CodeGG does not implement is reported, not silently dropped.

### Migration and compatibility tests

Every operation on a single-server language, asserted identical to the baseline.

## 11. Required verification commands

```bash
cargo test -p codegg --lib -- daemon_lsp
cargo test -p codegg-protocol --lib -- lsp
cargo test -p egglsp --lib --locked
cargo test -p codegg-tui --features lsp-test-support --test lsp_test_support --locked
python3 scripts/check_lsp_service_identity.py
python3 scripts/check_comment_budget.py
cargo fmt
scripts/verify.sh quick
```

The read-delivery family needs the test-server binary built first, and it has one
flaky member that passes in isolation; re-run a failure before believing it.

## 12. Documentation updates

- `docs/LSP.md` — ordered servers, narrowing, and the merge boundary.
- `architecture/lsp.md` and `.opencode/skills/lsp-ide/SKILL.md` together.
- `crates/codegg-protocol/src/lsp.rs` — the status semantics comment.

## 13. Acceptance criteria

1. A language declaring two servers gets hover from the first that supports hover
   and completion from the first that supports completion, even when they differ.
2. The five merged features return data from every supporting server, within one
   bound.
3. A language declaring one server, and a language declaring none, answer exactly
   as they do at the M002 baseline.
4. An undeclared-order language still answers `Ambiguous` naming candidates.
5. A cold preferred server answers `Cold`, not another server's result.
6. The report names each declared server and why it was or was not selected.
7. Edits — rename, formatting, code-action application — remain single-server and
   say so in the documentation.

## 14. Stop conditions

Stop and report rather than improvise when:

- M001 is not closed, or the authorization for M002 is not recorded.
- Two servers' merged diagnostics cannot be ordered without inventing a ranking
  the declaration does not express.
- Merging a feature would require combining edits, which §5 excludes.
- The capability predicates do not cover a feature name the declaration accepts.
- A single-server regression appears, which outranks finishing the milestone.
- No second real server is available and the milestone would have to claim a
  two-server real qualification it did not run.

## 15. Closure evidence required

- M001's closure record, and the recorded authorization for M002.
- The routing matrix as a table of case → expected → test name.
- The fake-harness qualification transcript, naming both servers.
- Either the real-server leg with its commands, or its absence with the reason.
- A baseline-versus-M002 comparison for every operation on a single-server
  language.
- The report transcript for a selected server and a skipped one.
- `scripts/verify.sh quick` output and the identity guard's output.

## 16. Handoff notes

- **Do not build a scheduler.** The declaration is the policy. Nothing here may
  reorder by health, load, or latency, or the answer stops being reproducible.
- **Read `resolve_warm_client_from_candidates` before changing anything.** Its
  case list is the specification M002 extends, and its `Cold`-is-not-`Ambiguous`
  distinction is deliberate.
- **Two different ambiguities exist.** `LspReadStatus::Ambiguous` is routing;
  `AmbiguousSourceAction` is two edits on one server. Only the first is in
  scope.
- **The merge boundary is the risk.** Merging reads is safe; merging edits is not.
  If a work package starts wanting to merge edits, it has left the milestone.
- **Timing-dependent tests**: the read-delivery family has a known flake. Re-run
  in isolation with `--exact` before recording a failure.
- **Isolate the environment** (`HOME`, `CODEGG_DAEMON_HOME`) for any manual run.
  Do not run `scripts/verify.sh full`.
